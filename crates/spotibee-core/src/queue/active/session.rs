use super::*;
use crate::PlaybackState;

impl ActiveQueue {
    pub fn save(&mut self, state: &PlaybackState, current: Option<i64>) -> Result<()> {
        let tx = self.db.conn().unchecked_transaction()?;
        let Some(id) = current else {
            tx.execute_batch("DELETE FROM desktop_session; DELETE FROM desktop_queue; DELETE FROM desktop_history;")?;
            tx.commit()?;
            self.dirty = true;
            self.saved_history = 0;
            return Ok(());
        };
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM active WHERE position=?1 AND id=?2)",
            params![self.index, id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        if self.dirty {
            tx.execute_batch("DELETE FROM desktop_queue;
                INSERT INTO desktop_queue SELECT id,position,manual,track_id,source_id,original FROM active;
                DELETE FROM desktop_history;
                INSERT INTO desktop_history SELECT seq,occurrence FROM trail;")?;
        } else if self.history > self.saved_history {
            tx.execute(
                "DELETE FROM desktop_history WHERE seq>?1",
                [self.saved_history],
            )?;
            tx.execute(
                "INSERT INTO desktop_history SELECT seq,occurrence FROM trail WHERE seq>?1",
                [self.saved_history],
            )?;
        }
        tx.execute("INSERT OR REPLACE INTO desktop_session(id,current_id,seek_ms,volume,repeat_mode,seed,history)
            VALUES(1,?1,?2,?3,?4,?5,?6)",params![id,state.seek_ms,state.volume,state.repeat_mode.as_str(),self.seed,self.history])?;
        tx.commit()?;
        self.dirty = false;
        self.saved_history = self.history;
        Ok(())
    }

    pub fn restore(db: Database) -> Result<Option<(Self, PlaybackState)>> {
        Self::initialize(&db)?;
        let tx = db.conn().unchecked_transaction()?;
        let Some((index, seek_ms, volume, mode, seed, history)) = tx.query_row(
            "SELECT position,seek_ms,volume,repeat_mode,seed,history FROM desktop_session s
            JOIN desktop_queue q ON q.id=s.current_id JOIN tracks t ON t.id=q.track_id WHERE t.is_missing=0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?,
                r.get::<_, Option<i64>>(4)?, r.get(5)?)),
        ).optional()? else {
            return Ok(None);
        };
        let len = tx.execute(
            "INSERT INTO active(id,position,manual,track_id,source_id,original)
            SELECT id,position,manual,track_id,source_id,original FROM desktop_queue",
            [],
        )?;
        tx.execute(
            "INSERT INTO trail SELECT seq,occurrence FROM desktop_history",
            [],
        )?;
        tx.commit()?;
        let state = PlaybackState {
            current_position: Some(index),
            seek_ms,
            volume,
            repeat_mode: RepeatMode::parse(&mode),
            shuffle: seed.is_some(),
        };
        Ok(Some((
            Self {
                db,
                index,
                len,
                seed,
                history,
                dirty: false,
                saved_history: history,
            },
            state,
        )))
    }
}
