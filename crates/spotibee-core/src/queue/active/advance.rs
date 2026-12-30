use super::*;

/// Nenhuma escrita durante a decisão, inclusive no último item do ciclo.
struct Advance {
    index: usize,
    history: Option<i64>,
    cycle: Option<Cycle>,
}

struct Cycle {
    seed: Option<i64>,
    first: i64,
    len: usize,
}

impl ActiveQueue {
    fn history_entry(&self, forward: bool) -> Result<Option<(i64, usize)>> {
        let sql = if forward {
            "SELECT seq,position FROM trail JOIN active ON active.id=occurrence WHERE seq>?1 ORDER BY seq LIMIT 1"
        } else {
            "SELECT seq,position FROM trail JOIN active ON active.id=occurrence WHERE seq<?1 ORDER BY seq DESC LIMIT 1"
        };
        Ok(self
            .db
            .conn()
            .query_row(sql, [self.history], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    fn decision(&self, mode: RepeatMode, manual: bool) -> Result<Option<Advance>> {
        if self.index >= self.len {
            return Ok(None);
        }
        if (manual || mode != RepeatMode::One)
            && let Some((seq, index)) = self.history_entry(true)?
        {
            return Ok(Some(Advance {
                index,
                history: Some(seq),
                cycle: None,
            }));
        }
        let Some(index) = next_index(Some(self.index), self.len, mode, manual) else {
            return Ok(None);
        };
        let mut step = Advance {
            index,
            history: None,
            cycle: None,
        };
        if mode == RepeatMode::All && index == 0 {
            let seed = self.seed.map(|s| s.wrapping_add(0x61c8864680b583eb));
            let previous = self.track_id()?;
            let conn = self.db.conn();
            let first=conn.query_row("SELECT id FROM active WHERE manual=0
                ORDER BY CASE WHEN ?1 IS NOT NULL AND track_id=?2 THEN 1 ELSE 0 END,
                CASE WHEN ?1 IS NULL THEN coalesce(original,position) ELSE shuffle_key(id,?1) END,id LIMIT 1",
                params![seed,previous],|r|r.get(0)).optional()?;
            let Some(first) = first else { return Ok(None) };
            let len = conn.query_row("SELECT count(*) FROM active WHERE manual=0", [], |r| {
                r.get(0)
            })?;
            step.cycle = Some(Cycle { seed, first, len });
        }
        Ok(Some(step))
    }

    pub fn preview(&self, mode: RepeatMode) -> Result<Option<PlaybackQueue>> {
        let Some(step) = self.decision(mode, false)? else {
            return Ok(None);
        };
        let conn = self.db.conn();
        let (id, len, seed) = if let Some(cycle) = step.cycle {
            (cycle.first, cycle.len, cycle.seed)
        } else {
            let id = conn.query_row(
                "SELECT id FROM active WHERE position=?1",
                [step.index],
                |r| r.get(0),
            )?;
            (id, self.len, self.seed)
        };
        let (track, source) = conn.query_row(
            "SELECT track_id,source_id FROM active WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let summary = library_repo::get_track_summary(conn, track)?
            .ok_or_else(|| SpotibeeError::NotFound(format!("faixa {track}")))?;
        let mut target = PlaybackQueue::single(summary, step.index, len);
        target.active_id = Some(id);
        target.occurrence_id = source;
        target.shuffled = seed.is_some();
        target.cycle_seed = seed;
        Ok(Some(target))
    }

    pub fn next(&mut self, mode: RepeatMode, manual: bool) -> Result<bool> {
        let Some(step) = self.decision(mode, manual)? else {
            return Ok(false);
        };
        if let Some(cycle) = step.cycle {
            let tx = self.db.conn_mut().transaction()?;
            tx.execute("DELETE FROM active WHERE manual!=0", [])?;
            tx.execute("UPDATE active SET position=-position-1", [])?;
            tx.execute("WITH ordered AS MATERIALIZED (
                SELECT id,row_number() OVER(ORDER BY CASE WHEN ?1 IS NULL THEN coalesce(original,-position-1)
                  ELSE shuffle_key(id,?1) END,id)-1 AS pos FROM active)
                UPDATE active SET position=ordered.pos FROM ordered WHERE active.id=ordered.id",[cycle.seed])?;
            let other = tx.query_row(
                "SELECT position FROM active WHERE id=?1",
                [cycle.first],
                |r| r.get::<_, usize>(0),
            )?;
            if other != 0 {
                tx.execute("UPDATE active SET position=-1 WHERE position=0", [])?;
                tx.execute("UPDATE active SET position=0 WHERE position=?1", [other])?;
                tx.execute("UPDATE active SET position=?1 WHERE position=-1", [other])?;
            }
            tx.commit()?;
            self.dirty = true;
            self.seed = cycle.seed;
            self.len = cycle.len;
        }
        if let Some(seq) = step.history {
            self.history = seq;
        }
        self.index = step.index;
        Ok(true)
    }

    pub fn previous(&mut self) -> Result<()> {
        if let Some((seq, index)) = self.history_entry(false)? {
            self.history = seq;
            self.index = index;
        }
        Ok(())
    }
}
