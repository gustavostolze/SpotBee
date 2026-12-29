mod commands;
mod format;
mod player_ui;

use std::path::PathBuf;

use anyhow::Result;
use clap::{ArgAction, Parser, Subcommand};
use spotibee_core::{AppConfig, LibraryService};
use tracing_subscriber::EnvFilter;

use crate::commands::playlist::PlaylistAction;

#[derive(Debug, Parser)]
#[command(
    name = "spotibee",
    version,
    about = "Reprodutor de músicas local ultraleve em Rust inspirado no MusicBee"
)]
struct Cli {
    /// Diretório alternativo para o banco SQLite e cache de capas.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    /// Aumenta a verbosidade dos logs (-v info, -vv debug).
    #[arg(short, long, action = ArgAction::Count, global = true)]
    verbose: u8,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Indexa (ou atualiza incrementalmente) uma pasta de músicas no SQLite.
    Scan {
        /// Caminho da pasta de músicas.
        path: PathBuf,
        /// Remove definitivamente do banco arquivos ausentes no disco.
        #[arg(long)]
        prune: bool,
    },
    /// Lista faixas da biblioteca com filtros e paginação.
    List {
        #[arg(long)]
        artist: Option<String>,
        #[arg(long)]
        album: Option<String>,
        #[arg(long)]
        genre: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// Busca instantânea via índice FTS5.
    Search {
        /// Termos de busca.
        #[arg(required = true)]
        query: Vec<String>,
        #[arg(long, default_value_t = 25)]
        limit: u32,
    },
    /// Exibe metadados detalhados e propriedades técnicas de uma faixa.
    Info { track_id: i64 },
    /// Reproduz uma faixa por ID, resultado de busca, playlist ou retoma a fila salva.
    Play {
        /// ID numérico da faixa ou termos de busca. Omitir retoma a fila salva.
        target: Vec<String>,
        /// Reproduz todas as faixas de uma playlist pelo nome.
        #[arg(long)]
        playlist: Option<String>,
        /// Volume inicial em porcentagem (0..=150).
        #[arg(long)]
        volume: Option<u8>,
    },
    /// Gerencia playlists locais (referências sem duplicar arquivos no disco).
    Playlist {
        #[command(subcommand)]
        action: PlaylistAction,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    init_tracing(cli.verbose);

    let config = match cli.data_dir {
        Some(dir) => AppConfig::from_base_dir(dir),
        None => AppConfig::from_system_dirs()?,
    };

    let mut library = LibraryService::open(&config)?;

    match cli.command {
        Commands::Scan { path, prune } => commands::scan::run(&mut library, &path, prune),
        Commands::List {
            artist,
            album,
            genre,
            limit,
            offset,
        } => commands::list::run(&library, artist, album, genre, limit, offset),
        Commands::Search { query, limit } => {
            let joined = query.join(" ");
            commands::search::run(&library, &joined, limit)
        }
        Commands::Info { track_id } => commands::info::run(&library, track_id),
        Commands::Play {
            target,
            playlist,
            volume,
        } => commands::play::run(&mut library, &target, playlist.as_deref(), volume),
        Commands::Playlist { action } => commands::playlist::run(&library, action),
    }
}

fn init_tracing(verbosity: u8) {
    let default_level = match verbosity {
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
}
