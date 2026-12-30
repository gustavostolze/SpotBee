use super::*;
use crate::db::unix_timestamp_secs;
use rusqlite::params;
use std::sync::{Arc, Mutex, MutexGuard};

pub enum QueueSource<'a> {
    Resume,
    Playlist(&'a str),
    Track(i64),
    Search(&'a str),
}

/// Uma captura por conexão. Só o leitor de páginas e a persistência
/// compartilham a conexão, nunca o callback de saída.
#[derive(Clone)]
pub struct SessionQueue {
    db: Arc<Mutex<Database>>,
    pub(crate) start: usize,
    pub(crate) count: usize,
    pub(crate) seek_ms: u64,
    pub(crate) first: TrackSummary,
    state: PlaybackState,
}

impl LibraryService {
    pub fn capture_queue(mut self, source: QueueSource<'_>) -> Result<SessionQueue> {
        let tx = self.db.conn_mut().transaction()?;
        let state = queue_repo::load_playback_state(&tx)?;
        tx.execute_batch(
            "CREATE TEMP TABLE captured(
            position INTEGER PRIMARY KEY,track_id INTEGER NOT NULL,old_position INTEGER);",
        )?;
        let mut start = 0;
        let mut seek_ms = 0;
        let mut smart = false;
        let count = match source {
            QueueSource::Playlist(name) => {
                let id = library_repo::find_playlist_id_by_name(&tx, name)?
                    .ok_or_else(|| SpotibeeError::NotFound(format!("playlist '{name}'")))?;
                if super::smart::dynamic(&tx, id)? {
                    smart = true;
                    super::smart::prepare(&tx, id)?;
                    tx.execute("INSERT INTO captured(position,track_id) SELECT position-1,track_id FROM smart_result",[])?
                } else {
                    tx.execute("INSERT INTO captured(position,track_id)
                    SELECT row_number() OVER(ORDER BY position)-1,track_id FROM playlist_tracks WHERE playlist_id=?1",[id])?
                }
            }
            QueueSource::Resume => {
                let count=tx.execute("INSERT INTO captured
                    SELECT row_number() OVER(ORDER BY position)-1,track_id,position FROM playback_queue",[])?;
                if let Some(cursor) = state.current_position
                    && count > 0
                {
                    start = tx
                        .query_row(
                            "SELECT count(*) FROM captured WHERE old_position<?1",
                            [cursor],
                            |r| r.get::<_, usize>(0),
                        )?
                        .min(count - 1);
                    let old = tx.query_row(
                        "SELECT old_position FROM captured WHERE position=?1",
                        [start],
                        |r| r.get::<_, usize>(0),
                    )?;
                    if old == cursor {
                        let ended=tx.query_row("SELECT EXISTS(SELECT 1 FROM pending_advance p JOIN captured c ON c.old_position=p.cursor AND c.track_id=p.track_id WHERE client='cli' AND cursor=?1)",[cursor],|r|r.get::<_,bool>(0))?;
                        if ended {
                            start = crate::queue::next_index(
                                Some(start),
                                count,
                                state.repeat_mode,
                                false,
                            )
                            .ok_or_else(|| SpotibeeError::Queue("Reprodução concluída".into()))?;
                        } else {
                            seek_ms = state.seek_ms;
                        }
                    }
                }
                count
            }
            QueueSource::Track(id) => {
                if tx.execute(
                    "INSERT INTO captured(position,track_id) SELECT 0,id FROM tracks WHERE id=?1",
                    [id],
                )? == 0
                {
                    return Err(SpotibeeError::NotFound(format!("faixa id={id}")));
                }
                1
            }
            QueueSource::Search(query) => {
                let found = library_repo::search_tracks(&tx, query, 50)?;
                let mut insert =
                    tx.prepare("INSERT INTO captured(position,track_id) VALUES(?1,?2)")?;
                for (i, t) in found.iter().enumerate() {
                    insert.execute(params![i, t.id])?;
                }
                found.len()
            }
        };
        if count == 0 {
            return Err(SpotibeeError::Queue(
                "Nenhuma faixa encontrada para reprodução".into(),
            ));
        }
        let id = tx.query_row(
            "SELECT track_id FROM captured WHERE position=?1",
            [start],
            |r| r.get(0),
        )?;
        let first = library_repo::get_track_summary(&tx, id)?
            .ok_or_else(|| SpotibeeError::NotFound(format!("faixa {id}")))?;
        tx.commit()?;
        if smart {
            crate::audio::decoder::check_start(&first)?;
        }
        Ok(SessionQueue {
            db: Arc::new(Mutex::new(self.db)),
            start,
            count,
            seek_ms,
            first,
            state,
        })
    }
}

impl SessionQueue {
    fn database(&self) -> Result<MutexGuard<'_, Database>> {
        self.db
            .lock()
            .map_err(|_| SpotibeeError::Queue("Leitor da fila interrompido".into()))
    }

    pub fn eq_preference(&self) -> Result<crate::EqPreference> {
        super::presets::preference(self.database()?.conn(), crate::AudioClient::Cli)
    }

    pub fn save_gain(&self, mode: crate::GainMode) -> Result<()> {
        super::preferences::store_gain(self.database()?.conn(), crate::AudioClient::Cli, mode)
    }

    pub fn state(&self) -> &PlaybackState {
        &self.state
    }

    pub(crate) fn page(&self, limit: usize, offset: usize) -> Result<Vec<TrackSummary>> {
        let db = self.database()?;
        let mut stmt=db.conn().prepare_cached("SELECT c.track_id,coalesce(t.path,''),coalesce(t.title,'Indisponível'),
            ar.name,al.title,t.track_number,coalesce(t.disc_number,1),t.year,coalesce(t.duration_ms,0),
            coalesce(t.codec,''),coalesce(t.is_missing,1)
            FROM captured c LEFT JOIN tracks t ON t.id=c.track_id
            LEFT JOIN artists ar ON ar.id=t.primary_artist_id LEFT JOIN albums al ON al.id=t.album_id
            WHERE c.position>=?1 ORDER BY c.position LIMIT ?2")?;
        Ok(stmt
            .query_map(
                params![offset, limit.min(128)],
                library_repo::map_track_summary,
            )?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn gain(&self, id: i64, mode: crate::GainMode) -> Result<crate::GainChoice> {
        Ok(super::gain::lookup(self.database()?.conn(), id, mode))
    }

    pub(crate) fn refresh(&self, id: i64) -> Result<TrackSummary> {
        library_repo::get_track_summary(self.database()?.conn(), id)?
            .filter(|t| !t.is_missing)
            .ok_or_else(|| SpotibeeError::NotFound(format!("faixa {id} indisponível")))
    }

    /// Confirmar no primeiro TrackChanged, após a entrega de mídia.
    pub fn confirm(&self, state: &PlaybackState) -> Result<()> {
        let mut db = self.database()?;
        let tx = db.conn_mut().transaction()?;
        tx.execute("DELETE FROM playback_queue", [])?;
        tx.execute(
            "INSERT INTO playback_queue(position,track_id,added_at)
            SELECT position,track_id,?1 FROM captured ORDER BY position",
            [unix_timestamp_secs()],
        )?;
        queue_repo::save_playback_state(&tx, state)?;
        tx.commit()?;
        Ok(())
    }

    pub fn record_play(&self, id: i64) -> Result<()> {
        library_repo::increment_play_count(self.database()?.conn(), id)
    }

    pub fn save_at_exit(&self, state: &PlaybackState, ended: bool) -> Result<()> {
        let mut db = self.database()?;
        let tx = db.conn_mut().transaction()?;
        queue_repo::save_playback_state(&tx, state)?;
        if ended && let Some(index) = state.current_position {
            tx.execute("INSERT OR REPLACE INTO pending_advance SELECT 'cli',position,track_id FROM captured WHERE position=?1",[index])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_state(&self, state: &PlaybackState) -> Result<()> {
        queue_repo::save_playback_state(self.database()?.conn(), state)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{RepeatMode, queue::PlaybackQueue};

    fn catalog() -> LibraryService {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        lib.create_playlist("Lista", None).unwrap();
        lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<260)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            SELECT i,1,printf('%d.wav',i),1,1,'x',1,printf('Pista %06d',i),1000,'wav',1,1 FROM seq;
            INSERT INTO tracks_fts(rowid,title) SELECT id,title FROM tracks;
            INSERT INTO playlist_tracks SELECT id,1,id*2,id,0 FROM tracks;
            INSERT INTO playlist_tracks VALUES(261,1,522,1,0);
            INSERT INTO desktop_queue VALUES(42,0,0,2,NULL,NULL);
            INSERT INTO desktop_session VALUES(1,42,888,1,'off',NULL,0);").unwrap();
        lib
    }

    fn reader(q: &SessionQueue) -> PlaybackQueue {
        let pages = q.clone();
        PlaybackQueue::paged(
            q.first.clone(),
            q.start,
            q.count,
            Box::new(move |limit, offset| pages.page(limit, offset)),
        )
        .unwrap()
    }

    #[test]
    fn captura_paginada_preserva_ordem_duplicatas_e_desktop() {
        let q = catalog()
            .capture_queue(QueueSource::Playlist("Lista"))
            .unwrap();
        assert_eq!(q.page(999, 0).unwrap().len(), 128);
        q.database()
            .unwrap()
            .conn()
            .execute("DELETE FROM playlist_tracks", [])
            .unwrap();
        let mut r = reader(&q);
        for i in 0..261 {
            assert_eq!(r.current_index(), Some(i));
            assert_eq!(r.current().unwrap().id, (i % 260 + 1) as i64);
            assert_eq!(r.advance_next(false).unwrap(), i < 260);
        }
        r.set_repeat_mode(RepeatMode::All);
        assert!(r.advance_next(false).unwrap());
        assert_eq!(r.current_index(), Some(0));
        r.set_repeat_mode(RepeatMode::One);
        assert!(r.advance_next(false).unwrap());
        assert_eq!(r.current_index(), Some(0));
        q.confirm(q.state()).unwrap();
        let db = q.database().unwrap();
        assert_eq!(
            queue_repo::load_queue_page(db.conn(), 1, 260).unwrap()[0]
                .track
                .id,
            1
        );
        assert_eq!(db.conn().query_row("SELECT seek_ms FROM desktop_session JOIN desktop_queue ON current_id=desktop_queue.id WHERE track_id=2",[],|r|r.get::<_,u64>(0)).unwrap(),888);
    }

    #[test]
    fn somente_busca_por_termo_tem_teto_de_cinquenta() {
        assert_eq!(
            catalog()
                .capture_queue(QueueSource::Search("Pista"))
                .unwrap()
                .count,
            50
        );
        assert_eq!(
            catalog()
                .capture_queue(QueueSource::Track(260))
                .unwrap()
                .first
                .id,
            260
        );
        let lib = catalog();
        lib.db
            .conn()
            .execute("DELETE FROM playlist_tracks WHERE id>51", [])
            .unwrap();
        let mut r = reader(&lib.capture_queue(QueueSource::Playlist("Lista")).unwrap());
        for _ in 0..50 {
            assert!(r.advance_next(false).unwrap());
        }
        assert_eq!(r.current().unwrap().id, 51);
        assert!(!r.advance_next(false).unwrap());
    }

    #[test]
    fn retomada_com_lacunas_so_herda_tempo_da_mesma_ocorrencia() {
        for (pos, index, ms) in [(0, 0, 700), (1, 1, 0), (3, 1, 700), (5, 1, 0)] {
            let lib = catalog();
            lib.db
                .conn()
                .execute_batch("INSERT INTO playback_queue VALUES(0,1,0),(3,1,0)")
                .unwrap();
            lib.save_playback_state(&PlaybackState {
                current_position: Some(pos),
                seek_ms: 700,
                ..Default::default()
            })
            .unwrap();
            let q = lib.capture_queue(QueueSource::Resume).unwrap();
            assert_eq!((q.start, q.seek_ms), (index, ms));
        }
    }

    #[test]
    fn inicio_pendente_na_cli_retoma_proxima_sem_repetir_a_anterior() {
        let mut lib = catalog();
        lib.save_playback_session(
            &[1, 2, 1],
            &PlaybackState {
                current_position: Some(0),
                seek_ms: 1000,
                ..Default::default()
            },
        )
        .unwrap();
        lib.db
            .conn()
            .execute("INSERT INTO pending_advance VALUES('cli',0,1)", [])
            .unwrap();
        let session = lib.capture_queue(QueueSource::Resume).unwrap();
        assert_eq!(
            (session.start, session.first.id, session.seek_ms),
            (1, 2, 0)
        );
        session
            .save_at_exit(
                &PlaybackState {
                    current_position: Some(1),
                    seek_ms: 7,
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        assert_eq!(
            session
                .database()
                .unwrap()
                .conn()
                .query_row("SELECT count(*) FROM pending_advance", [], |r| r
                    .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
}
