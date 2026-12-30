//! Duas observações por passagem, sem esperar 750 ms para cada arquivo.
use super::*;
use crate::metadata::artwork::{EXTERNAL_COVER_NAMES, read_limited, validate};
use rusqlite::Connection;
use std::io::Read;

fn unstable(path: &Path) -> SpotibeeError {
    SpotibeeError::InvalidInput(format!(
        "arquivo incompleto ou em alteração · {}",
        path.display()
    ))
}

pub(super) fn observe(conn: &Connection, root: &Path, proceed: &dyn Fn() -> bool) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch("CREATE TEMP TABLE IF NOT EXISTS observed(path TEXT PRIMARY KEY,size INTEGER,stamp INTEGER) WITHOUT ROWID;
        DELETE FROM observed;")?;
    let mut changed = false;
    {
        let mut save = tx.prepare("INSERT OR REPLACE INTO observed VALUES(?1,?2,?3)")?;
        let mut known = tx.prepare(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE path=?1 AND file_size=?2 AND mtime_ns=?3)",
        )?;
        for item in WalkDir::new(root).follow_links(false) {
            continuing(proceed)?;
            let entry = item.map_err(|err| SpotibeeError::Offline(err.to_string()))?;
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let cover = entry
                .file_name()
                .to_str()
                .is_some_and(|s| EXTERNAL_COVER_NAMES.contains(&s));
            if !cover && !is_supported_audio_file(p) {
                continue;
            }
            let meta = p.metadata()?;
            let args = params![p.to_string_lossy(), meta.len(), modified_time_ns(&meta)];
            if !cover && known.query_row(args, |r| r.get::<_, bool>(0))? {
                continue;
            }
            save.execute(args)?;
            changed = true;
        }
    }
    tx.commit()?;
    if changed {
        stable_wait(proceed)?;
    }
    Ok(())
}

fn check(conn: &Connection, path: &Path, meta: &fs::Metadata) -> Result<()> {
    let key = modified_time_ns(meta);
    let stable = conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM observed WHERE path=?1 AND size=?2 AND stamp=?3)",
        )?
        .query_row(params![path.to_string_lossy(), meta.len(), key], |r| {
            r.get::<_, bool>(0)
        })?;
    if key == 0 || !stable || !meta.is_file() {
        return Err(unstable(path));
    }
    Ok(())
}

pub(super) fn audio(conn: &Connection, path: &Path, meta: &fs::Metadata) -> Result<()> {
    check(conn, path, meta)?;
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("wav"))
    {
        let mut header = [0u8; 8];
        fs::File::open(path)?.read_exact(&mut header)?;
        if &header[..4] == b"RIFF" {
            let declared = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            if u64::from(declared) + 8 > meta.len() {
                return Err(unstable(path));
            }
        }
    }
    crate::audio::decoder::check_packet(path, 0)
}

pub(super) fn cover(conn: &Connection, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        for name in EXTERNAL_COVER_NAMES {
            let p = dir.join(name);
            if p.try_exists()? {
                check(conn, &p, &p.symlink_metadata()?)?;
                validate(&read_limited(&p)?)?;
                check(conn, &p, &p.symlink_metadata()?)?;
                break;
            }
        }
    }
    Ok(())
}
