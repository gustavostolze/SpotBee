use super::*;
use crate::db::unix_timestamp_secs;
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SmartKey {
    pub id: i64,
    pub revision: i64,
}

#[derive(Clone, Debug)]
pub struct SmartPlaylist {
    pub key: SmartKey,
    pub name: String,
    pub description: Option<String>,
    pub rule: SmartRule,
}

pub(crate) fn manual(conn: &Connection, id: i64) -> Result<()> {
    if conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM smart_revisions WHERE playlist_id=?1)",
        [id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(SpotibeeError::InvalidInput(
            "playlist inteligente, edite a regra ou congele uma cópia comum".into(),
        ));
    }
    Ok(())
}

pub(super) fn read(conn: &Connection, id: i64) -> Result<SmartPlaylist> {
    let mut stmt = conn.prepare_cached(
        "SELECT p.name,p.description,p.is_smart,p.smart_query,s.revision,
        EXISTS(SELECT 1 FROM playlist_tracks WHERE playlist_id=p.id)
        FROM playlists p JOIN smart_revisions s ON s.playlist_id=p.id WHERE p.id=?1",
    )?;
    let mut rows = stmt.query([id])?;
    let row = rows
        .next()?
        .ok_or_else(|| SpotibeeError::NotFound("playlist inteligente".into()))?;
    if row.get::<_, i64>(2)? != 1 || row.get::<_, bool>(5)? {
        return Err(SpotibeeError::InvalidInput(
            "playlist com relações ou formato conflitantes".into(),
        ));
    }
    let rule = SmartRule::parse(
        row.get_ref(3)?
            .as_str()
            .map_err(|_| SpotibeeError::InvalidInput("definição ausente ou inválida".into()))?,
    )?;
    Ok(SmartPlaylist {
        key: SmartKey {
            id,
            revision: row.get(4)?,
        },
        name: row.get(0)?,
        description: row.get(1)?,
        rule,
    })
}

fn current(conn: &Connection, key: SmartKey) -> Result<SmartPlaylist> {
    let playlist = read(conn, key.id)?;
    if playlist.key != key {
        return Err(SpotibeeError::InvalidInput(
            "playlist alterada. Recarregue antes de editar".into(),
        ));
    }
    Ok(playlist)
}

fn name<'a>(conn: &Connection, value: &'a str, except: Option<i64>) -> Result<&'a str> {
    let value = value.trim();
    if value.is_empty() || value.chars().any(char::is_control) {
        return Err(SpotibeeError::InvalidInput(
            "nome de playlist inválido".into(),
        ));
    }
    if conn
        .query_row(
            "SELECT id FROM playlists WHERE name=?1 COLLATE NOCASE AND id IS NOT ?2 LIMIT 1",
            params![value, except],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .is_some()
    {
        return Err(SpotibeeError::InvalidInput(
            "nome de playlist em uso".into(),
        ));
    }
    Ok(value)
}

fn insert(
    conn: &Connection,
    title: &str,
    description: Option<&str>,
    rule: &SmartRule,
) -> Result<SmartPlaylist> {
    let title = name(conn, title, None)?;
    conn.execute(
        "INSERT INTO playlists(name,description,is_smart,smart_query,created_at,updated_at)
        VALUES(?1,?2,1,?3,?4,?4)",
        params![title, description, rule.document()?, unix_timestamp_secs()],
    )?;
    read(conn, conn.last_insert_rowid())
}

impl LibraryService {
    pub fn smart_playlist(&self, id: i64) -> Result<SmartPlaylist> {
        read(self.db.conn(), id)
    }

    pub fn create_smart(
        &self,
        title: &str,
        description: Option<&str>,
        rule: &SmartRule,
    ) -> Result<SmartPlaylist> {
        let tx = self.db.conn().unchecked_transaction()?;
        let new = insert(&tx, title, description, rule)?;
        tx.commit()?;
        Ok(new)
    }

    pub fn duplicate_smart(&self, key: SmartKey, title: &str) -> Result<SmartPlaylist> {
        let tx = self.db.conn().unchecked_transaction()?;
        let old = current(&tx, key)?;
        let new = insert(&tx, title, old.description.as_deref(), &old.rule)?;
        tx.commit()?;
        Ok(new)
    }

    pub fn rename_smart(&self, key: SmartKey, title: &str) -> Result<SmartPlaylist> {
        let tx = self.db.conn().unchecked_transaction()?;
        current(&tx, key)?;
        let title = name(&tx, title, Some(key.id))?;
        tx.execute(
            "UPDATE playlists SET name=?1,updated_at=?2 WHERE id=?3",
            params![title, unix_timestamp_secs(), key.id],
        )?;
        let new = read(&tx, key.id)?;
        tx.commit()?;
        Ok(new)
    }

    pub fn edit_smart(&self, key: SmartKey, rule: &SmartRule) -> Result<SmartPlaylist> {
        let tx = self.db.conn().unchecked_transaction()?;
        current(&tx, key)?;
        tx.execute(
            "UPDATE playlists SET smart_query=?1,updated_at=?2 WHERE id=?3",
            params![rule.document()?, unix_timestamp_secs(), key.id],
        )?;
        let new = read(&tx, key.id)?;
        tx.commit()?;
        Ok(new)
    }

    pub fn delete_smart(&self, key: SmartKey) -> Result<()> {
        let tx = self.db.conn().unchecked_transaction()?;
        current(&tx, key)?;
        tx.execute("DELETE FROM playlists WHERE id=?1", [key.id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn freeze_smart(&self, key: SmartKey, title: &str) -> Result<i64> {
        let tx = self.db.conn().unchecked_transaction()?;
        let original = current(&tx, key)?;
        let title = name(&tx, title, None)?;
        let now = unix_timestamp_secs();
        let view = evaluation::evaluate(&tx, &original.rule, now)?;
        let id = library_repo::create_playlist(&tx, title, original.description.as_deref())?;
        let count = tx.execute(
            "INSERT INTO playlist_tracks(playlist_id,position,track_id,added_at)
            SELECT ?1,position-1,track_id,?2 FROM smart_result ORDER BY position",
            params![id, now],
        )?;
        if count != view.total {
            return Err(SpotibeeError::Queue("cópia incompleta da playlist".into()));
        }
        tx.commit()?;
        Ok(id)
    }
}
