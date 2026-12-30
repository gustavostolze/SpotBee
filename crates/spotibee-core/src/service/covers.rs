use super::*;
use crate::metadata::artwork::{publish, read_limited, validate};
use crate::metadata::hash::hash_bytes;
use rusqlite::{OptionalExtension, params};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverMaintenance {
    Verify,
    Repair,
    Clear,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverReport {
    pub checked: usize,
    pub recovered: usize,
    pub unavailable: usize,
    pub failed: usize,
    pub cleared: usize,
}

enum Outcome {
    Valid,
    Recovered,
    Unavailable,
    Cleared,
}

static WRITERS: [Mutex<()>; 32] = [const { Mutex::new(()) }; 32];

fn verified(path: &Path, hash: &str) -> Result<Option<Vec<u8>>> {
    let bytes = match read_limited(path) {
        Ok(b) => b,
        Err(SpotibeeError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(SpotibeeError::InvalidInput(_)) => return Ok(None),
        Err(err) => return Err(err),
    };
    Ok((hash_bytes(&bytes) == hash && validate(&bytes).is_ok()).then_some(bytes))
}

impl LibraryService {
    /// Chamado no leitor de imagens, fora das threads de UI e áudio.
    pub fn ensure_cover(&self, path: &Path) -> Result<bool> {
        Ok(matches!(
            self.cover(path, CoverMaintenance::Repair)?,
            Outcome::Valid | Outcome::Recovered
        ))
    }

    fn cover(&self, path: &Path, operation: CoverMaintenance) -> Result<Outcome> {
        let Some(hash) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            return Ok(Outcome::Unavailable);
        };
        let root = &self.artwork_cache_dir;
        let shard = root.join(&hash[..2]);
        if path.parent() != Some(shard.as_path()) || shard.is_symlink() {
            return Err(SpotibeeError::InvalidInput(
                "Caminho de capa fora do cache".into(),
            ));
        }
        let key = hash.as_bytes()[0] as usize % WRITERS.len();
        let _guard = WRITERS[key].lock().unwrap_or_else(|e| e.into_inner());
        let conn = self.db.conn();
        let Some((id, custom)) = conn
            .query_row(
                "SELECT a.id,EXISTS(SELECT 1 FROM playlists p WHERE p.artwork_id=a.id)
             FROM artwork a WHERE a.hash=?1 AND a.cache_path=?2",
                params![hash, path.to_string_lossy()],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?
        else {
            return Ok(Outcome::Unavailable);
        };
        let cached = verified(path, hash)?;
        let original = self.originals.join(hash);
        if custom && operation != CoverMaintenance::Verify {
            match (verified(&original, hash)?, &cached) {
                (None, Some(bytes)) => publish(&original, bytes)?,
                (Some(bytes), None) if operation == CoverMaintenance::Repair => {
                    publish(path, &bytes)?;
                    return Ok(Outcome::Recovered);
                }
                (None, None) if operation == CoverMaintenance::Clear => {
                    return Ok(Outcome::Unavailable);
                }
                _ => {}
            }
        }
        if operation == CoverMaintenance::Clear {
            // Só remove cópias com fonte recuperável comprovada.
            if !custom && !self.rebuild_source(id, hash)? {
                return Ok(Outcome::Unavailable);
            }
            match std::fs::remove_file(path) {
                Ok(()) => return Ok(Outcome::Cleared),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Outcome::Valid),
                Err(e) => return Err(e.into()),
            }
        }
        if cached.is_some() {
            return Ok(Outcome::Valid);
        }
        if operation == CoverMaintenance::Verify || !self.rebuild_source(id, hash)? {
            return Ok(Outcome::Unavailable);
        }
        let Some(bytes) = verified(path, hash)? else {
            return Ok(Outcome::Unavailable);
        };
        if custom {
            publish(&original, &bytes)?;
        }
        Ok(Outcome::Recovered)
    }

    fn rebuild_source(&self, id: i64, hash: &str) -> Result<bool> {
        let mut stmt = self.db.conn().prepare(
            "SELECT path,file_size,mtime_ns,content_hash FROM tracks
             WHERE artwork_id=?1 AND is_missing=0 ORDER BY artwork_embedded DESC,id",
        )?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let source = PathBuf::from(row.get::<_, String>(0)?);
            if !source.is_file() {
                continue;
            }
            match crate::metadata::extract_track_metadata(
                &source,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                &self.artwork_cache_dir,
            ) {
                Ok(track) if track.artwork.as_ref().is_some_and(|a| a.hash == hash) => {
                    return Ok(true);
                }
                Err(SpotibeeError::Io(err)) => return Err(err.into()),
                _ => {}
            }
        }
        Ok(false)
    }

    pub fn maintain_covers(
        &self,
        operation: CoverMaintenance,
        mut progress: impl FnMut(CoverReport),
    ) -> Result<CoverReport> {
        let mut report = CoverReport::default();
        let mut cursor = 0;
        let mut stmt = self
            .db
            .conn()
            .prepare("SELECT id,cache_path FROM artwork WHERE id>?1 ORDER BY id LIMIT 128")?;
        loop {
            let page = stmt
                .query_map([cursor], |r| {
                    Ok((r.get::<_, i64>(0)?, PathBuf::from(r.get::<_, String>(1)?)))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if page.is_empty() {
                break;
            }
            for (id, path) in page {
                cursor = id;
                report.checked += 1;
                match self.cover(&path, operation) {
                    Ok(Outcome::Valid) => {}
                    Ok(Outcome::Recovered) => report.recovered += 1,
                    Ok(Outcome::Unavailable) => report.unavailable += 1,
                    Ok(Outcome::Cleared) => report.cleared += 1,
                    Err(error) => {
                        tracing::warn!(id,%error,"Falha na manutenção de capa");
                        report.failed += 1;
                    }
                }
                progress(report);
            }
        }
        Ok(report)
    }
}
