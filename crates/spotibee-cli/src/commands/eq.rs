use anyhow::Result;
use clap::Subcommand;
use spotibee_core::{
    AudioClient::Cli, EQ_HZ, EqAction, EqCurve, EqPreset, LibraryService, PresetKey,
};

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Lista IDs e revisões.
    List,
    /// Cria uma cópia da curva atual sem alterar a seleção.
    Create {
        name: String,
    },
    Select {
        id: i64,
        revision: i64,
    },
    /// Substitui explicitamente o preset pela curva atual.
    Save {
        id: i64,
        revision: i64,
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
    Delete {
        id: i64,
        revision: i64,
    },
    /// Ajusta uma banda em Hz ou o pré-ganho (pre), de −12 a +12 dB.
    Set {
        band: String,
        #[arg(allow_negative_numbers = true)]
        db: f32,
    },
    Flat,
    On,
    Off,
    /// Simula a curva em uma taxa de saída.
    Status {
        #[arg(long, default_value_t = 48000)]
        rate: u32,
    },
}

fn show(p: &EqPreset) {
    println!(
        "{} r{} · {} · pré {:+.1} dB · {:?}",
        p.key.id,
        p.key.revision,
        p.name,
        p.curve.preamp(),
        p.curve.bands()
    );
}

pub fn run(lib: &LibraryService, action: Option<Action>) -> Result<()> {
    use Action::*;
    let mut rate = 48000;
    let change = match action.unwrap_or(Status { rate }) {
        List => {
            println!("Plano · pré e bandas em zero");
            for page in 0.. {
                let result = lib.presets(page * 100)?;
                for item in &result.items {
                    show(item);
                }
                if result.invalid > 0 {
                    eprintln!("{} preset(s) incompatíveis ou inválidos", result.invalid);
                }
                if !result.more {
                    break;
                }
            }
            return Ok(());
        }
        Create { name } => {
            show(&lib.create_preset(&name, lib.eq_preference(Cli)?.settings.curve)?);
            return Ok(());
        }
        Select { id, revision } => Some(EqAction::Select(PresetKey { id, revision })),
        Save { id, revision } => {
            show(&lib.save_preset(Cli, PresetKey { id, revision })?);
            return Ok(());
        }
        Rename { id, revision, name } => {
            show(&lib.rename_preset(PresetKey { id, revision }, &name)?);
            return Ok(());
        }
        Duplicate { id, revision, name } => {
            show(&lib.duplicate_preset(PresetKey { id, revision }, &name)?);
            return Ok(());
        }
        Delete { id, revision } => {
            lib.delete_preset(PresetKey { id, revision })?;
            None
        }
        On => Some(EqAction::Enabled(true)),
        Off => Some(EqAction::Enabled(false)),
        Flat => Some(EqAction::Flat),
        Set { band, db } => {
            let original = lib.eq_preference(Cli)?.settings.curve;
            let curve = if band == "pre" {
                EqCurve::new(db, original.bands())?
            } else {
                original.band(band.parse()?, db)?
            };
            Some(EqAction::Adjust(curve))
        }
        Status { rate: r } => {
            rate = r;
            None
        }
    };
    let pref = match change {
        Some(a) => lib.configure_eq(Cli, a)?,
        None => lib.eq_preference(Cli)?,
    };
    let volume = lib.load_playback_state()?.volume.min(1.5);
    println!(
        "{} · previsão · {}",
        pref.label(),
        pref.settings.describe(rate, volume)?
    );
    for (hz, db) in EQ_HZ.into_iter().zip(pref.settings.curve.bands()) {
        print!("{hz} Hz {db:+.1} dB  ");
    }
    println!();
    Ok(())
}
