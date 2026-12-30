mod advance;
mod session;

use super::{PlaybackQueue, next_index};
use crate::db::{Database, library_repo};
use crate::{Occurrence, RepeatMode, Result, SpotibeeError};
use rusqlite::{OptionalExtension, params};

/// Uma conexão privada do leitor conserva a sequência sem manter uma
/// transação de leitura aberta no catálogo durante a reprodução.
pub(crate) struct ActiveQueue {
    db: Database,
    pub index: usize,
    pub resume_next: bool,
    len: usize,
    dirty: bool,
    saved_history: i64,
    pub(super) seed: Option<i64>,
    pub(super) history: i64,
}

impl ActiveQueue {
    #[cfg(test)]
    pub fn prepare(db: Database, query: Option<&str>, index: usize, expected: i64) -> Result<Self> {
        Self::capture(db, &crate::Collection::Tracks, query, index, expected)
    }

    pub fn capture(
        db: Database,
        source: &crate::Collection,
        query: Option<&str>,
        index: usize,
        expected: i64,
    ) -> Result<Self> {
        Self::capture_selection(db, source, query, index, expected, None)
    }

    pub fn capture_selection(
        db: Database,
        source: &crate::Collection,
        query: Option<&str>,
        index: usize,
        expected: i64,
        selection: Option<&crate::Selection>,
    ) -> Result<Self> {
        Self::initialize(&db)?;
        let conn = db.conn();
        let len = if let Some(query) = query {
            let tx = conn.unchecked_transaction()?;
            let n = crate::service::batch::capture(&tx, source, query, selection)?;
            tx.commit()?;
            n
        } else {
            conn.execute(
                "INSERT INTO active(position,track_id) VALUES(0,?1)",
                [expected],
            )?
        };
        let current = Self {
            resume_next: false,
            db,
            index,
            len,
            dirty: true,
            saved_history: 0,
            seed: None,
            history: 0,
        };
        if index >= len || current.track_id()? != expected {
            return Err(SpotibeeError::Queue(
                "A coleção mudou. Selecione a faixa novamente.".into(),
            ));
        }
        Ok(current)
    }

    fn initialize(db: &Database) -> Result<()> {
        let conn = db.conn();
        conn.execute_batch(
            "PRAGMA temp_store=FILE;
            CREATE TEMP TABLE active (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                position INTEGER UNIQUE NOT NULL,
                manual INTEGER NOT NULL DEFAULT 0, track_id INTEGER NOT NULL, source_id INTEGER,
                original INTEGER
            );
            CREATE TEMP TABLE trail(seq INTEGER PRIMARY KEY, occurrence INTEGER NOT NULL);",
        )?;
        Self::register_shuffle(conn)
    }

    fn register_shuffle(conn: &rusqlite::Connection) -> Result<()> {
        use rusqlite::functions::FunctionFlags;
        // Mistura SplitMix64 determinística por ocorrência. O SQLite ordena em disco.
        conn.create_scalar_function(
            "shuffle_key",
            2,
            FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_UTF8,
            |ctx| {
                let mut n = (ctx.get::<i64>(0)? as u64).wrapping_add(ctx.get::<i64>(1)? as u64);
                n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
                Ok((n ^ (n >> 31)) as i64)
            },
        )?;
        Ok(())
    }

    fn permute(conn: &rusqlite::Connection, start: usize, seed: Option<i64>) -> Result<()> {
        // Só as posições do contexto são permutadas. Inserções conservam seus lugares.
        conn.execute(
            "UPDATE active SET original=coalesce(original,position),position=-position-1
            WHERE position>=?1 AND manual=0",
            [start],
        )?;
        conn.execute("WITH slots AS MATERIALIZED (
            SELECT -position-1 AS pos,row_number() OVER(ORDER BY position DESC) AS n FROM active WHERE position<0),
            items AS MATERIALIZED (SELECT id,row_number() OVER(ORDER BY
                CASE WHEN ?1 IS NULL THEN original ELSE shuffle_key(id,?1) END,id) AS n
                FROM active WHERE position<0)
            UPDATE active SET position=slots.pos FROM items JOIN slots USING(n) WHERE active.id=items.id",[seed])?;
        Ok(())
    }

    pub fn shuffle(&mut self, seed: Option<i64>) -> Result<PlaybackQueue> {
        if self.seed.is_some() != seed.is_some() {
            let tx = self.db.conn().unchecked_transaction()?;
            if seed.is_some() {
                tx.execute(
                    "UPDATE active SET original=coalesce(original,position) WHERE manual=0",
                    [],
                )?;
            }
            Self::permute(&tx, self.index + 1, seed)?;
            tx.commit()?;
            self.dirty = true;
            self.seed = seed;
        }
        self.current()
    }

    /// Registro único pelo leitor do desktop, serializado com salvamento e navegação.
    pub fn record_start(&mut self, start: crate::PlaybackStart) -> Result<()> {
        let id = start
            .occurrence
            .ok_or_else(|| SpotibeeError::Queue("início sem ocorrência".into()))?;
        if start.index != self.index || self.current()?.active_id != Some(id) {
            return Err(SpotibeeError::Queue("início fora do cursor".into()));
        }
        let track = self.track_id()?;
        self.played(id)?;
        library_repo::increment_play_count(self.db.conn(), track)
    }

    /// Histórico de navegação independe do número de repetições.
    pub fn played(&mut self, id: i64) -> Result<()> {
        let tx = self.db.conn().unchecked_transaction()?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM trail WHERE seq=?1 AND occurrence=?2)",
            params![self.history, id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(());
        }
        tx.execute("DELETE FROM trail WHERE seq>?1", [self.history])?;
        tx.execute("INSERT INTO trail(occurrence) VALUES(?1)", [id])?;
        let cursor = tx.last_insert_rowid();
        tx.commit()?;
        self.saved_history = self.saved_history.min(self.history);
        self.history = cursor;
        Ok(())
    }

    pub(crate) fn gain(&self, id: i64, mode: crate::GainMode) -> crate::GainChoice {
        crate::service::gain::lookup(self.db.conn(), id, mode)
    }

    fn track_id(&self) -> Result<i64> {
        Ok(self.db.conn().query_row(
            "SELECT track_id FROM active WHERE position=?1",
            [self.index],
            |row| row.get(0),
        )?)
    }

    pub fn page(&self, offset: usize) -> Result<Vec<Occurrence>> {
        let mut stmt=self.db.conn().prepare_cached(
            "SELECT q.track_id, coalesce(t.path,''), coalesce(t.title,'Indisponível'), ar.name, al.title,
                    t.track_number,coalesce(t.disc_number,1),t.year,coalesce(t.duration_ms,0),
                    coalesce(t.codec,''),coalesce(t.is_missing,1),q.id,q.position,q.manual
             FROM active q LEFT JOIN tracks t ON t.id=q.track_id
             LEFT JOIN artists ar ON ar.id=t.primary_artist_id
             LEFT JOIN albums al ON al.id=t.album_id
             WHERE q.position>=?1 ORDER BY q.position LIMIT ?2")?;
        let rows = stmt.query_map(params![offset, 128], |r| {
            Ok(Occurrence {
                manual: r.get::<_, i64>(13)? != 0,
                id: r.get(11)?,
                position: r.get(12)?,
                track: library_repo::map_track_summary(r)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn current(&self) -> Result<PlaybackQueue> {
        if self.index >= self.len {
            return Ok(PlaybackQueue {
                len: self.len,
                shuffled: self.seed.is_some(),
                ..Default::default()
            });
        }
        let id = self.track_id()?;
        let track = library_repo::get_track_summary(self.db.conn(), id)?
            .filter(|t| !t.is_missing)
            .ok_or_else(|| SpotibeeError::NotFound(format!("faixa {id} indisponível")))?;
        self.snapshot(track)
    }

    fn snapshot(&self, track: crate::TrackSummary) -> Result<PlaybackQueue> {
        let mut queue = PlaybackQueue::single(track, self.index, self.len);
        queue.shuffled = self.seed.is_some();
        queue.cycle_seed = self.seed;
        (queue.occurrence_id, queue.active_id) = self.db.conn().query_row(
            "SELECT source_id,id FROM active WHERE position=?1",
            [self.index],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(queue)
    }

    pub fn candidate(&self) -> Result<PlaybackQueue> {
        let item = self.current()?;
        if let Some(track) = item.current() {
            match std::fs::metadata(&track.path) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let conn = self.db.conn();
                    let root:String=conn.query_row("SELECT r.path FROM library_roots r JOIN tracks t ON t.root_id=r.id WHERE t.id=?1",[track.id],|r|r.get(0))?;
                    if let Err(err) = std::fs::read_dir(&root) {
                        return Err(SpotibeeError::Offline(format!("{root} ({err})")));
                    }
                    // Confirma no diretório pai e protege caminhos alterados por outro scan.
                    if let Some(parent) = track.path.parent()
                        && std::fs::read_dir(parent).is_ok()
                        && std::fs::symlink_metadata(&track.path)
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                        && track.path.try_exists().is_ok_and(|exists| !exists)
                    {
                        conn.execute("UPDATE tracks SET is_missing=1 WHERE id=?1 AND path=?2 AND is_missing=0",params![track.id,track.path.to_string_lossy()])?;
                    }
                    return Err(SpotibeeError::NotFound(format!(
                        "arquivo ausente {}",
                        track.path.display()
                    )));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(item)
    }

    pub fn move_item(&mut self, id: i64, anchor: i64, after: bool) -> Result<PlaybackQueue> {
        let tx = self.db.conn_mut().transaction()?;
        let position = |key: i64| {
            tx.query_row("SELECT position FROM active WHERE id=?1", [key], |r| {
                r.get::<_, usize>(0)
            })
        };
        let from = position(id)?;
        let target = position(anchor)?;
        let current = tx.query_row(
            "SELECT id FROM active WHERE position=?1",
            [self.index],
            |r| r.get::<_, i64>(0),
        )?;
        if id != anchor {
            let to = target + usize::from(after) - usize::from(from < target);
            tx.execute(
                "UPDATE active SET position=-position-1 WHERE position BETWEEN ?1 AND ?2",
                params![from.min(to), from.max(to)],
            )?;
            tx.execute("UPDATE active SET position=CASE WHEN id=?1 THEN ?2 ELSE -position-1+?3 END WHERE position<0",
                params![id,to,if from<to {-1} else {1}])?;
        }
        if self.seed.is_none() {
            tx.execute(
                "UPDATE active SET original=NULL WHERE original IS NOT NULL",
                [],
            )?;
        }
        let index = position(current)?;
        tx.commit()?;
        self.dirty = true;
        self.index = index;
        self.current()
    }

    pub fn remove(&mut self, id: i64) -> Result<(PlaybackQueue, bool)> {
        let tx = self.db.conn_mut().transaction()?;
        let position: usize = tx.query_row(
            "DELETE FROM active WHERE id=?1 RETURNING position",
            [id],
            |r| r.get(0),
        )?;
        tx.execute(
            "UPDATE active SET position=-position WHERE position>?1",
            [position],
        )?;
        tx.execute(
            "UPDATE active SET position=-position-1 WHERE position<0",
            [],
        )?;
        tx.commit()?;
        self.dirty = true;
        self.len -= 1;
        let removed = position == self.index;
        if self.len == 0 {
            return Ok((PlaybackQueue::default(), true));
        }
        if position < self.index || self.index == self.len {
            self.index -= 1;
        }
        let next = self
            .page(self.index)?
            .into_iter()
            .next()
            .ok_or_else(|| SpotibeeError::Queue("posição removida".into()))?;
        Ok((self.snapshot(next.track)?, removed))
    }

    pub fn insert_collection(
        &mut self,
        source: &crate::Collection,
        filter: &str,
        selection: Option<&crate::Selection>,
        next: bool,
    ) -> Result<PlaybackQueue> {
        let position = self.insertion_position(next)?;
        let tx = self.db.conn_mut().transaction()?;
        // Reserva a faixa de posições positivas para a projeção ordenada.
        tx.execute("UPDATE active SET position=-position-1", [])?;
        let n = crate::service::batch::capture(&tx, source, filter, selection)?;
        if n == 0 {
            return Err(SpotibeeError::Queue("Coleção vazia".into()));
        }
        tx.execute(
            "UPDATE active SET position=-position-?1-1,manual=?2 WHERE position>=0",
            params![self.len, if next { 1 } else { 2 }],
        )?;
        tx.execute(
            "UPDATE active SET position=CASE
            WHEN -position-1>=?1 THEN -position-1-?1+?2
            WHEN -position-1>=?2 THEN -position-1+?3
            ELSE -position-1 END",
            params![self.len, position, n],
        )?;
        if next {
            tx.execute("DELETE FROM trail WHERE seq>?1", [self.history])?;
        }
        tx.commit()?;
        self.dirty = true;
        self.len += n;
        self.current()
    }

    pub(crate) fn edit_at<T>(
        &mut self,
        anchor: Option<(usize, i64)>,
        apply: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let Some((index, id)) = anchor else {
            return apply(self);
        };
        if !self.db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM active WHERE position=?1 AND id=?2)",
            params![index, id],
            |r| r.get::<_, bool>(0),
        )? {
            return Err(SpotibeeError::Queue("reserva de fila vencida".into()));
        }
        let current = self.index;
        self.index = index;
        let result = apply(self);
        self.index = current;
        result
    }

    fn insertion_position(&self, next: bool) -> Result<usize> {
        if !next {
            return Ok(self.len);
        }
        Ok(self.db.conn().query_row(
            "SELECT coalesce(min(position),?2) FROM active WHERE position>?1 AND manual!=1",
            params![self.index, self.len],
            |r| r.get(0),
        )?)
    }

    pub fn insert(&mut self, id: i64, next: bool) -> Result<PlaybackQueue> {
        let position = self.insertion_position(next)?;
        let tx = self.db.conn_mut().transaction()?;
        // Desloca em duas etapas para respeitar UNIQUE inclusive nas posições adjacentes.
        tx.execute(
            "UPDATE active SET position=-position-1 WHERE position>=?1",
            [position],
        )?;
        tx.execute("UPDATE active SET position=-position WHERE position<0", [])?;
        let inserted = tx.execute(
            "INSERT INTO active(track_id,position,manual)
            SELECT id,?2,?3 FROM tracks WHERE id=?1",
            params![id, position, if next { 1 } else { 2 }],
        )?;
        if inserted != 1 {
            return Err(SpotibeeError::NotFound(format!("faixa {id}")));
        }
        if next {
            tx.execute("DELETE FROM trail WHERE seq>?1", [self.history])?;
        }
        tx.commit()?;
        self.dirty = true;
        self.len += 1;
        self.current()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    fn catalog(count: usize) -> Database {
        let db = Database::open_in_memory().unwrap();
        let conn = db.conn();
        conn.execute(
            "INSERT INTO library_roots(id,path,added_at) VALUES(1,'/music',1)",
            [],
        )
        .unwrap();
        conn.execute("WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<?1)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            SELECT i,1,printf('%d.wav',i),1,1,'x',1,printf('Pista %06d',i),1000,'wav',1,1 FROM seq",[count]).unwrap();
        db
    }

    fn reopen(q: ActiveQueue) -> (ActiveQueue, crate::PlaybackState) {
        q.db.conn()
            .execute_batch("DROP TABLE active; DROP TABLE trail")
            .unwrap();
        ActiveQueue::restore(q.db).unwrap().unwrap()
    }

    #[test]
    fn exclusao_na_fila_ativa_recupera_fifo_e_preserva_historico() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("som.wav");
        std::fs::write(&path, []).unwrap();
        let db = catalog(5);
        db.conn()
            .execute(
                "UPDATE tracks SET path=?1 WHERE id=4",
                [path.to_string_lossy()],
            )
            .unwrap();
        let mut q = ActiveQueue::prepare(db, Some(""), 0, 1).unwrap();
        q.played(1).unwrap();
        q.next(RepeatMode::Off, true).unwrap();
        q.played(2).unwrap();
        q.insert(5, true).unwrap();
        q.insert(4, true).unwrap();
        q.insert(4, true).unwrap();
        q.shuffle(Some(7)).unwrap();
        let state = crate::PlaybackState {
            seek_ms: 135000,
            volume: 0.3,
            repeat_mode: RepeatMode::All,
            ..Default::default()
        };
        q.save(&state, Some(2)).unwrap();
        q.db.conn()
            .execute_batch(
                "DELETE FROM tracks WHERE id IN (2,3); UPDATE tracks SET is_missing=1 WHERE id=5",
            )
            .unwrap();
        assert!(q.current().is_err());
        let (mut q, restored) = reopen(q);
        assert_eq!(restored.seek_ms, 0);
        assert_eq!(restored.volume, state.volume);
        assert_eq!(restored.repeat_mode, RepeatMode::All);
        assert_eq!(q.seed, Some(7));
        assert_eq!(q.track_id().unwrap(), 4);
        assert_eq!(q.page(q.index).unwrap()[1].track.id, 4);
        let current = q.current().unwrap().active_id;
        q.save(&restored, current).unwrap();
        let (mut q, saved) = reopen(q);
        assert_eq!(restored, saved);
        q.previous().unwrap();
        assert_eq!(q.track_id().unwrap(), 1);
    }

    #[test]
    fn excluir_ultima_nao_reinicia_ciclo_nem_descarta_anteriores() {
        for size in [1, 3] {
            let mut q =
                ActiveQueue::prepare(catalog(size), Some(""), size - 1, size as i64).unwrap();
            let state = crate::PlaybackState {
                repeat_mode: RepeatMode::All,
                seek_ms: 333,
                ..Default::default()
            };
            q.save(&state, Some(size as i64)).unwrap();
            q.db.conn()
                .execute("DELETE FROM tracks WHERE id=?1", [size])
                .unwrap();
            let (mut q, state) = reopen(q);
            assert_eq!(state.current_position, None);
            assert_eq!(state.seek_ms, 0);
            assert!(!q.next(RepeatMode::All, false).unwrap());
            q.save(&state, None).unwrap();
            let (q, state) = reopen(q);
            assert_eq!(state.current_position, None);
            assert_eq!(q.page(0).unwrap().len(), size - 1);
            assert!(q.current().unwrap().current().is_none());
        }
    }

    #[test]
    fn lote_entre_paginas_na_fila_preserva_ordem_e_atual() {
        let mut selected = crate::Selection::new(400, 254..258);
        selected.toggle(255);
        selected.toggle(2);
        let db = catalog(400);
        crate::service::batch::freeze(
            db.conn(),
            &crate::Batch {
                source: crate::Collection::Tracks,
                query: String::new(),
                selection: selected.clone(),
            },
            crate::service::batch::revision(db.conn()).unwrap(),
        )
        .unwrap();
        let mut q = ActiveQueue::prepare(db, Some(""), 0, 1).unwrap();
        q.insert_collection(&crate::Collection::Tracks, "", Some(&selected), true)
            .unwrap();
        assert_eq!(
            q.page(0)
                .unwrap()
                .iter()
                .take(6)
                .map(|r| r.track.id)
                .collect::<Vec<_>>(),
            [1, 3, 255, 257, 258, 2]
        );
    }

    #[test]
    fn cem_mil_ocorrencias_mantem_ordem_apos_renomear_e_remover() {
        let db = catalog(100_000);
        let start = std::time::Instant::now();
        let mut q = ActiveQueue::prepare(db, Some(""), 127, 128).unwrap();
        let prepared = start.elapsed();
        let page = q.page(99_872).unwrap();
        let bytes: i64 =
            q.db.conn()
                .query_row("PRAGMA temp.page_count", [], |r| r.get(0))
                .unwrap();
        let size: i64 =
            q.db.conn()
                .query_row("PRAGMA temp.page_size", [], |r| r.get(0))
                .unwrap();
        eprintln!(
            "preparo {prepared:?}, com página {:?}, {} bytes temporários",
            start.elapsed(),
            bytes * size
        );
        assert_eq!(page.len(), 128);
        assert_eq!(page[127].track.id, 100_000);
        let conn = q.db.conn();
        conn.execute(
            "UPDATE tracks SET path='novo.wav',title='A' WHERE id=129",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM tracks WHERE id=130", []).unwrap();
        assert!(q.next(RepeatMode::Off, true).unwrap());
        assert_eq!(
            q.current().unwrap().current().unwrap().path.to_str(),
            Some("novo.wav")
        );
        let page = q.page(128).unwrap();
        assert_eq!(page[0].track.id, 129);
        assert!(page[1].track.is_missing);
        assert_eq!(page[2].track.id, 131);
        assert!(q.page(100_000).unwrap().is_empty());
    }

    #[test]
    fn insercoes_fifo_nao_repetem_no_proximo_ciclo() {
        let mut q = ActiveQueue::prepare(catalog(3), Some(""), 1, 2).unwrap();
        let ids = |q: &ActiveQueue| {
            q.page(0)
                .unwrap()
                .iter()
                .map(|item| item.track.id)
                .collect::<Vec<_>>()
        };
        q.insert(3, true).unwrap();
        q.insert(1, true).unwrap();
        q.insert(2, false).unwrap();
        assert!(q.insert(999, true).is_err());
        assert_eq!(q.index, 1);
        assert_eq!(ids(&q), [1, 2, 3, 1, 3, 2]);
        assert_ne!(q.page(0).unwrap()[2].id, q.page(0).unwrap()[4].id);
        for id in [3, 1, 3, 2, 1] {
            assert!(q.next(RepeatMode::All, false).unwrap());
            assert_eq!(q.track_id().unwrap(), id);
        }
        assert_eq!(ids(&q), [1, 2, 3]);
    }

    #[test]
    fn remove_apenas_ocorrencia_e_reposiciona_cursor() {
        let mut q = ActiveQueue::prepare(catalog(3), Some(""), 1, 2).unwrap();
        q.insert(2, true).unwrap();
        let items = q.page(0).unwrap();
        assert!(!q.remove(items[0].id).unwrap().1);
        assert_eq!(q.index, 0);
        assert!(q.remove(items[1].id).unwrap().1);
        assert_eq!(q.page(0).unwrap()[0].id, items[2].id);
        assert!(q.remove(items[1].id).is_err());
        q.remove(items[2].id).unwrap();
        assert_eq!(q.remove(items[3].id).unwrap().0.len(), 0);
    }

    #[test]
    fn raiz_offline_nao_marca_ausencia() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("root");
        let db = catalog(2);
        let conn = db.conn();
        conn.execute("UPDATE library_roots SET path=?1", [root.to_string_lossy()])
            .unwrap();
        conn.execute(
            "UPDATE tracks SET path=?1 WHERE id=1",
            [root.join("x.wav").to_string_lossy()],
        )
        .unwrap();
        let q = ActiveQueue::prepare(db, Some(""), 0, 1).unwrap();
        assert!(q.candidate().is_err());
        assert!(!q.page(0).unwrap()[0].track.is_missing);
        std::fs::create_dir(root).unwrap();
        assert!(q.candidate().is_err());
        assert!(q.page(0).unwrap()[0].track.is_missing);
    }

    #[test]
    fn pasta_entra_em_bloco_e_preserva_o_contexto() {
        let mut q = ActiveQueue::prepare(catalog(4), Some(""), 1, 2).unwrap();
        q.db.conn()
            .execute("UPDATE tracks SET path='/m/'||path", [])
            .unwrap();
        q.insert_collection(
            &crate::Collection::Folder(1, "/m/".into(), true),
            "",
            None,
            true,
        )
        .unwrap();
        assert_eq!(
            q.page(0)
                .unwrap()
                .iter()
                .map(|item| item.track.id)
                .collect::<Vec<_>>(),
            [1, 2, 1, 2, 3, 4, 3, 4]
        );
    }

    #[test]
    fn sessao_desktop_atomica_e_isolada_da_cli() {
        use crate::PlaybackState;
        let size = if cfg!(debug_assertions) {
            2000
        } else {
            100_000
        };
        let mut db = catalog(size);
        crate::db::queue_repo::save_session(db.conn_mut(), &[4, 2], &PlaybackState::default())
            .unwrap();
        let mut q = ActiveQueue::prepare(db, Some(""), 0, 1).unwrap();
        q.played(1).unwrap();
        let start = std::time::Instant::now();
        q.shuffle(Some(90)).unwrap();
        let shuffled = start.elapsed();
        q.next(RepeatMode::All, true).unwrap();
        let id = q.current().unwrap().active_id.unwrap();
        q.played(id).unwrap();
        let state = PlaybackState {
            current_position: Some(1),
            seek_ms: 4312,
            volume: 0.25,
            repeat_mode: RepeatMode::All,
            shuffle: true,
        };
        q.save(&state, Some(id)).unwrap();
        let saved = start.elapsed();
        let original = q.page(0).unwrap();
        q.insert(2, true).unwrap();
        assert!(
            q.save(
                &PlaybackState {
                    volume: 2.,
                    ..state
                },
                Some(id)
            )
            .is_err()
        );
        let db = q.db;
        db.conn()
            .execute_batch("DROP TABLE active; DROP TABLE trail")
            .unwrap();
        let restore = std::time::Instant::now();
        let (mut restored, saved_state) = ActiveQueue::restore(db).unwrap().unwrap();
        eprintln!(
            "{size} shuffle {shuffled:?}, gravação {:?}, restauração {:?}",
            saved - shuffled,
            restore.elapsed()
        );
        assert_eq!(saved_state, state);
        assert_eq!(restored.page(0).unwrap(), original);
        restored.previous().unwrap();
        assert_eq!(restored.track_id().unwrap(), 1);
        let cli = crate::db::queue_repo::load_queue(restored.db.conn()).unwrap();
        assert_eq!(
            cli.iter().map(|item| item.track.id).collect::<Vec<_>>(),
            [4, 2]
        );
    }

    #[test]
    fn seis_modos_preservam_historico_prioridade_e_fronteira() {
        for seed in [None, Some(7)] {
            for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
                let mut q = ActiveQueue::prepare(catalog(6), Some(""), 0, 1).unwrap();
                q.shuffle(seed).unwrap();
                q.played(1).unwrap();
                q.insert(4, true).unwrap();
                q.insert(5, true).unwrap();
                q.insert(6, false).unwrap();
                if mode == RepeatMode::One {
                    assert!(q.next(mode, false).unwrap());
                    assert_eq!(q.index, 0);
                }
                assert!(q.next(mode, true).unwrap());
                assert_eq!(q.track_id().unwrap(), 4);
                let id = q.current().unwrap().active_id.unwrap();
                q.played(id).unwrap();
                q.previous().unwrap();
                assert_eq!(q.track_id().unwrap(), 1);
                assert!(q.next(mode, true).unwrap());
                assert_eq!(q.current().unwrap().active_id, Some(id));
                let mut ids = vec![1, id];
                for _ in 0..7 {
                    assert!(q.next(mode, true).unwrap());
                    let current = q.current().unwrap().active_id.unwrap();
                    ids.push(current);
                    q.played(current).unwrap();
                }
                ids.sort_unstable();
                assert_eq!(ids, (1..=9).collect::<Vec<_>>());
                let last = q.track_id().unwrap();
                assert_eq!(q.next(mode, true).unwrap(), mode == RepeatMode::All);
                if mode == RepeatMode::All {
                    assert_eq!(q.len, 6);
                    assert_ne!(last, q.track_id().unwrap());
                    q.played(q.current().unwrap().active_id.unwrap()).unwrap();
                    q.previous().unwrap();
                    assert!(q.history < 9);
                }
            }
        }
    }

    #[test]
    fn anterior_segue_o_que_tocou_apesar_do_arraste() {
        let mut q = ActiveQueue::prepare(catalog(5), Some(""), 1, 2).unwrap();
        q.played(2).unwrap();
        q.next(RepeatMode::Off, true).unwrap();
        q.played(3).unwrap();
        q.move_item(2, 5, true).unwrap();
        q.previous().unwrap();
        assert_eq!(q.track_id().unwrap(), 2);
        assert!(q.next(RepeatMode::Off, true).unwrap());
        assert_eq!(q.track_id().unwrap(), 3);
    }

    #[test]
    fn embaralha_so_pendentes_com_semente_e_restaura_sem_duplicar() {
        let make = || ActiveQueue::prepare(catalog(20), Some(""), 2, 3).unwrap();
        let mut queue = make();
        queue.played(3).unwrap();
        queue.played(3).unwrap();
        assert_eq!(queue.history, 1);
        queue.insert(4, true).unwrap();
        queue.insert(4, false).unwrap();
        let original = queue.page(0).unwrap();
        queue.shuffle(Some(12)).unwrap();
        let shuffled = queue.page(0).unwrap();
        assert_eq!(original[..4], shuffled[..4]);
        assert_eq!(original.last(), shuffled.last());
        assert_ne!(original, shuffled);
        let mut other = make();
        other.insert(4, true).unwrap();
        other.insert(4, false).unwrap();
        other.shuffle(Some(12)).unwrap();
        assert_eq!(other.page(0).unwrap(), shuffled);
        queue.shuffle(None).unwrap();
        assert_eq!(original, queue.page(0).unwrap());
        assert!(
            ActiveQueue::prepare(catalog(1), Some(""), 0, 1)
                .unwrap()
                .shuffle(Some(9))
                .is_ok()
        );
    }

    #[test]
    fn fila_move_atual_e_vizinhos_sem_editar_a_origem() {
        use crate::Collection;
        let db = catalog(4);
        let id = library_repo::create_playlist(db.conn(), "Origem", None).unwrap();
        for track in [1, 2, 2, 3, 4] {
            library_repo::append_checked(db.conn(), id, track, true).unwrap();
        }
        let original = library_repo::occurrences(db.conn(), id, 10, 0).unwrap();
        let mut q = ActiveQueue::capture(db, &Collection::Playlist(id), Some(""), 2, 2).unwrap();
        let items = q.page(0).unwrap();
        let current = items[2].id;
        q.move_item(items[4].id, items[0].id, false).unwrap();
        assert_eq!(q.index, 3);
        q.move_item(current, items[3].id, true).unwrap();
        assert_eq!(q.index, 4);
        assert!(q.move_item(current, 999, false).is_err());
        assert_eq!(q.page(0).unwrap()[4].id, current);
        assert_eq!(q.current().unwrap().occurrence_id, Some(original[2].id));
        assert_eq!(
            library_repo::occurrences(q.db.conn(), id, 10, 0).unwrap(),
            original
        );
    }

    #[test]
    fn ordenacao_preserva_a_identidade_da_segunda_duplicata_na_fila() {
        use crate::{Collection, SortKey, TrackOrder, db::browse};
        let db = catalog(3);
        let conn = db.conn();
        let id = library_repo::create_playlist(conn, "Teste", None).unwrap();
        for track in [1, 3, 2, 3] {
            library_repo::append_checked(conn, id, track, true).unwrap();
        }
        let list = Collection::Playlist(id);
        let source = list.ordered(Some(TrackOrder {
            key: SortKey::Title,
            descending: true,
        }));
        let (_, custom) = browse::page(conn, &list, "", 4, 0).unwrap();
        let queue = ActiveQueue::capture(db, &source, Some(""), 1, 3).unwrap();
        assert_eq!(
            queue.current().unwrap().occurrence_id,
            custom[3].occurrence_id
        );
        assert_eq!(
            queue
                .page(0)
                .unwrap()
                .iter()
                .map(|row| row.track.id)
                .collect::<Vec<_>>(),
            [3, 3, 2, 1]
        );
    }

    #[test]
    fn fila_congela_busca_ordenada_antes_da_paginacao() {
        use crate::{Collection, SortKey, TrackOrder, db::browse};
        let db = catalog(600);
        db.conn()
            .execute_batch(
                "UPDATE tracks SET rating=CASE WHEN id=258 THEN 100 ELSE 0 END;
            INSERT INTO tracks_fts(rowid,title) SELECT id,title FROM tracks WHERE id<=520;",
            )
            .unwrap();
        let sorted = |key| {
            Collection::Tracks.ordered(Some(TrackOrder {
                key,
                descending: true,
            }))
        };
        let (count, rows) =
            browse::page(db.conn(), &sorted(SortKey::Rating), "pista", 2, 0).unwrap();
        assert_eq!(count, 520);
        assert_eq!(rows[0].track.id, 258);
        let source = sorted(SortKey::Title);
        let (_, rows) = browse::page(db.conn(), &source, "pista", 2, 256).unwrap();
        assert_eq!(rows[0].track.id, 264);
        let queue = ActiveQueue::capture(db, &source, Some("pista"), 256, 264).unwrap();
        let conn = queue.db.conn();
        assert_eq!(
            browse::page(conn, &sorted(SortKey::Relevance), "pista", 1, 0)
                .unwrap()
                .0,
            520
        );
        assert_eq!(browse::page(conn, &source, ".", 1, 0).unwrap().0, 600);
        assert_eq!(queue.page(256).unwrap()[1].track.id, 263);
        assert_eq!(queue.page(519).unwrap().len(), 1);
    }

    #[test]
    fn busca_captura_ordem_exibida_e_recusa_ancora_obsoleta() {
        assert!(ActiveQueue::prepare(catalog(5), Some(""), 1, 4).is_err());
        let db = catalog(5);
        db.conn()
            .execute(
                "INSERT INTO tracks_fts(rowid,title) SELECT id,title FROM tracks",
                [],
            )
            .unwrap();
        let q = ActiveQueue::prepare(db, Some("pista"), 2, 3).unwrap();
        assert_eq!(q.page(0).unwrap()[4].track.id, 5);
    }

    #[test]
    fn cursor_vencido_nao_confirma_gravacao() {
        let mut q = ActiveQueue::prepare(catalog(3), Some(""), 0, 1).unwrap();
        let state = crate::PlaybackState {
            seek_ms: 3000,
            ..Default::default()
        };
        q.save(&state, Some(1)).unwrap();
        assert!(q.next(RepeatMode::Off, true).unwrap());
        assert!(q.save(&state, Some(1)).is_err());
        let id = q.current().unwrap().active_id;
        assert!(
            q.save_before(&state, id, Some(std::time::Instant::now()))
                .is_err()
        );
        assert_eq!(reopen(q).1.seek_ms, 3000);
    }

    #[test]
    fn previsao_nao_consume_historico_prioridade_ou_ciclo() {
        for seed in [None, Some(13)] {
            for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
                let make = || {
                    let mut q = ActiveQueue::prepare(catalog(5), Some(""), 0, 1).unwrap();
                    q.shuffle(seed).unwrap();
                    q.played(1).unwrap();
                    q.insert(1, true).unwrap();
                    q.insert(2, true).unwrap();
                    q.insert(4, false).unwrap();
                    q.next(RepeatMode::Off, true).unwrap();
                    q.played(q.current().unwrap().active_id.unwrap()).unwrap();
                    q.previous().unwrap();
                    q.save(&crate::PlaybackState::default(), Some(1)).unwrap();
                    q
                };
                let mut q = make();
                let mut reference = make();
                for _ in 0..9 {
                    let before = q.db.conn().total_changes();
                    let state = (q.index, q.seed, q.history, q.dirty);
                    let sequence = q.page(0).unwrap();
                    let predicted = q.preview(mode).unwrap();
                    for _ in 0..10 {
                        let target = q.preview(mode).unwrap();
                        assert_eq!(
                            target.as_ref().and_then(|p| p.active_id),
                            predicted.as_ref().and_then(|p| p.active_id)
                        );
                    }
                    assert_eq!(q.db.conn().total_changes(), before);
                    assert_eq!(state, (q.index, q.seed, q.history, q.dirty));
                    assert_eq!(sequence, q.page(0).unwrap());
                    let found = reference.next(mode, false).unwrap();
                    assert_eq!(found, predicted.is_some());
                    if let Some(predicted) = predicted {
                        assert_eq!(predicted.active_id, reference.current().unwrap().active_id);
                        assert_eq!(predicted.current_index(), Some(reference.index));
                        assert_eq!(predicted.cycle_seed, reference.seed);
                        assert_eq!(predicted.len(), reference.len);
                    }
                    if mode == RepeatMode::One {
                        reference.next(mode, true).unwrap();
                    }
                    q.next(mode, mode == RepeatMode::One).unwrap();
                    assert_eq!(q.page(0).unwrap(), reference.page(0).unwrap());
                    if !found {
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn previsao_cem_mil_fora_da_pagina_e_fim_do_ciclo() {
        let mut q = ActiveQueue::prepare(catalog(100000), Some(""), 127, 128).unwrap();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            let next = q.preview(RepeatMode::Off).unwrap().unwrap();
            assert_eq!(next.active_id, Some(129));
        }
        eprintln!("elapsed 10 previsões em 100 mil {:?}", start.elapsed());
        assert_eq!(q.index, 127);
        q.index = 99999;
        q.seed = Some(19);
        let next = q.preview(RepeatMode::All).unwrap().unwrap();
        assert_eq!(q.seed, Some(19));
        assert_eq!(q.index, 99999);
        assert!(q.next(RepeatMode::All, false).unwrap());
        assert_eq!(q.current().unwrap().active_id, next.active_id);
        assert_eq!(q.seed, next.cycle_seed);
    }

    #[test]
    fn previsao_unitaria_e_sem_origem() {
        let mut q = ActiveQueue::prepare(catalog(1), None, 0, 1).unwrap();
        assert!(q.preview(RepeatMode::Off).unwrap().is_none());
        for mode in [RepeatMode::One, RepeatMode::All] {
            assert_eq!(q.preview(mode).unwrap().unwrap().active_id, Some(1));
        }
        q.remove(1).unwrap();
        assert!(q.preview(RepeatMode::All).unwrap().is_none());
    }

    #[test]
    fn inicio_unico_por_execucao_e_historico_por_ocorrencia() {
        let mut q = ActiveQueue::prepare(catalog(3), Some(""), 0, 1).unwrap();
        let mut cursor = crate::StartCursor::default();
        for execution in [1, 1, 2, 1, 2] {
            let start = crate::PlaybackStart {
                execution,
                index: 0,
                session: 7,
                occurrence: Some(1),
            };
            if cursor.accept(start) {
                q.record_start(start).unwrap();
            }
        }
        assert_eq!(q.history, 1);
        let (n, has_date): (u32, bool) =
            q.db.conn()
                .query_row(
                    "SELECT play_count,last_played_at IS NOT NULL FROM tracks WHERE id=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
        assert_eq!((n, has_date), (2, true));
        assert!(q.next(RepeatMode::Off, false).unwrap());
        q.record_start(crate::PlaybackStart {
            execution: 3,
            index: 1,
            session: 7,
            occurrence: Some(2),
        })
        .unwrap();
        q.previous().unwrap();
        assert_eq!(q.index, 0);
    }

    #[test]
    fn inicio_pendente_preserva_ordem_reservada_em_pausa_e_reabertura() {
        let mut q = ActiveQueue::prepare(catalog(4), Some(""), 0, 1).unwrap();
        q.played(1).unwrap();
        let id = q
            .preview(RepeatMode::Off)
            .unwrap()
            .unwrap()
            .active_id
            .unwrap();
        q.edit_at(Some((1, id)), |q| q.insert(4, true)).unwrap();
        assert_eq!(q.index, 0);
        q.resume_next = true;
        let state = crate::PlaybackState {
            current_position: Some(0),
            seek_ms: 1000,
            ..Default::default()
        };
        q.save(&state, Some(1)).unwrap();
        let (mut q, saved) = reopen(q);
        assert_eq!(saved, state);
        assert!(q.resume_next);
        assert_eq!(q.history, 1);
        assert!(q.next(RepeatMode::Off, false).unwrap());
        assert_eq!(q.track_id().unwrap(), 2);
        assert_eq!(
            q.preview(RepeatMode::Off)
                .unwrap()
                .unwrap()
                .current()
                .unwrap()
                .id,
            4
        );
        assert!(q.save(&state, Some(id)).is_err());
        q.resume_next = false;
        let state = crate::PlaybackState {
            current_position: Some(1),
            seek_ms: 7,
            ..Default::default()
        };
        q.save(&state, Some(id)).unwrap();
        let (q, saved) = reopen(q);
        assert!(!q.resume_next);
        assert_eq!(saved, state);
    }
}
