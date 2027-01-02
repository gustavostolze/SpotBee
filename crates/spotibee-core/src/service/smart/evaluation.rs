use super::*;
use rusqlite::{Connection, params};

/// A conexão mantém uma captura temporária por vez, somente posição e ID.
/// Nenhuma transação fica aberta entre chamadas de página.
#[derive(Clone, Debug)]
pub struct SmartEvaluation {
    pub total: usize,
    pub reference: i64,
    pub expires: Option<i64>,
    pub revision: crate::ViewRevision,
    token: [u8; 16],
}

impl SmartEvaluation {
    pub(super) fn valid(&self, conn: &Connection) -> Result<bool> {
        Ok(batch::revision(conn)? == self.revision
            && conn.query_row("SELECT token=?1 FROM smart_token", [self.token], |r| {
                r.get::<_, bool>(0)
            })?)
    }

    pub fn expired(&self, now: i64) -> bool {
        now < self.reference || self.expires.is_some_and(|time| time <= now)
    }
}

impl Query {
    pub(super) fn selection(def: &Definition, now: i64) -> Self {
        let mut q = Self {
            sql: "SELECT t.id".into(),
            values: Vec::new(),
            now,
        };
        q.push(SOURCE);
        q.predicate(&def.rule);
        q.push(" ORDER BY ");
        q.push(match def.order {
            Order::Title => "t.title COLLATE NOCASE",
            Order::Artist => "ar.name COLLATE NOCASE",
            Order::Album => "al.title COLLATE NOCASE",
            Order::Year => "t.year",
            Order::DurationMs => "t.duration_ms",
            Order::Rating => "t.rating",
            Order::Plays => "t.play_count",
            Order::LastPlayed => "t.last_played_at",
            Order::Added => "t.added_at",
        });
        if def.descending {
            q.push(" DESC");
        }
        q.push(if def.never_first {
            " NULLS FIRST,t.id"
        } else {
            " NULLS LAST,t.id"
        });
        if let Some(limit) = def.limit {
            q.push(" LIMIT ");
            q.bind(limit);
        }
        q
    }
}

fn deadline(conn: &Connection, rule: &Rule, now: i64) -> Result<Option<i64>> {
    match rule {
        Rule::All(items) | Rule::Any(items) => {
            let mut first = None;
            for item in items {
                first = first.into_iter().chain(deadline(conn, item, now)?).min();
            }
            Ok(first)
        }
        Rule::Not(item) => deadline(conn, item, now),
        Rule::Time(field, op @ (TimeOp::LastDays(days) | TimeOp::OlderDays(days))) => {
            let width = i64::from(*days) * 86400;
            let sql = match field {
                TimeField::LastPlayed => {
                    "SELECT min(last_played_at),min(last_played_at) FILTER(WHERE last_played_at>?2) FROM tracks WHERE is_missing=0 AND last_played_at>=?1"
                }
                TimeField::Added => {
                    "SELECT min(added_at),min(added_at) FILTER(WHERE added_at>?2) FROM tracks WHERE is_missing=0 AND added_at>=?1"
                }
            };
            let (stamp, future) =
                conn.query_row(sql, params![now.saturating_sub(width), now], |r| {
                    Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?))
                })?;
            let out = stamp.and_then(|t| t.checked_add(width + 1));
            if matches!(op, TimeOp::LastDays(_)) {
                Ok(out.into_iter().chain(future).min())
            } else {
                Ok(out)
            }
        }
        _ => Ok(None),
    }
}

pub(crate) fn evaluate(conn: &Connection, rule: &SmartRule, now: i64) -> Result<SmartEvaluation> {
    conn.execute_batch("CREATE TEMP TABLE IF NOT EXISTS smart_result(position INTEGER PRIMARY KEY,track_id INTEGER NOT NULL);
        CREATE TEMP TABLE IF NOT EXISTS smart_token(token BLOB NOT NULL);
        DELETE FROM smart_result; DELETE FROM smart_token; INSERT INTO smart_token VALUES(randomblob(16));")?;
    let token = conn.query_row("SELECT token FROM smart_token", [], |r| r.get(0))?;
    let revision = batch::revision(conn)?;
    let mut q = Query::selection(&rule.0, now);
    q.sql.insert_str(0, "INSERT INTO smart_result(track_id) ");
    let total = conn.execute(&q.sql, params_from_iter(q.values))?;
    let expires = deadline(conn, &rule.0.rule, now)?;
    Ok(SmartEvaluation {
        token,
        revision,
        reference: now,
        expires,
        total,
    })
}

impl LibraryService {
    pub fn evaluate_smart(&self, rule: &SmartRule, now: i64) -> Result<SmartEvaluation> {
        let tx = self.db.conn().unchecked_transaction()?;
        let view = evaluate(&tx, rule, now)?;
        tx.commit()?;
        Ok(view)
    }

    pub fn smart_page(
        &self,
        view: &SmartEvaluation,
        filter: &str,
        order: Option<TrackOrder>,
        limit: usize,
        offset: usize,
    ) -> Result<(usize, Vec<LibraryTrack>)> {
        let tx = self.db.conn().unchecked_transaction()?;
        if !view.valid(&tx)? {
            return Err(SpotibeeError::InvalidInput(
                "avaliação desatualizada, recarregue a playlist".into(),
            ));
        }
        let result =
            browse::smart_page(&tx, view.total, None, filter, order, limit.min(512), offset)?;
        tx.commit()?;
        Ok(result)
    }
}
