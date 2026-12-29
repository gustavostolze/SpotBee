use rusqlite::{Connection, params};
use tracing::info;

use crate::db::unix_timestamp_secs;
use crate::error::{Result, SpotibeeError};

struct Migration {
    version: i64,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../../migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../../migrations/0002_artwork_source.sql"),
    },
    Migration {
        version: 3,
        sql: include_str!("../../migrations/0003_library_title.sql"),
    },
    Migration {
        version: 4,
        sql: include_str!("../../migrations/0004_playlist_occurrences.sql"),
    },
    Migration {
        version: 5,
        sql: include_str!("../../migrations/0005_favorites.sql"),
    },
    Migration {
        version: 6,
        sql: include_str!("../../migrations/0006_playlist_artwork.sql"),
    },
    Migration {
        version: 7,
        sql: include_str!("../../migrations/0007_playlist_views.sql"),
    },
    Migration {
        version: 8,
        sql: include_str!("../../migrations/0008_desktop_session.sql"),
    },
    Migration {
        version: 9,
        sql: include_str!("../../migrations/0009_home_indexes.sql"),
    },
    Migration {
        version: 10,
        sql: include_str!("../../migrations/0010_home_shortcuts.sql"),
    },
];

/// Executa todas as migrações ainda não registradas na tabela `schema_migrations`.
pub fn run_migrations(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version     INTEGER PRIMARY KEY,
            applied_at  INTEGER NOT NULL
        );",
    )?;

    for migration in MIGRATIONS {
        if is_applied(conn, migration.version)? {
            continue;
        }

        // Outro processo pode ter aplicado a versão enquanto esperávamos a escrita.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if is_applied(&tx, migration.version)? {
            continue;
        }
        tx.execute_batch(migration.sql)
            .map_err(|err| SpotibeeError::Migration {
                version: migration.version,
                reason: err.to_string(),
            })?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            params![migration.version, unix_timestamp_secs()],
        )?;
        tx.commit()?;

        info!(version = migration.version, "migração SQLite aplicada");
    }

    Ok(())
}

fn is_applied(conn: &Connection, version: i64) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version = ?1)",
        params![version],
        |row| row.get(0),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn atualiza_banco_v1_preservando_faixas_e_origem_desconhecida() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0].sql).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL);
             INSERT INTO schema_migrations VALUES (1, 0);
             INSERT INTO library_roots VALUES (1, '/test', 0, NULL);
             INSERT INTO artwork (id, hash, mime_type, byte_size, cache_path, created_at)
             VALUES (1, 'hash', 'image/jpeg', 10, '/cache', 0);
             INSERT INTO tracks (root_id, path, file_size, mtime_ns, content_hash, scan_generation,
                                 title, artwork_id, duration_ms, codec, added_at, updated_at)
             VALUES (1, '/test/a', 10, 1, 'a', 1, 'A', 1, 20, 'wav', 0, 0),
                    (1, '/test/b', 10, 1, 'b', 1, 'B', NULL, 20, 'wav', 0, 0);"
        ).unwrap();
        run_migrations(&mut conn).unwrap();
        let mut stmt = conn
            .prepare("SELECT artwork_id, artwork_embedded FROM tracks ORDER BY id")
            .unwrap();
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<bool>>(1)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(rows, [(Some(1), None), (None, Some(false))]);
    }

    #[test]
    fn migra_v3_com_lacunas_duplicatas_e_datas_iguais() {
        let mut conn = Connection::open_in_memory().unwrap();
        for migration in &MIGRATIONS[..3] {
            conn.execute_batch(migration.sql).unwrap();
        }
        conn.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL);
            INSERT INTO schema_migrations VALUES(1,0),(2,0),(3,0);
            INSERT INTO library_roots VALUES(1,'/music',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(7,1,'/music/a',1,1,'x',1,'A',12,'wav',0,0);
            INSERT INTO playlists(id,name,created_at,updated_at) VALUES(1,'Sol',0,0),(2,'sol',0,0);
            INSERT INTO playlist_tracks VALUES(1,0,7,10),(1,8,7,10);").unwrap();
        run_migrations(&mut conn).unwrap();
        use crate::db::library_repo::*;
        assert!(find_playlist_id_by_name(&conn, "SOL").is_err());
        assert_eq!(find_playlist_id_by_name(&conn, "sol").unwrap(), Some(2));
        let first = occurrences(&conn, 1, 1, 0).unwrap().remove(0);
        let other = occurrences(&conn, 1, 1, 1).unwrap().remove(0);
        assert_ne!(first.id, other.id);
        assert_eq!(
            (other.item.track.id, other.position, other.added_at),
            (7, 8, 10)
        );
        conn.execute(
            "UPDATE playlist_tracks SET position=2 WHERE id=?1",
            [other.id],
        )
        .unwrap();
        assert_eq!(occurrences(&conn, 1, 1, 1).unwrap()[0].id, other.id);
        assert_eq!(get_playlist_page(&conn, 1, 20, 0).unwrap().len(), 2);
    }

    #[test]
    fn migrations_sao_idempotentes() {
        let mut conn = Connection::open_in_memory().unwrap();
        run_migrations(&mut conn).unwrap();
        run_migrations(&mut conn).unwrap();

        let applied: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(applied, i64::try_from(MIGRATIONS.len()).unwrap());
    }
}
