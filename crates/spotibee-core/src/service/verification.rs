use super::*;
use crate::scanner::modified_time_ns;
use rusqlite::{OptionalExtension, params};
use std::fs::File;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

static AUDIO_PRIORITY: Mutex<Option<Instant>> = Mutex::new(None);

/// Sinal do produtor de PCM, nunca do callback CPAL.
pub(crate) fn yield_to_audio() {
    if let Ok(mut until) = AUDIO_PRIORITY.try_lock() {
        *until = Some(Instant::now() + Duration::from_millis(250));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerificationProgress {
    pub automatic: bool,
    pub paused: bool,
    pub verified: usize,
    pub pending: usize,
    pub unavailable: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reconciliation {
    Independent,
    Defer,
    Associate,
    KeepOldRating,
    KeepNewRating,
}

pub(crate) fn signature(
    path: &Path,
    size: i64,
    mtime: i64,
    mut proceed: impl FnMut() -> Result<bool>,
) -> Result<Option<String>> {
    let mut file = File::open(path)?;
    let stable = |m: std::fs::Metadata| {
        m.is_file() && m.len() == size as u64 && modified_time_ns(&m) == mtime && mtime != 0
    };
    if !stable(file.metadata()?) {
        return Ok(None);
    }
    let mut hash = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0;
    loop {
        if !proceed()? {
            return Ok(None);
        }
        let count = file.read(&mut buf)?;
        if count == 0 {
            break;
        }
        hash.update(&buf[..count]);
        total += count as i64;
    }
    if total != size || !stable(file.metadata()?) || !stable(path.metadata()?) {
        return Ok(None);
    }
    // Mesma representação da triagem quando o arquivo cabe no primeiro bloco.
    hash.update(&size.to_le_bytes());
    Ok(Some(hash.finalize().to_hex().to_string()))
}

impl LibraryService {
    pub fn verification_progress(&self) -> Result<VerificationProgress> {
        Ok(self.db.conn().query_row(
            "SELECT automatic,paused,
            (SELECT count(*) FROM tracks WHERE full_hash IS NOT NULL),
            (SELECT count(*) FROM tracks WHERE full_hash IS NULL AND is_missing=0),
            (SELECT count(*) FROM tracks WHERE full_hash IS NULL AND is_missing=1)
            FROM verification",
            [],
            |r| {
                Ok(VerificationProgress {
                    automatic: r.get(0)?,
                    paused: r.get(1)?,
                    verified: r.get(2)?,
                    pending: r.get(3)?,
                    unavailable: r.get(4)?,
                })
            },
        )?)
    }

    pub fn configure_verification(
        &self,
        automatic: Option<bool>,
        paused: Option<bool>,
    ) -> Result<()> {
        self.db.conn().execute(
            "UPDATE verification SET automatic=coalesce(?1,automatic),paused=coalesce(?2,paused)",
            params![automatic, paused],
        )?;
        Ok(())
    }

    /// Execute no trabalhador do catálogo com uma conexão própria.
    pub fn verify_content(&self, manual: bool, cancel: impl Fn() -> bool) -> Result<usize> {
        let conn = self.db.conn();
        let _lock = if let Some(path) = conn.path().filter(|p| !p.is_empty()) {
            let f = File::options()
                .create(true)
                .write(true)
                .truncate(false)
                .open(format!("{path}.verify.lock"))?;
            match f.try_lock() {
                Ok(()) => Some(f),
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(SpotibeeError::Queue("Verificação já em andamento".into()));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
            }
        } else {
            None
        };
        let enabled = || -> Result<bool> {
            Ok(!cancel()
                && conn.query_row(
                    "SELECT NOT paused AND (automatic OR ?1) FROM verification",
                    [manual],
                    |r| r.get(0),
                )?)
        };
        let mut completed = 0;
        // Dois cursores impedem que uma raiz desconectada provoque buscas
        // quadráticas. A cada arquivo, voltar a consultar os recém-chegados.
        let mut cursors = [0_i64; 2];
        let mut next = conn.prepare(
            "SELECT id,path,file_size,mtime_ns FROM tracks
             WHERE full_hash IS NULL AND is_missing=0 AND verify_priority=?1 AND id>?2
             ORDER BY id LIMIT 1",
        )?;
        while enabled()? {
            let mut item = None;
            for priority in [1, 0] {
                item = next
                    .query_row(params![priority, cursors[priority]], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get(2)?,
                            r.get(3)?,
                        ))
                    })
                    .optional()?;
                if let Some((id, ..)) = item {
                    cursors[priority] = id;
                    break;
                }
            }
            let Some((id, path, size, mtime)) = item else {
                break;
            };
            let mut interrupted = false;
            let result = signature(Path::new(&path), size, mtime, || {
                loop {
                    if !enabled()? {
                        interrupted = true;
                        return Ok(false);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    if !AUDIO_PRIORITY
                        .lock()
                        .is_ok_and(|guard| guard.is_some_and(|t| Instant::now() < t))
                    {
                        return Ok(true);
                    }
                }
            });
            if interrupted || !enabled()? {
                break;
            }
            if let Ok(Some(hash)) = result {
                let n=conn.execute("UPDATE tracks SET full_hash=?1 WHERE id=?2 AND path=?3 AND file_size=?4 AND mtime_ns=?5 AND is_missing=0 AND full_hash IS NULL",params![hash,id,path,size,mtime])?;
                if n == 1 {
                    completed += 1;
                    continue;
                }
            } else if let Err(err) = result {
                tracing::warn!(id,error=%err,"assinatura adiada");
            }
        }
        Ok(completed)
    }
}

impl LibraryService {
    /// Candidatas de triagem. Também é possível indicar diretamente outro ID,
    /// por exemplo depois de editar as tags durante a mudança de pasta.
    pub fn move_candidates(&self, missing: i64, after: i64) -> Result<Vec<i64>> {
        let mut stmt=self.db.conn().prepare(
            "SELECT b.id FROM tracks a JOIN tracks b ON a.content_hash=b.content_hash AND a.file_size=b.file_size
             WHERE a.id=?1 AND a.is_missing=1 AND b.is_missing=0 AND b.id>?2
             AND NOT EXISTS (SELECT 1 FROM independent_copies WHERE missing=a.id AND present=b.id)
             ORDER BY b.id LIMIT 128")?;
        Ok(stmt
            .query_map(params![missing, after], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Preserva a identidade antiga e incorpora os vínculos da cópia confirmada.
    pub fn reconcile_move(
        &mut self,
        missing: i64,
        present: i64,
        decision: Reconciliation,
    ) -> Result<()> {
        use Reconciliation::*;
        if decision == Defer {
            return Ok(());
        }
        let stale = || {
            SpotibeeError::InvalidInput("A origem ou o destino mudou. Revise a associação.".into())
        };
        let conn = self.db.conn();
        let (root,generation,path,size,stamp,hash,old_path,old_root)=conn.query_row(
            "SELECT b.root_id,b.scan_generation,b.path,b.file_size,b.mtime_ns,b.content_hash,a.path,r.path
             FROM tracks a JOIN tracks b JOIN library_roots r ON r.id=a.root_id
             WHERE a.id=?1 AND b.id=?2 AND a.is_missing=1 AND b.is_missing=0",
            params![missing,present], |r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,
                r.get::<_,i64>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?))).optional()?.ok_or_else(stale)?;
        if decision == Independent {
            conn.execute(
                "INSERT OR IGNORE INTO independent_copies VALUES(?1,?2)",
                params![missing, present],
            )?;
            return Ok(());
        }
        let old_root_id =
            conn.query_row("SELECT root_id FROM tracks WHERE id=?1", [missing], |r| {
                r.get::<_, i64>(0)
            })?;
        let _first = crate::scanner::lock_root(&self.db, root.min(old_root_id))?;
        let _second = if root != old_root_id {
            crate::scanner::lock_root(&self.db, root.max(old_root_id))?
        } else {
            None
        };
        let path = Path::new(&path);
        if !Path::new(&old_root).is_dir()
            || Path::new(&old_path).try_exists()?
            || crate::metadata::hash::compute_partial_hash(path)? != (size, hash.clone())
        {
            return Err(stale());
        }
        let input = crate::metadata::extract_track_metadata(
            path,
            size,
            stamp,
            hash,
            &self.artwork_cache_dir,
        )?;
        if modified_time_ns(&path.metadata()?) != stamp {
            return Err(stale());
        }
        let tx = self
            .db
            .conn_mut()
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (old,new)=tx.query_row("SELECT a.rating,b.rating FROM tracks a JOIN tracks b
             WHERE a.id=?1 AND b.id=?2 AND a.is_missing=1 AND b.is_missing=0 AND a.path=?3 AND b.path=?4
             AND b.file_size=?5 AND b.mtime_ns=?6 AND b.scan_generation=?7 AND b.root_id=?8",
             params![missing,present,old_path,path.to_string_lossy(),size,stamp,generation,root],
             |r|Ok((r.get::<_,Option<i64>>(0)?,r.get::<_,Option<i64>>(1)?))).optional()?.ok_or_else(stale)?;
        if decision == Associate && old.is_some() && new.is_some() && old != new {
            return Err(SpotibeeError::InvalidInput(
                "Avaliações diferentes. Escolha a antiga ou a nova.".into(),
            ));
        }
        let rating = if decision == KeepNewRating {
            new.or(old)
        } else {
            old.or(new)
        };
        tx.execute("UPDATE tracks AS a SET rating=?3, play_count=a.play_count+b.play_count,
            last_played_at=CASE WHEN b.last_played_at>coalesce(a.last_played_at,-1) THEN b.last_played_at ELSE a.last_played_at END
            FROM tracks b WHERE a.id=?1 AND b.id=?2",params![missing,present,rating])?;
        tx.execute(
            "INSERT INTO favorites SELECT ?1,added_at FROM favorites WHERE track_id=?2
            ON CONFLICT(track_id) DO UPDATE SET added_at=min(added_at,excluded.added_at)",
            params![missing, present],
        )?;
        for sql in [
            "UPDATE playlist_tracks SET track_id=?1 WHERE track_id=?2",
            "UPDATE playback_queue SET track_id=?1 WHERE track_id=?2",
            "UPDATE desktop_queue SET track_id=?1 WHERE track_id=?2",
        ] {
            tx.execute(sql, params![missing, present])?;
        }
        tx.execute("DELETE FROM tracks_fts WHERE rowid=?1", [present])?;
        tx.execute("DELETE FROM tracks WHERE id=?1", [present])?;
        library_repo::upsert_scanned_track(&tx, root, generation, Some(missing), &input)?;
        tx.commit()?;
        self.ranking.get_mut().take();
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn conteudo_instavel_e_desconexao_sao_reversiveis() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("signal");
        fs::write(&path, [0u8; 1024]).unwrap();
        let stamp = modified_time_ns(&path.metadata().unwrap());
        let changed = signature(&path, 1024, stamp, || {
            fs::write(&path, b"x")?;
            Ok(true)
        })
        .unwrap();
        assert!(changed.is_none());
        let lib = LibraryService::open_in_memory(tmp.path().join("cache")).unwrap();
        let conn = lib.db.conn();
        let stamp = modified_time_ns(&path.metadata().unwrap());
        conn.execute(
            "INSERT INTO library_roots VALUES(1,?1,1,NULL)",
            [tmp.path().to_string_lossy()],
        )
        .unwrap();
        conn.execute("INSERT INTO tracks(root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,?1,1,?2,'x',1,'Som',1,'wav',0,0)",params![path.to_string_lossy(),stamp]).unwrap();
        fs::rename(&path, tmp.path().join("offline")).unwrap();
        assert_eq!(lib.verify_content(true, || false).unwrap(), 0);
        assert_eq!(lib.verification_progress().unwrap().pending, 1);
        fs::rename(tmp.path().join("offline"), &path).unwrap();
        lib.configure_verification(Some(false), None).unwrap();
        assert_eq!(lib.verify_content(false, || false).unwrap(), 0);
        assert_eq!(lib.verify_content(true, || false).unwrap(), 1);
        assert_eq!(lib.verify_content(true, || false).unwrap(), 0);
    }

    #[test]
    fn prioridade_e_retomada_em_cem_mil() {
        let tmp = tempdir().unwrap();
        let lib = LibraryService::open_in_memory(tmp.path().join("cache")).unwrap();
        let conn = lib.db.conn();
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/synthetic',1,NULL);
            WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<99990)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            SELECT i,1,printf('/synthetic/%d',i),1,1,'x',1,'Som',1,'wav',0,0 FROM n;
            UPDATE tracks SET verify_priority=0;").unwrap();
        for i in 0..10 {
            let path = tmp.path().join(format!("novo{i}"));
            fs::write(&path, [0u8; 65536]).unwrap();
            let stamp = modified_time_ns(&path.metadata().unwrap());
            conn.execute("INSERT INTO tracks(root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
                VALUES(1,?1,65536,?2,'x',1,'Novo',1,'wav',0,0)",params![path.to_string_lossy(),stamp]).unwrap();
        }
        lib.configure_verification(None, Some(true)).unwrap();
        assert_eq!(lib.verify_content(false, || false).unwrap(), 0);
        lib.configure_verification(None, Some(false)).unwrap();
        let start = Instant::now();
        let completed = lib
            .verify_content(false, || {
                conn.query_row(
                    "SELECT count(*) FROM tracks WHERE id>99990 AND full_hash IS NOT NULL",
                    [],
                    |r| r.get::<_, usize>(0),
                )
                .unwrap()
                    == 10
            })
            .unwrap();
        assert_eq!(completed, 10);
        let elapsed = start.elapsed();
        let page = Instant::now();
        assert_eq!(lib.track_page("", 128, 0).unwrap().len(), 128);
        eprintln!("dez novas {elapsed:?}, página {:?}", page.elapsed());
        assert_eq!(lib.verification_progress().unwrap().pending, 99990);
    }
}
