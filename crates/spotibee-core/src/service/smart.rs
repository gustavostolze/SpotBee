mod collection;
pub(crate) use collection::{dynamic, prepare};
mod definitions;
pub(crate) use definitions::manual;
pub use definitions::{SmartKey, SmartPlaylist};
mod evaluation;
pub use evaluation::SmartEvaluation;

use super::*;
use crate::model::smart::*;
#[cfg(test)]
mod tests;

use rusqlite::{params_from_iter, types::Value};

const SOURCE: &str = " FROM tracks t LEFT JOIN artists ar ON ar.id=t.primary_artist_id
 LEFT JOIN albums al ON al.id=t.album_id WHERE t.is_missing=0 AND ";

/// A estrutura vem exclusivamente dos enums. Texto, tempos, IDs e números
/// ficam separados no vetor de parâmetros, inclusive em grupos aninhados.
struct Query {
    sql: String,
    values: Vec<Value>,
    now: i64,
}

impl Query {
    fn push(&mut self, literal: &'static str) {
        self.sql.push_str(literal);
    }
    fn bind(&mut self, value: impl Into<Value>) {
        self.sql.push('?');
        self.values.push(value.into());
    }

    fn predicate(&mut self, rule: &Rule) {
        self.push("(");
        match rule {
            Rule::All(items) | Rule::Any(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.push(if matches!(rule, Rule::All(_)) {
                            " AND "
                        } else {
                            " OR "
                        });
                    }
                    self.predicate(item);
                }
            }
            Rule::Not(item) => {
                self.push("NOT ");
                self.predicate(item);
            }
            Rule::Available => self.push("1"),
            Rule::Unrated => self.push("t.rating IS NULL"),
            Rule::NeverPlayed => self.push("t.last_played_at IS NULL"),
            Rule::Favorite(value) => {
                if !value {
                    self.push("NOT ");
                }
                self.push("EXISTS(SELECT 1 FROM favorites f WHERE f.track_id=t.id)");
            }
            Rule::Time(field, op) => {
                self.push(match field {
                    TimeField::Added => "t.added_at",
                    TimeField::LastPlayed => "t.last_played_at",
                });
                match *op {
                    TimeOp::Before(t) => {
                        self.push("<");
                        self.bind(t);
                    }
                    TimeOp::Since(t) => {
                        self.push(">=");
                        self.bind(t);
                    }
                    TimeOp::LastDays(days) => {
                        self.push(" BETWEEN ");
                        self.bind(self.now.saturating_sub(i64::from(days) * 86400));
                        self.push(" AND ");
                        self.bind(self.now);
                    }
                    TimeOp::OlderDays(days) => {
                        self.push("<");
                        self.bind(self.now.saturating_sub(i64::from(days) * 86400));
                    }
                }
            }
            Rule::Number(field, op) => self.number(*field, *op),
            Rule::Text(field, op) => self.text(*field, op),
        }
        self.push(")");
    }

    fn number(&mut self, field: NumberField, op: NumberOp) {
        use NumberField::*;
        use NumberOp::*;
        self.push(match field {
            Year => "t.year",
            DurationMs => "t.duration_ms",
            Rating => "t.rating",
            Plays => "t.play_count",
            Bpm => "(SELECT max(smart_bpm(tag_val)",
        });
        let (symbol, n) = match op {
            Eq(v) => ("=", v),
            Gt(v) => (">", v),
            Ge(v) => (">=", v),
            Lt(v) => ("<", v),
            Le(v) => ("<=", v),
            Between(v, _) => (" BETWEEN ", v),
        };
        let scale = if field == Rating { 20. } else { 1. };
        self.push(symbol);
        self.bind(n * scale);
        if let Between(_, end) = op {
            self.push(" AND ");
            self.bind(end * scale);
        }
        if field == Bpm {
            self.push(") FROM track_extra_tags WHERE track_id=t.id AND tag_key='bpm')");
        }
    }

    // MAX ignora ausências. Sem valor válido, o resultado é NULL, inclusive
    // ao negar a condição. Presença e ausência são predicados explícitos.
    fn text(&mut self, field: TextField, op: &TextOp) {
        use TextField::*;
        let multiple = !matches!(field, Title | Album);
        if multiple {
            self.push("(SELECT max(");
        }
        if matches!(op, TextOp::Contains(_) | TextOp::StartsWith(_)) {
            self.push("instr(");
        }
        self.push(match field {
            Title => "smart_fold(t.title)",
            Album => "smart_fold(al.title)",
            _ => "smart_fold(value)",
        });
        match op {
            TextOp::Eq(text) => {
                self.push("=");
                self.bind(crate::db::fold(text));
            }
            TextOp::Contains(text) | TextOp::StartsWith(text) => {
                self.push(",");
                self.bind(crate::db::fold(text));
                self.push(if matches!(op, TextOp::Contains(_)) {
                    ")>0"
                } else {
                    ")=1"
                });
            }
            _ => {}
        }
        if multiple {
            self.push(") FROM (");
            match field{
                Artist=>self.push("SELECT ar.name value UNION ALL SELECT a.name FROM track_artists x JOIN artists a ON a.id=x.artist_id WHERE x.track_id=t.id AND x.role IN ('artist','featuring')"),
                AlbumArtist=>self.push("SELECT name value FROM artists WHERE id=al.album_artist_id UNION ALL SELECT a.name FROM track_artists x JOIN artists a ON a.id=x.artist_id WHERE x.track_id=t.id AND x.role='album_artist'"),
                Genre=>self.push("SELECT g.name value FROM track_genres x JOIN genres g ON g.id=x.genre_id WHERE x.track_id=t.id"),
                _=>{
                    self.push("SELECT tag_val value FROM track_extra_tags WHERE track_id=t.id AND tag_key=");
                    self.bind(match field{Comment=>"comment",Mood=>"mood",Label=>"label",Grouping=>"grouping",Isrc=>"isrc",InitialKey=>"initial_key",_=>""}.to_owned());
                }
            }
            self.push("))");
        }
        match op {
            TextOp::Present => self.push(" IS NOT NULL"),
            TextOp::Absent => self.push(" IS NULL"),
            _ => {}
        }
    }
}

impl LibraryService {
    /// Testa só o predicado de uma faixa, antes da ordenação e do limite.
    pub fn matches_smart(&self, def: &SmartRule, id: i64, now: i64) -> Result<bool> {
        let mut q = Query {
            sql: "SELECT EXISTS(SELECT 1".into(),
            values: Vec::new(),
            now,
        };
        q.push(SOURCE);
        q.push("t.id=");
        q.bind(id);
        q.push(" AND ");
        q.predicate(&def.0.rule);
        q.push(")");
        Ok(self
            .db
            .conn()
            .query_row(&q.sql, params_from_iter(q.values), |r| r.get(0))?)
    }
}
