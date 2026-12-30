use super::*;
use crate::db::unix_timestamp_secs;
use rusqlite::{Connection, OptionalExtension};

pub(crate) fn dynamic(conn: &Connection, id: i64) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM smart_revisions WHERE playlist_id=?1)",
        [id],
        |r| r.get(0),
    )?)
}

pub(crate) fn prepare(conn: &Connection, id: i64) -> Result<SmartEvaluation> {
    let list = definitions::read(conn, id)?;
    evaluation::evaluate(conn, &list.rule, unix_timestamp_secs())
}

impl LibraryService {
    pub(crate) fn with_smart<T>(
        &self,
        id: i64,
        query: impl FnOnce(&Connection, &SmartEvaluation) -> Result<T>,
    ) -> Result<T> {
        let tx = self.db.conn().unchecked_transaction()?;
        let now = unix_timestamp_secs();
        let mut current = self.smart.borrow_mut();
        let reusable = if let Some((cached, view)) = current.as_ref() {
            *cached == id && !view.expired(now) && view.valid(&tx)?
        } else {
            false
        };
        if !reusable {
            let view = prepare(&tx, id)?;
            *current = Some((id, view));
        }
        let (_, view) = current
            .as_ref()
            .ok_or_else(|| SpotibeeError::Queue("captura indisponível".into()))?;
        let result = query(&tx, view)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn smart_current(&self, id: i64, revision: crate::ViewRevision) -> Result<bool> {
        let now = unix_timestamp_secs();
        Ok(self.smart.borrow().as_ref().is_some_and(|(cached, view)| {
            *cached == id && !view.expired(now) && view.revision == revision
        }) && self.view_revision()? == revision)
    }

    pub(crate) fn smart_covers(&self, id: i64) -> Result<Vec<PathBuf>> {
        let custom=self.db.conn().query_row("SELECT aw.cache_path FROM playlists p JOIN artwork aw ON aw.id=p.artwork_id WHERE p.id=?1",[id],|r|r.get::<_,String>(0)).optional()?;
        if let Some(path) = custom {
            return Ok(vec![path.into()]);
        }
        self.with_smart(id,|conn,_|{
            let mut stmt=conn.prepare_cached("SELECT aw.cache_path FROM smart_result s JOIN tracks t ON t.id=s.track_id
                LEFT JOIN albums al ON al.id=t.album_id JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
                GROUP BY aw.id ORDER BY min(s.position) LIMIT 4")?;
            Ok(stmt.query_map([],|r|r.get::<_,String>(0).map(PathBuf::from))?.collect::<rusqlite::Result<_>>()?)
        })
    }
}
