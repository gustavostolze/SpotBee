use super::*;
use crate::PlaybackState;

impl ActiveQueue {
    #[cfg(test)]
    pub fn save(&mut self, state: &PlaybackState, current: Option<i64>) -> Result<()> {
        self.save_before(state, current, None)
    }

    pub fn save_before(
        &mut self,
        state: &PlaybackState,
        current: Option<i64>,
        deadline: Option<std::time::Instant>,
    ) -> Result<()> {
        let check = || {
            if deadline.is_some_and(|t| std::time::Instant::now() >= t) {
                return Err(SpotibeeError::Queue("prazo de gravação esgotado".into()));
            }
            Ok(())
        };
        check()?;
        if current.is_some() && state.current_position.is_some_and(|i| i != self.index) {
            return Err(SpotibeeError::Queue("índice diverge da ocorrência".into()));
        }
        let tx = self.db.conn().unchecked_transaction()?;
        if let Some(id) = current
            && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM active WHERE position=?1 AND id=?2)",
                params![self.index, id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(SpotibeeError::Queue(
                "cursor alterado antes da gravação".into(),
            ));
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
            VALUES(1,?1,?2,?3,?4,?5,?6)",params![current,if current.is_some() {state.seek_ms} else {0},state.volume,state.repeat_mode.as_str(),self.seed,self.history])?;
        tx.execute("DELETE FROM pending_advance WHERE client='desktop'", [])?;
        if self.resume_next
            && let Some(id) = current
        {
            tx.execute(
                "INSERT INTO pending_advance SELECT 'desktop',id,track_id FROM active WHERE id=?1",
                [id],
            )?;
        }
        check()?;
        tx.commit()?;
        self.dirty = false;
        self.saved_history = self.history;
        Ok(())
    }

    pub fn restore(db: Database) -> Result<Option<(Self, PlaybackState)>> {
        Self::initialize(&db)?;
        let tx = db.conn().unchecked_transaction()?;
        let Some((old_id, boundary, seek, volume, mode, seed, history)) = tx.query_row(
            "SELECT current_id,coalesce(q.position,p.position),seek_ms,volume,repeat_mode,seed,history
             FROM desktop_session s LEFT JOIN desktop_queue q ON q.id=s.current_id
             LEFT JOIN pending_desktop p ON p.id=s.current_id",
            [],
            |r| Ok((r.get::<_,Option<i64>>(0)?, r.get::<_,Option<usize>>(1)?, r.get(2)?, r.get(3)?,
                r.get::<_, String>(4)?, r.get::<_, Option<i64>>(5)?, r.get(6)?)),
        ).optional()? else {
            return Ok(None);
        };
        // Mantém ausências reversíveis. Só a exclusão definitiva abre lacunas.
        let len = tx.execute(
            "INSERT INTO active(id,position,manual,track_id,source_id,original)
             SELECT q.id,row_number() OVER (ORDER BY q.position)-1,q.manual,q.track_id,q.source_id,q.original
             FROM desktop_queue q JOIN tracks t ON t.id=q.track_id", [],
        )?;
        tx.execute(
            "INSERT INTO trail SELECT seq,occurrence FROM desktop_history JOIN active ON id=occurrence", [],
        )?;
        let same = tx
            .query_row("SELECT position FROM active WHERE id=?1", [old_id], |r| {
                r.get::<_, usize>(0)
            })
            .optional()?;
        let current_position = match same {
            Some(pos) => Some(pos),
            None => tx
                .query_row(
                    "SELECT a.position FROM desktop_queue q JOIN active a ON a.id=q.id
                 JOIN tracks t ON t.id=a.track_id WHERE q.position>?1 AND t.is_missing=0
                 ORDER BY q.position LIMIT 1",
                    [boundary],
                    |r| r.get(0),
                )
                .optional()?,
        };
        let resume_next=same.is_some() && tx.query_row("SELECT EXISTS(SELECT 1 FROM pending_advance p JOIN active a ON a.id=p.cursor AND a.track_id=p.track_id WHERE p.client='desktop' AND a.id=?1)",[old_id],|r|r.get::<_,bool>(0))?;
        tx.commit()?;
        let state = PlaybackState {
            current_position,
            seek_ms: if same.is_some() { seek } else { 0 },
            volume: crate::model::playback::checked_volume(volume)?.min(1.),
            repeat_mode: RepeatMode::parse(&mode),
            shuffle: seed.is_some(),
        };
        let mut queue = Self {
            resume_next,
            db,
            index: current_position.unwrap_or(len),
            len,
            seed,
            history,
            dirty: true,
            saved_history: history,
        };
        // Revalidar o arquivo só para sucessoras. A atual temporariamente
        // desconectada conserva posição e vínculo para a próxima abertura.
        if same.is_none() {
            while queue.index < len {
                match queue.candidate() {
                    Ok(_) => break,
                    Err(SpotibeeError::NotFound(_) | SpotibeeError::Io(_)) => queue.index += 1,
                    Err(e) => return Err(e),
                }
            }
        }
        let index = queue.index;
        Ok(Some((
            queue,
            PlaybackState {
                current_position: (index < len).then_some(index),
                ..state
            },
        )))
    }
}
