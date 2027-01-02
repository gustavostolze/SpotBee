//! Documento de playlist inteligente. A fachada só recebe regras validadas.
use crate::{Result, SpotibeeError};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

pub const MAX_DOCUMENT: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct SmartRule(pub(crate) Definition);

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub version: u32,
    pub rule: Rule,
    #[serde(default)]
    pub order: Order,
    #[serde(default)]
    pub descending: bool,
    #[serde(default)]
    pub never_first: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    Title,
    Artist,
    Album,
    Year,
    DurationMs,
    Rating,
    Plays,
    LastPlayed,
    Added,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    All(Vec<Rule>),
    Any(Vec<Rule>),
    Not(Box<Rule>),
    Text(TextField, TextOp),
    Number(NumberField, NumberOp),
    Time(TimeField, TimeOp),
    Available,
    Favorite(bool),
    Unrated,
    NeverPlayed,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextField {
    Title,
    Artist,
    AlbumArtist,
    Album,
    Genre,
    Comment,
    Mood,
    Label,
    Grouping,
    Isrc,
    InitialKey,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TextOp {
    Eq(String),
    Contains(String),
    StartsWith(String),
    Present,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberField {
    Year,
    DurationMs,
    Rating,
    Plays,
    Bpm,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NumberOp {
    Eq(f64),
    Lt(f64),
    Le(f64),
    Gt(f64),
    Ge(f64),
    Between(f64, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeField {
    LastPlayed,
    Added,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeOp {
    Before(i64),
    Since(i64),
    LastDays(u32),
    OlderDays(u32),
}

fn invalid(message: impl std::fmt::Display) -> SpotibeeError {
    SpotibeeError::InvalidInput(format!("regra de playlist · {message}"))
}

impl SmartRule {
    pub fn parse(json: &str) -> Result<Self> {
        if json.len() > MAX_DOCUMENT {
            return Err(invalid("documento acima de 64 KiB"));
        }
        let d: Definition = serde_json::from_str(json).map_err(invalid)?;
        if d.version != 1 {
            return Err(invalid(format!("versão {} incompatível", d.version)));
        }
        if d.limit == Some(0) {
            return Err(invalid("o limite precisa ser positivo"));
        }
        if d.never_first && d.order != Order::LastPlayed {
            return Err(invalid(
                "nunca tocadas primeiro exige ordem por última execução",
            ));
        }
        d.rule.validate(0, &mut 0, "rule")?;
        Ok(Self(d))
    }

    /// Rascunho para edição visual. Só a regra validada pode chegar ao serviço.
    pub fn definition(&self) -> &Definition {
        &self.0
    }

    pub fn from_definition(draft: &Definition) -> Result<Self> {
        Self::parse(&serde_json::to_string(draft).map_err(invalid)?)
    }

    pub fn document(&self) -> Result<String> {
        serde_json::to_string(&self.0).map_err(invalid)
    }
}

impl Rule {
    fn validate(&self, depth: usize, count: &mut usize, path: &str) -> Result<()> {
        let fail = |why: &str| invalid(format!("{path} · {why}"));
        if depth >= 5 && matches!(self, Self::All(_) | Self::Any(_) | Self::Not(_)) {
            return Err(fail("máximo de 5 níveis"));
        }
        match self {
            Self::All(items) | Self::Any(items) => {
                if items.is_empty() {
                    return Err(fail(
                        "grupo vazio, use available para todo o acervo disponível",
                    ));
                }
                for (i, item) in items.iter().enumerate() {
                    item.validate(depth + 1, count, &format!("{path}[{i}]"))?;
                }
                return Ok(());
            }
            Self::Not(item) => return item.validate(depth + 1, count, &format!("{path}.not")),
            Self::Text(_, TextOp::Eq(s) | TextOp::Contains(s) | TextOp::StartsWith(s))
                if s.trim().is_empty() || s.chars().count() > 256 =>
            {
                return Err(fail("texto vazio ou acima de 256 caracteres"));
            }
            Self::Time(_, TimeOp::LastDays(0) | TimeOp::OlderDays(0)) => {
                return Err(fail("use um número positivo de dias"));
            }
            Self::Number(field, op) => {
                use NumberOp::*;
                let (lo, hi) = match *op {
                    Eq(n) | Lt(n) | Gt(n) | Le(n) | Ge(n) => (n, n),
                    Between(a, b) => (a, b),
                };
                if lo > hi {
                    return Err(fail("intervalo invertido"));
                }
                for value in [lo, hi] {
                    let valid = match field {
                        NumberField::Bpm => value > 0.,
                        NumberField::Rating => {
                            (0.0..=5.).contains(&value) && (value * 2.).fract() == 0.
                        }
                        _ => value >= 0. && value.fract() == 0. && value <= 9007199254740991.,
                    };
                    if !value.is_finite() || !valid {
                        return Err(fail("valor incompatível com o campo numérico"));
                    }
                }
            }
            _ => {}
        }
        *count += 1;
        if *count > 64 {
            return Err(fail("máximo de 64 condições"));
        }
        Ok(())
    }
}

pub fn parse_bpm(text: &str) -> Option<f64> {
    let text = text.trim();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !text
        .split_once('.')
        .map_or_else(|| digits(text), |(a, b)| digits(a) && digits(b))
    {
        return None;
    }
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
}
