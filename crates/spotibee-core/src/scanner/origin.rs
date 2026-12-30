use super::*;
use rusqlite::Connection;
use std::path::PathBuf;

pub(super) struct Origin {
    path: PathBuf,
    key: String,
}

fn identity(path: &Path) -> Result<String> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() {
        return Err(SpotibeeError::Offline(path.display().to_string()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let created = meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|v| v.as_nanos())
            .unwrap_or(0);
        Ok(format!("unix:{}:{}:{created}", meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        let handle = winapi_util::Handle::from_path_any(path)?;
        let info = winapi_util::file::information(&handle)?;
        Ok(format!(
            "windows:{}:{}",
            info.volume_serial_number(),
            info.file_index()
        ))
    }
    #[cfg(not(any(unix, windows)))]
    Err(SpotibeeError::Offline(path.display().to_string()))
}

fn witness(conn: &Connection, id: i64) -> Result<bool> {
    let mut stmt=conn.prepare("SELECT path,file_size,mtime_ns,full_hash FROM tracks WHERE root_id=?1 AND full_hash IS NOT NULL AND is_missing=0 ORDER BY id LIMIT 32")?;
    let mut rows = stmt.query([id])?;
    while let Some(row) = rows.next()? {
        let path = PathBuf::from(row.get::<_, String>(0)?);
        let expected: String = row.get(3)?;
        if let Ok(Some(hash)) = signature(&path, row.get(1)?, row.get(2)?, || Ok(true))
            && hash == expected
        {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Origin {
    pub fn bind(conn: &Connection, id: i64, path: &Path) -> Result<Self> {
        let key = identity(path)?;
        let old = conn
            .query_row(
                "SELECT identity FROM root_origins WHERE root_id=?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if let Some(old) = old {
            if key != old {
                return Err(unconfirmed(path));
            }
        } else {
            let populated = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE root_id=?1)",
                [id],
                |r| r.get::<_, bool>(0),
            )?;
            if populated && !witness(conn, id)? {
                return Err(unconfirmed(path));
            }
            conn.execute("INSERT INTO root_origins VALUES(?1,?2)", params![id, key])?;
        }
        Ok(Self {
            path: path.into(),
            key,
        })
    }

    pub fn check(&self) -> Result<()> {
        if identity(&self.path).is_ok_and(|key| key == self.key) {
            Ok(())
        } else {
            Err(unconfirmed(&self.path))
        }
    }
}

fn unconfirmed(path: &Path) -> SpotibeeError {
    SpotibeeError::Offline(format!(
        "origem não confirmada · {} · confira o volume antes de usar confirm-root",
        path.display()
    ))
}

/// Ação explícita após o usuário conferir a montagem. Só vincula a raiz.
pub(crate) fn confirm_root(db: &Database, path: &Path) -> Result<()> {
    let path = path.canonicalize()?;

    let id = db.conn().query_row(
        "SELECT id FROM library_roots WHERE path=?1",
        [path.to_string_lossy()],
        |r| r.get::<_, i64>(0),
    )?;
    let _lock = lock_root(db, id)?;
    crate::service::watch::ensure_owner(db.conn(), &path)?;
    db.conn().execute("INSERT INTO root_origins VALUES(?1,?2) ON CONFLICT(root_id) DO UPDATE SET identity=excluded.identity",params![id,identity(&path)?])?;
    Ok(())
}
