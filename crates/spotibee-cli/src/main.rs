mod commands;
mod format;
mod player_ui;

use std::path::PathBuf;

use anyhow::Result;
use clap::{ArgAction, Parser, Subcommand};
use spotibee_core::{AppConfig, AudioClient, GainMode, LibraryService};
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

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Covers {
    Verify,
    Repair,
    Clear,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum Verify {
    Status,
    Pause,
    Resume,
    Start,
    Enable,
    Disable,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum MoveAction {
    List,
    Independent,
    Defer,
    Associate,
    KeepOldRating,
    KeepNewRating,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Cria e edita playlists inteligentes com documentos JSON locais.
    Smart {
        #[command(subcommand)]
        action: commands::smart::Action,
    },
    /// Presets compartilhados e curva local da CLI.
    Eq {
        #[command(subcommand)]
        action: Option<commands::eq::Action>,
    },
    /// Consulta ou salva o modo de ReplayGain da CLI (off, track, album).
    Replaygain {
        mode: Option<GainMode>,
        /// Mostra a correção prevista para uma faixa pelo ID.
        #[arg(long)]
        track: Option<i64>,
    },
    /// Lista saídas de áudio, identificadores e formatos disponíveis.
    Outputs,
    /// Verifica, recupera ou limpa cópias regeneráveis de capas.
    Covers { action: Covers },
    /// Controla assinaturas completas em segundo plano.
    Verify { action: Verify },
    /// Lista ou confirma uma associação de arquivo ausente.
    Reconcile {
        missing: i64,
        action: MoveAction,
        present: Option<i64>,
        #[arg(long, default_value_t = 0)]
        after: i64,
    },
    /// Confirma a identidade de uma pasta cadastrada após conferir a montagem. Não faz scan.
    ConfirmRoot { path: PathBuf },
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
        /// Identificador de outputs ou default para usar o padrão do sistema.
        #[arg(long)]
        output: Option<String>,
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

    if matches!(cli.command, Commands::Outputs) {
        return player_ui::list_outputs();
    }
    let config = match cli.data_dir {
        Some(dir) => AppConfig::from_base_dir(dir),
        None => AppConfig::from_system_dirs()?,
    };

    let mut library = LibraryService::open(&config)?;

    match cli.command {
        Commands::Smart { action } => commands::smart::run(&library, action),
        Commands::Eq { action } => commands::eq::run(&library, action),
        Commands::Outputs => player_ui::list_outputs(),
        Commands::Replaygain { mode, track } => {
            let mode = if let Some(mode) = mode {
                library.set_gain_preference(AudioClient::Cli, mode)?;
                mode
            } else {
                library
                    .gain_preference(AudioClient::Cli)
                    .unwrap_or_else(|err| {
                        eprintln!("{err} Usando ReplayGain desligado.");
                        GainMode::Off
                    })
            };
            if let Some(id) = track {
                let volume = library.load_playback_state()?.volume.min(1.5);
                println!(
                    "Previsão · {}",
                    library.replay_gain(id, mode).report(volume)
                );
            } else {
                println!("ReplayGain {}", mode.label());
            }
            Ok(())
        }
        Commands::Covers { action } => {
            use spotibee_core::CoverMaintenance as M;
            let operation = match action {
                Covers::Clear => M::Clear,
                Covers::Repair => M::Repair,
                Covers::Verify => M::Verify,
            };
            let report = library.maintain_covers(operation, |r| {
                if r.checked % 100 == 0 {
                    eprintln!("{} capas verificadas", r.checked);
                }
            })?;
            println!(
                "Verificadas {} · recuperadas {} · indisponíveis {} · falhas {} · removidas {}",
                report.checked, report.recovered, report.unavailable, report.failed, report.cleared
            );
            anyhow::ensure!(report.failed == 0, "Falha na manutenção de capas");
            Ok(())
        }
        Commands::Verify { action } => {
            match action {
                Verify::Status => {}
                Verify::Pause => library.configure_verification(None, Some(true))?,
                Verify::Disable => library.configure_verification(Some(false), None)?,
                Verify::Resume | Verify::Start | Verify::Enable => {
                    library.configure_verification(
                        matches!(action, Verify::Enable).then_some(true),
                        Some(false),
                    )?;
                    library.verify_content(!matches!(action, Verify::Enable), || false)?;
                }
            }
            let p = library.verification_progress()?;
            println!(
                "Verificadas {} · pendentes {} · indisponíveis {} · automático {} · pausa {}",
                p.verified, p.pending, p.unavailable, p.automatic, p.paused
            );
            Ok(())
        }
        Commands::Reconcile {
            missing,
            action,
            present,
            after,
        } => {
            use spotibee_core::Reconciliation as R;
            let decision = match action {
                MoveAction::List => {
                    for id in library.move_candidates(missing, after)? {
                        println!("{id}");
                    }
                    return Ok(());
                }
                MoveAction::Independent => R::Independent,
                MoveAction::Defer => R::Defer,
                MoveAction::Associate => R::Associate,
                MoveAction::KeepOldRating => R::KeepOldRating,
                MoveAction::KeepNewRating => R::KeepNewRating,
            };
            library.reconcile_move(
                missing,
                present.ok_or_else(|| anyhow::anyhow!("Informe o ID da faixa disponível"))?,
                decision,
            )?;
            Ok(())
        }
        Commands::ConfirmRoot { path } => {
            library.confirm_root(&path)?;
            Ok(())
        }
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
            output,
        } => commands::play::run(
            library,
            &target,
            playlist.as_deref(),
            volume,
            output.as_deref(),
        ),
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
