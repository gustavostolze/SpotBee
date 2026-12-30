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
    Migration {
        version: 11,
        sql: include_str!("../../migrations/0011_track_identity.sql"),
    },
    Migration {
        version: 12,
        sql: include_str!("../../migrations/0012_verification.sql"),
    },
    Migration {
        version: 13,
        sql: include_str!("../../migrations/0013_selection.sql"),
    },
    Migration {
        version: 14,
        sql: include_str!("../../migrations/0014_cover_sources.sql"),
    },
    Migration {
        version: 15,
        sql: include_str!("../../migrations/0015_pending_advance.sql"),
    },
    Migration {
        version: 16,
        sql: include_str!("../../migrations/0016_audio_settings.sql"),
    },
    Migration {
        version: 17,
        sql: include_str!("../../migrations/0017_eq_presets.sql"),
    },
    Migration {
        version: 18,
        sql: include_str!("../../migrations/0018_smart_revision.sql"),
    },
    Migration {
        version: 19,
        sql: include_str!("../../migrations/0019_smart_revisions.sql"),
    },
    Migration {
        version: 20,
        sql: include_str!("../../migrations/0020_watched_roots.sql"),
    },
    Migration {
        version: 21,
        sql: include_str!("../../migrations/0021_root_origins.sql"),
    },
    Migration {
        version: 22,
        sql: include_str!("../../migrations/0022_catalog_updates.sql"),
    },
];

/// Somente leituras, inclusive antes de mudar o modo de journal.
/// O histórico precisa ser um prefixo exato das versões conhecidas.
pub(super) fn inspect(conn: &Connection) -> Result<usize> {
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        let version = inspect(&tx)?;
        tx.commit()?;
        return Ok(version);
    }
    let unsupported = |version| {
        SpotibeeError::Migration {
        version,
        reason:"versão futura ou histórico incoerente. Atualize o Spotibee ou confira uma cópia consistente do banco".into(),
    }
    };
    let tag = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?;
    if tag < 0 || tag > MIGRATIONS.len() as i64 {
        return Err(unsupported(tag));
    }
    let has_history=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='schema_migrations')",[],|r|r.get::<_,bool>(0))?;
    if !has_history {
        if conn
            .prepare("SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' LIMIT 1")?
            .exists([])?
        {
            return Err(unsupported(0));
        }
        return Ok(0);
    }
    let mut stmt = conn
        .prepare("SELECT version,applied_at FROM schema_migrations ORDER BY version")
        .map_err(|_| unsupported(0))?;
    let mut rows = stmt.query([])?;
    let mut count = 0;
    while let Some(r) = rows.next()? {
        let v = r.get::<_, i64>(0).map_err(|_| unsupported(0))?;
        if MIGRATIONS.get(count).map(|m| m.version) != Some(v) || r.get::<_, i64>(1).is_err() {
            return Err(unsupported(v));
        }
        count += 1;
    }
    // Uma marca por versão também detecta a remoção do último registro
    // do histórico, caso em que a sequência ainda parece contínua.
    let markers = [
        "tracks",
        "tracks.artwork_embedded",
        "idx_tracks_available_title",
        "idx_playlist_tracks_added",
        "favorites",
        "playlists.artwork_id",
        "playlist_views",
        "desktop_session",
        "idx_home_recent",
        "home_shortcuts",
        "track_sequence",
        "verification",
        "catalog_revision",
        "cover_sources",
        "pending_advance",
        "audio_settings",
        "eq_presets",
        "smart_track_genres_INSERT",
        "smart_revisions",
        "watched_roots",
        "root_origins",
        "external_artwork_changed",
    ];
    let mut query=conn.prepare("SELECT name FROM sqlite_schema
        UNION ALL SELECT 'tracks.artwork_embedded' FROM pragma_table_info('tracks') WHERE name='artwork_embedded'
        UNION ALL SELECT 'playlists.artwork_id' FROM pragma_table_info('playlists') WHERE name='artwork_id'")?;
    let objects = query
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    for (i, key) in markers.iter().enumerate() {
        if (i < count) != objects.contains(*key) {
            return Err(unsupported(i as i64 + 1));
        }
    }
    Ok(count)
}

/// Executa todas as migrações ainda não registradas na tabela `schema_migrations`.
pub fn run_migrations(conn: &mut Connection) -> Result<()> {
    let done = inspect(conn)?;
    advance(conn, done)
}

pub(super) fn advance(conn: &mut Connection, done: usize) -> Result<()> {
    if done == MIGRATIONS.len() {
        return Ok(());
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version     INTEGER PRIMARY KEY,
            applied_at  INTEGER NOT NULL
        );",
    )?;

    for migration in &MIGRATIONS[done..] {
        // Outro processo pode ter aplicado a versão enquanto esperávamos a escrita.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if inspect(&tx)? as i64 >= migration.version {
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn v10_isola_referencias_incertas_e_reverte_falha() {
        let tmp = tempfile::tempdir().unwrap();
        let wav = tmp.path().join("ok.wav");
        std::fs::write(&wav, []).unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL);").unwrap();
        for m in &MIGRATIONS[..10] {
            conn.execute_batch(m.sql).unwrap();
            conn.execute("INSERT INTO schema_migrations VALUES(?1,0)", [m.version])
                .unwrap();
        }
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/test',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,1,'novo',1,0,'x',1,'Reutilizado',1,'wav',0,0),(2,1,'antigo',1,0,'y',1,'Mantido',1,'wav',0,0);
            INSERT INTO playlists(id,name,created_at,updated_at) VALUES(1,'P',0,0);
            INSERT INTO playlist_tracks VALUES(15,1,0,2,10);
            INSERT INTO desktop_queue VALUES(1,0,0,1,NULL,NULL),(2,1,0,2,15,NULL),(3,2,0,99,NULL,NULL);
            INSERT INTO desktop_session VALUES(1,1,123,0.7,'all',NULL,1);
            INSERT INTO desktop_history VALUES(1,1);
            INSERT INTO playback_queue VALUES(0,2,0);
            CREATE TRIGGER inject BEFORE INSERT ON schema_migrations WHEN NEW.version=11 BEGIN SELECT raise(ABORT,'teste'); END;").unwrap();
        conn.execute(
            "UPDATE tracks SET path=?1 WHERE id=2",
            [wav.to_string_lossy()],
        )
        .unwrap();
        assert!(run_migrations(&mut conn).is_err());
        assert_eq!(
            conn.query_row("SELECT count(*) FROM desktop_queue", [], |r| r
                .get::<_, usize>(0))
                .unwrap(),
            3
        );
        conn.execute_batch("DROP TRIGGER inject").unwrap();
        run_migrations(&mut conn).unwrap();
        run_migrations(&mut conn).unwrap();
        for (sql, n) in [
            ("SELECT count(*) FROM pending_desktop", 2),
            ("SELECT count(*) FROM pending_history", 1),
            ("SELECT count(*) FROM desktop_history", 0),
            ("SELECT last_id FROM track_sequence", 99),
            ("SELECT track_id FROM playback_queue", 2),
            ("SELECT count(*) FROM pragma_foreign_key_check", 0),
        ] {
            assert_eq!(conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap(), n);
        }
        let (q, state) = crate::queue::active::ActiveQueue::restore(crate::db::Database { conn })
            .unwrap()
            .unwrap();
        assert_eq!(state.seek_ms, 0);
        assert_eq!(q.current().unwrap().current().unwrap().id, 2);
    }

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

#[cfg(test)]
mod recovery;
