use anyhow::Result;
use clap::Subcommand;
use spotibee_core::LibraryService;

use crate::format::print_track_table;

#[derive(Debug, Subcommand)]
pub enum PlaylistAction {
    /// Cria uma nova playlist manual.
    Create {
        name: String,
        #[arg(short, long)]
        description: Option<String>,
    },
    /// Lista todas as playlists cadastradas.
    List,
    /// Adiciona uma faixa à playlist pelo ID (sem duplicar o arquivo no disco).
    Add { playlist: String, track_id: i64 },
    /// Exibe as faixas de uma playlist.
    Show {
        playlist: String,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
}

pub fn run(library: &LibraryService, action: PlaylistAction) -> Result<()> {
    match action {
        PlaylistAction::Create { name, description } => {
            let id = library.create_playlist(&name, description.as_deref())?;
            println!("Playlist '{name}' criada (id={id}).");
        }
        PlaylistAction::List => {
            let playlists = library.list_playlists()?;
            if playlists.is_empty() {
                println!("Nenhuma playlist cadastrada.");
                return Ok(());
            }
            println!("{:>5}  {:<28}  {:>6}  DESCRIÇÃO", "ID", "NOME", "FAIXAS");
            println!("{}", "-".repeat(72));
            for pl in playlists {
                println!(
                    "{:>5}  {:<28}  {:>6}  {}",
                    pl.id,
                    pl.name,
                    if pl.is_smart {
                        "dinâmica".into()
                    } else {
                        pl.track_count.to_string()
                    },
                    pl.description.as_deref().unwrap_or("-")
                );
            }
        }
        PlaylistAction::Add { playlist, track_id } => {
            let pos = library.add_track_to_playlist(&playlist, track_id)?;
            println!(
                "Faixa #{track_id} adicionada à playlist '{playlist}' na posição {}.",
                pos + 1
            );
        }
        PlaylistAction::Show {
            playlist,
            limit,
            mut offset,
        } => {
            let mut remaining = limit.unwrap_or(u32::MAX);
            let mut first = true;
            loop {
                let page_size = remaining.min(250);
                let tracks = library.get_playlist_page(&playlist, page_size, offset)?;
                if first {
                    print_track_table(&tracks);
                    first = false;
                } else {
                    crate::format::print_track_rows(&tracks);
                }
                if tracks.len() < page_size as usize || remaining == page_size {
                    break;
                }
                remaining -= page_size;
                let Some(next) = offset.checked_add(page_size) else {
                    break;
                };
                offset = next;
            }
        }
    }
    Ok(())
}
