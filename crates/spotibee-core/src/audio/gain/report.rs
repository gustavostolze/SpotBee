use super::*;
use crate::{Result, SpotibeeError};
use std::fmt;

impl GainMode {
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Album => "album",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Desligado",
            Self::Track => "Faixa",
            Self::Album => "Álbum",
        }
    }
}

impl std::str::FromStr for GainMode {
    type Err = SpotibeeError;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "off" | "desligado" => Ok(Self::Off),
            "track" | "faixa" => Ok(Self::Track),
            "album" | "álbum" => Ok(Self::Album),
            _ => Err(SpotibeeError::InvalidInput(
                "ReplayGain desconhecido. Use off, track ou album.".into(),
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GainReport {
    pub selected: GainMode,
    pub choice: GainChoice,
    pub target: GainLevel,
    pub delivered_factor: f32,
    pub moving: bool,
    pub waiting: bool,
    pub volume: f32,
    pub overload_risk: bool,
}

impl GainReport {
    pub(crate) fn new(selected: GainMode, stage: GainStage, volume: f32) -> Self {
        let choice = stage.choice;
        let peak = choice
            .peak
            .unwrap_or(1.)
            .max(choice.track_peak.unwrap_or_default());
        let delivered_factor = stage.factor();
        let overload_risk =
            volume > 1. && peak * f64::from(delivered_factor) * f64::from(volume) > 1.;
        Self {
            selected,
            choice,
            target: stage.level,
            delivered_factor,
            moving: stage.moving(),
            waiting: false,
            volume,
            overload_risk,
        }
    }
}

impl GainChoice {
    pub fn report(self, volume: f32) -> GainReport {
        GainReport::new(self.mode, GainStage::new(self), volume)
    }
}

impl fmt::Display for GainReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use GainSource::*;
        if self.waiting {
            return write!(
                f,
                "ReplayGain {} · aguardando áudio · volume {:.0}%",
                self.selected.label(),
                self.volume * 100.
            );
        }
        write!(
            f,
            "ReplayGain {} · {}",
            self.selected.label(),
            match self.choice.source {
                Disabled => "sem correção",
                Missing => "sem ganho",
                Unavailable => "consulta indisponível",
                Track if self.choice.mode == GainMode::Album => "faixa em substituição ao álbum",
                Track => "tag da faixa",
                Album => "tag do álbum",
            }
        )?;
        if let Some(db) = self.choice.requested_db {
            write!(f, " {db:+.2} dB")?;
            if let Some(p) = self.choice.peak {
                write!(f, " · pico {p:.3}")?;
            }
            write!(
                f,
                " · alvo {:+.2} dB ×{:.3}",
                self.target.effective_db, self.target.factor
            )?;
        }
        if self.choice.invalid {
            write!(f, " · campo inválido")?
        }
        if self.target.incomplete {
            write!(f, " · sem pico confiável")?
        }
        if self.target.inconsistent {
            write!(f, " · pico de faixa mais restritivo")?
        }
        if self.target.limited {
            write!(
                f,
                " · {}",
                if self.target.incomplete {
                    "aumento bloqueado"
                } else {
                    "limitado pelo pico"
                }
            )?;
        }
        if self.moving || self.selected != self.choice.mode {
            write!(f, " · em transição ×{:.3}", self.delivered_factor)?;
        }
        write!(f, " · volume {:.0}%", self.volume * 100.)?;
        if self.overload_risk {
            write!(f, " · risco de saturação após o ganho")?;
        }
        Ok(())
    }
}
