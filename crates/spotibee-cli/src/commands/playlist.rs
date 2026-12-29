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
    Show { playlist: String },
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
                    pl.track_count,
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
        PlaylistAction::Show { playlist } => {
            let tracks = library.get_playlist_tracks(&playlist)?;
            print_track_table(&tracks);
        }
    }
    Ok(())
}
