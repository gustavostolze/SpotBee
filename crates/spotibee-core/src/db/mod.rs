pub(crate) mod browse;
pub mod library_repo;
pub mod migrations;
pub mod queue_repo;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use tracing::debug;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::error::Result;

/// Wrapper sobre a conexão SQLite configurada para alto desempenho e baixo uso de memória.
pub struct Database {
    conn: Connection,
}

impl Database {
    pub(crate) fn check_path(path: &Path) -> Result<()> {
        if path.try_exists()? {
            let conn =
                Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            migrations::inspect(&conn)?;
        }
        Ok(())
    }

    /// Abre (ou cria) o banco SQLite em disco, aplica PRAGMAs e executa migrações pendentes.
    pub fn open(path: &Path) -> Result<Self> {
        // Na primeira abertura, duas threads tentando ativar WAL ao mesmo
        // tempo podem receber SQLITE_BUSY sem passar pelo busy_timeout.
        static INITIALIZE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = INITIALIZE.lock().unwrap_or_else(|err| err.into_inner());
        let mut conn = Connection::open(path)?;
        let done = migrations::inspect(&conn)?;
        configure_pragmas(&conn, false)?;
        migrations::advance(&mut conn, done)?;
        debug!(path = %path.display(), "banco SQLite aberto e migrado");
        Ok(Self { conn })
    }

    /// Abre um banco SQLite isolado em memória (`:memory:`) para testes determinísticos.
    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure_pragmas(&conn, true)?;
        migrations::run_migrations(&mut conn)?;
        Ok(Self { conn })
    }

    /// Referência imutável à conexão SQLite interna.
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Referência mutável à conexão SQLite interna (necessária para transações).
    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }
}

pub(crate) fn fold(value: &str) -> String {
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    value
        .nfd()
        .filter(|&ch| !is_combining_mark(ch))
        .flat_map(char::to_lowercase)
        .collect()
}

fn register_search(conn: &Connection) -> Result<()> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    conn.create_scalar_function("smart_bpm", 1, flags, |ctx| {
        Ok(ctx
            .get_raw(0)
            .as_str()
            .ok()
            .and_then(crate::model::smart::parse_bpm))
    })?;
    conn.create_scalar_function("smart_fold", 1, flags, |ctx| {
        Ok(ctx
            .get_raw(0)
            .as_str()
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(fold))
    })?;
    conn.create_scalar_function("matches_filter", -1, flags, |ctx| {
        let query = ctx.get_or_create_aux(0, |v| v.as_str().map(fold))?;
        let mut fields = String::new();
        for i in 1..ctx.len() {
            if let Ok(value) = ctx.get_raw(i).as_str() {
                if !fields.is_empty() {
                    fields.push(' ');
                }
                if value.is_ascii() {
                    let start = fields.len();
                    fields.push_str(value);
                    fields[start..].make_ascii_lowercase();
                } else {
                    fields.push_str(&fold(value));
                }
            }
        }
        Ok(query.split_whitespace().all(|term| fields.contains(term)))
    })?;
    Ok(())
}

fn configure_pragmas(conn: &Connection, in_memory: bool) -> Result<()> {
    register_search(conn)?;
    conn.execute_batch(
        "
        PRAGMA foreign_keys = ON;
        PRAGMA temp_store = MEMORY;
        PRAGMA busy_timeout = 5000;
        ",
    )?;

    if !in_memory {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            ",
        )?;
    }

    Ok(())
}

/// Retorna timestamp Unix atual em segundos.
pub fn unix_timestamp_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Normaliza uma string para chaves de deduplicação (trim, lowercase e espaços colapsados).
pub fn normalize_key(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn normalize_key_colapsa_espacos_e_minusculas() {
        assert_eq!(normalize_key("  Pink   Floyd \n"), "pink floyd");
        assert_eq!(normalize_key("AC/DC"), "ac/dc");
    }

    #[test]
    fn open_in_memory_aplica_schema_e_foreign_keys() {
        let db = Database::open_in_memory().unwrap();
        let fk_enabled: i64 = db
            .conn()
            .query_row("PRAGMA foreign_keys;", [], |row| row.get(0))
            .unwrap();
        assert_eq!(fk_enabled, 1);

        let table_count: i64 = db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('tracks', 'albums', 'artists', 'genres', 'playlists', 'playlist_tracks', 'playback_queue', 'playback_state', 'tracks_fts')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(table_count, 9);
    }
}
