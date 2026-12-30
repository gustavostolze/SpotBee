use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension, params};

use crate::db::unix_timestamp_secs;
use crate::error::Result;
use crate::model::{PlaybackState, QueueItem, RepeatMode, TrackSummary};

/// Substitui toda a fila persistida pela sequência fornecida de `track_id`s.
pub fn replace_queue(conn: &mut Connection, track_ids: &[i64]) -> Result<()> {
    let tx = conn.transaction()?;
    write_queue(&tx, track_ids)?;
    tx.commit()?;
    Ok(())
}

/// Confirma a fila e seu cursor juntos somente após abrir a primeira faixa.
pub fn save_session(conn: &mut Connection, track_ids: &[i64], state: &PlaybackState) -> Result<()> {
    let tx = conn.transaction()?;
    write_queue(&tx, track_ids)?;
    save_playback_state(&tx, state)?;
    tx.commit()?;
    Ok(())
}

fn write_queue(tx: &rusqlite::Transaction<'_>, track_ids: &[i64]) -> Result<()> {
    tx.execute("DELETE FROM playback_queue", [])?;

    let now = unix_timestamp_secs();
    {
        let mut stmt = tx.prepare(
            "INSERT INTO playback_queue (position, track_id, added_at) VALUES (?1, ?2, ?3)",
        )?;
        for (idx, track_id) in track_ids.iter().enumerate() {
            let pos = i64::try_from(idx).unwrap_or(i64::MAX);
            stmt.execute(params![pos, track_id, now])?;
        }
    }

    Ok(())
}

/// Carrega a fila persistida ordenada por `position`.
pub fn load_queue(conn: &Connection) -> Result<Vec<QueueItem>> {
    load_queue_page(conn, u32::MAX, 0)
}

pub fn load_queue_page(conn: &Connection, limit: u32, offset: u32) -> Result<Vec<QueueItem>> {
    let mut stmt = conn.prepare(
        "SELECT
            q.position,
            t.id, t.path, t.title, ar.name, al.title,
            t.track_number, t.disc_number, t.year, t.duration_ms, t.codec, t.is_missing
         FROM playback_queue q
         JOIN tracks t ON t.id = q.track_id
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         LEFT JOIN albums al ON al.id = t.album_id
         ORDER BY q.position ASC LIMIT ?1 OFFSET ?2",
    )?;

    let items = stmt
        .query_map(params![limit, offset], |row| {
            let pos = usize::try_from(row.get::<_, i64>(0)?.max(0)).unwrap_or(0);
            Ok(QueueItem {
                position: pos,
                track: TrackSummary {
                    id: row.get(1)?,
                    path: PathBuf::from(row.get::<_, String>(2)?),
                    title: row.get(3)?,
                    artist: row.get(4)?,
                    album: row.get(5)?,
                    track_number: row.get(6)?,
                    disc_number: row.get(7)?,
                    year: row.get(8)?,
                    duration_ms: u64::try_from(row.get::<_, i64>(9)?.max(0)).unwrap_or(0),
                    codec: row.get(10)?,
                    is_missing: row.get::<_, i64>(11)? != 0,
                },
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    Ok(items)
}

/// Persiste o estado singleton do player (`playback_state`).
pub fn save_playback_state(conn: &Connection, state: &PlaybackState) -> Result<()> {
    let current_pos = state
        .current_position
        .and_then(|pos| i64::try_from(pos).ok());
    let seek_ms = i64::try_from(state.seek_ms).unwrap_or(i64::MAX);
    let volume = f64::from(crate::model::playback::checked_volume(state.volume)?);
    let shuffle = i64::from(state.shuffle);
    let now = unix_timestamp_secs();

    conn.execute(
        "INSERT INTO playback_state (id, current_position, seek_ms, volume, repeat_mode, shuffle, updated_at)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET
            current_position = excluded.current_position,
            seek_ms = excluded.seek_ms,
            volume = excluded.volume,
            repeat_mode = excluded.repeat_mode,
            shuffle = excluded.shuffle,
            updated_at = excluded.updated_at",
        params![
            current_pos,
            seek_ms,
            volume,
            state.repeat_mode.as_str(),
            shuffle,
            now
        ],
    )?;

    Ok(())
}

/// Carrega o estado salvo do player ou devolve o padrão caso nunca tenha sido persistido.
pub fn load_playback_state(conn: &Connection) -> Result<PlaybackState> {
    let state = conn
        .query_row(
            "SELECT current_position, seek_ms, volume, repeat_mode, shuffle
             FROM playback_state WHERE id = 1",
            [],
            |row| {
                let current_position = row
                    .get::<_, Option<i64>>(0)?
                    .and_then(|v| usize::try_from(v).ok());
                let seek_ms = u64::try_from(row.get::<_, i64>(1)?.max(0)).unwrap_or(0);
                let volume = row.get::<_, f64>(2)? as f32;
                let repeat_str: String = row.get(3)?;
                let shuffle = row.get::<_, i64>(4)? != 0;

                Ok(PlaybackState {
                    current_position,
                    seek_ms,
                    volume,
                    repeat_mode: RepeatMode::parse(&repeat_str),
                    shuffle,
                })
            },
        )
        .optional()?;

    let mut state = state.unwrap_or_default();
    state.volume = crate::model::playback::checked_volume(state.volume)?;
    Ok(state)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::db::Database;

    #[test]
    fn salva_e_carrega_estado_de_reproducao() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(
            load_playback_state(db.conn()).unwrap(),
            PlaybackState::default()
        );

        let expected = PlaybackState {
            current_position: Some(3),
            seek_ms: 42_500,
            volume: 0.75,
            repeat_mode: RepeatMode::All,
            shuffle: true,
        };
        save_playback_state(db.conn(), &expected).unwrap();
        let loaded = load_playback_state(db.conn()).unwrap();
        assert_eq!(loaded, expected);
    }

    #[test]
    fn r06_volume_persistido_e_restaurado_precisa_ser_finito() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.conn();
        save_playback_state(conn, &PlaybackState::default()).unwrap();
        assert!(
            save_playback_state(
                conn,
                &PlaybackState {
                    volume: f32::INFINITY,
                    ..Default::default()
                }
            )
            .is_err()
        );
        conn.execute("UPDATE playback_state SET volume=1e999", [])
            .unwrap();
        assert!(load_playback_state(conn).is_err());
    }
}
