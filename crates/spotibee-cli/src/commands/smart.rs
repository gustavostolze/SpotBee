use std::{
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::Result;
use clap::Subcommand;
use spotibee_core::{
    LibraryService, SmartKey, SmartPlaylist, SmartRule, model::smart::MAX_DOCUMENT,
};

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Testa a regra sem gravar. Use um arquivo JSON UTF-8.
    Preview {
        file: PathBuf,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long, default_value = "")]
        filter: String,
    },
    Create {
        name: String,
        file: PathBuf,
        #[arg(long)]
        description: Option<String>,
    },
    Show {
        id: i64,
    },
    Edit {
        id: i64,
        revision: i64,
        file: PathBuf,
    },
    Rename {
        id: i64,
        revision: i64,
        name: String,
    },
    Duplicate {
        id: i64,
        revision: i64,
        name: String,
    },
    /// Cria uma cópia comum que não acompanha novas alterações.
    Freeze {
        id: i64,
        revision: i64,
        name: String,
    },
    Delete {
        id: i64,
        revision: i64,
    },
}

fn load(file: &Path) -> Result<SmartRule> {
    let mut json = String::new();
    std::fs::File::open(file)?
        .take(MAX_DOCUMENT as u64 + 1)
        .read_to_string(&mut json)?;
    Ok(SmartRule::parse(&json)?)
}

fn show(list: SmartPlaylist) -> Result<()> {
    println!(
        "{} · #{} r{}\n{}",
        list.name,
        list.key.id,
        list.key.revision,
        list.rule.document()?
    );
    Ok(())
}

pub fn run(library: &LibraryService, action: Action) -> Result<()> {
    use Action::*;
    match action {
        Preview {
            file,
            limit,
            offset,
            filter,
        } => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            let view = library.evaluate_smart(&load(&file)?, now)?;
            let (total, rows) = library.smart_page(&view, &filter, None, limit, offset)?;
            println!("{total} visíveis de {} · instante {now}", view.total);
            let tracks = rows.into_iter().map(|row| row.track).collect::<Vec<_>>();
            crate::format::print_track_table(&tracks);
        }
        Create {
            name,
            file,
            description,
        } => show(library.create_smart(&name, description.as_deref(), &load(&file)?)?)?,
        Show { id } => show(library.smart_playlist(id)?)?,
        Edit { id, revision, file } => {
            show(library.edit_smart(SmartKey { id, revision }, &load(&file)?)?)?
        }
        Rename { id, revision, name } => {
            show(library.rename_smart(SmartKey { id, revision }, &name)?)?
        }
        Duplicate { id, revision, name } => {
            show(library.duplicate_smart(SmartKey { id, revision }, &name)?)?
        }
        Freeze { id, revision, name } => println!(
            "Playlist comum #{} criada.",
            library.freeze_smart(SmartKey { id, revision }, &name)?
        ),
        Delete { id, revision } => {
            library.delete_smart(SmartKey { id, revision })?;
            println!("Playlist inteligente #{id} excluída.");
        }
    }
    Ok(())
}
