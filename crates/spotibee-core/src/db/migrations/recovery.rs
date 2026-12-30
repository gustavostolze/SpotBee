use super::*;
use crate::db::Database;

fn logical_checks(conn: &Connection) -> Result<()> {
    assert_eq!(
        conn.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    assert!(!conn.prepare("PRAGMA foreign_key_check")?.exists([])?);
    Ok(())
}

#[test]
fn futuro_ou_historico_incoerente_recusado_antes_do_wal() -> Result<()> {
    for statement in [
        "INSERT INTO schema_migrations VALUES(999,0)",
        "DELETE FROM schema_migrations WHERE version=12",
        "INSERT INTO schema_migrations VALUES(-1,0)",
        "PRAGMA user_version=999",
        "DROP TABLE schema_migrations",
        "DELETE FROM schema_migrations WHERE version=22",
        "DROP TABLE watched_roots",
    ] {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("library.db");
        let mut c = Connection::open(&path)?;
        run_migrations(&mut c)?;
        c.execute_batch(statement)?;
        drop(c);
        let before = std::fs::read(&path)?;
        assert!(
            matches!(Database::open(&path), Err(SpotibeeError::Migration { .. })),
            "{statement}"
        );
        assert_eq!(before, std::fs::read(&path)?);
        assert_eq!(temp.path().read_dir()?.count(), 1);
    }
    Ok(())
}

#[test]
fn interrompe_cada_versao_e_reabre_duas_vezes() -> Result<()> {
    for broken in &MIGRATIONS[10..] {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("concorrência.db");
        let mut c = Connection::open(&path)?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;
            CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL);
            CREATE TABLE faults(at_version INTEGER);
            CREATE TRIGGER inject BEFORE INSERT ON schema_migrations
            WHEN NEW.version IN (SELECT at_version FROM faults) BEGIN SELECT raise(ABORT,'interrompida'); END;")?;
        c.execute("INSERT INTO faults VALUES(?1)", [broken.version])?;
        assert!(run_migrations(&mut c).is_err());
        let count = |db: &Connection| {
            db.query_row("SELECT count(*) FROM schema_migrations", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        assert_eq!(count(&c)?, broken.version - 1);
        logical_checks(&c)?;
        c.execute_batch("DROP TRIGGER inject;DROP TABLE faults;")?;
        let reader = Connection::open(&path)?;
        reader.execute_batch("BEGIN")?;
        assert_eq!(count(&reader)?, broken.version - 1);
        drop(c);
        let first = Database::open(&path)?;
        let second = Database::open(&path)?;
        assert_eq!(count(&reader)?, broken.version - 1);
        reader.execute_batch("COMMIT")?;
        for db in [&reader, first.conn(), second.conn()] {
            assert_eq!(count(db)?, MIGRATIONS.len() as i64);
            logical_checks(db)?;
        }
    }
    Ok(())
}

#[test]
fn disco_cheio_reverte_transacao_e_permite_repetir() -> Result<()> {
    let db = Database::open_in_memory()?;
    let c = db.conn();
    let pages = c.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))?;
    c.pragma_update(None, "max_page_count", pages)?;
    let result = c.unchecked_transaction()?.execute_batch(
        "
        INSERT INTO playlists(name,created_at,updated_at) VALUES('pendente',1,1);
        CREATE TABLE carga(value TEXT);INSERT INTO carga VALUES(hex(zeroblob(1048576)));",
    );
    assert_eq!(
        result.err().and_then(|e| e.sqlite_error_code()),
        Some(rusqlite::ErrorCode::DiskFull)
    );
    assert!(c.is_autocommit());
    assert!(!c.prepare("SELECT 1 FROM playlists")?.exists([])?);
    c.pragma_update(None, "max_page_count", pages + 100)?;
    c.execute(
        "INSERT INTO playlists(name,created_at,updated_at) VALUES('depois',1,1)",
        [],
    )?;
    logical_checks(c)
}

#[test]
fn v10_confronta_campos_vinculos_fts_e_sessoes() -> Result<()> {
    use rusqlite::types::Value;
    let mut c = Connection::open_in_memory()?;
    c.execute_batch("PRAGMA foreign_keys=ON;CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER);")?;
    for migration in &MIGRATIONS[..10] {
        c.execute_batch(migration.sql)?;
        c.execute(
            "INSERT INTO schema_migrations VALUES(?1,1)",
            [migration.version],
        )?;
    }
    c.execute_batch("INSERT INTO library_roots VALUES(5,'/raiz',10,11);
    INSERT INTO artwork VALUES(7,'hash','image/png',1,1,70,'cache.png',12);
    INSERT INTO artists VALUES(8,'Cantora',NULL,'cantora');
    INSERT INTO albums VALUES(9,'Álbum',NULL,'album',8,2020,NULL,1,7);
    INSERT INTO genres VALUES(4,'Jazz','jazz');
    INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,album_id,primary_artist_id,
        duration_ms,sample_rate,channels,bit_depth,bitrate_kbps,codec,replaygain_track_db,replaygain_track_peak,rating,play_count,last_played_at,added_at,updated_at)
        VALUES(1,5,'/raiz/a.wav',10,1,'x',5,'Água',9,8,5000,48000,2,16,1536,'wav',-4,1.1,0,3,14,12,13),
        (2,5,'/raiz/b.flac',20,2,'y',5,'Lua',9,8,7000,44100,2,24,900,'flac',1,0.75,73,5,17,15,16);
    INSERT INTO tracks_fts(rowid,title,album,artists,genres,path) SELECT id,title,'Álbum','Cantora','Jazz',path FROM tracks;
    INSERT INTO track_artists VALUES(1,8,'artist',0);
    INSERT INTO track_genres VALUES(1,4,0);
    INSERT INTO track_extra_tags VALUES(1,'bpm','121');
    INSERT INTO favorites VALUES(1,18);
    INSERT INTO playlists VALUES(3,'P','D',0,NULL,19,20,7);
    INSERT INTO playlist_tracks VALUES(51,3,0,1,21),(52,3,1,2,22),(53,3,2,1,23);
    INSERT INTO playlist_views VALUES(3,2,1);
    INSERT INTO home_shortcuts VALUES(5,'playlist',3,'',1,23);
    INSERT INTO desktop_queue VALUES(61,0,0,1,51,0),(62,1,0,2,52,1),(63,2,0,1,53,2);
    INSERT INTO desktop_session VALUES(1,62,1700,0.7,'all',44,1);
    INSERT INTO desktop_history VALUES(1,61);
    INSERT INTO playback_queue VALUES(0,2,22),(1,1,21);
    INSERT OR REPLACE INTO playback_state VALUES(1,1,3500,0.4,'one',0,25);")?;
    let snapshot = |c: &Connection| -> Result<Vec<Vec<Value>>> {
        let mut state = Vec::new();
        for sql in [
            "SELECT * FROM library_roots",
            "SELECT * FROM artwork",
            "SELECT * FROM artists",
            "SELECT * FROM albums",
            "SELECT * FROM genres",
            "SELECT id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,album_id,primary_artist_id,duration_ms,sample_rate,channels,bit_depth,bitrate_kbps,codec,replaygain_track_db,replaygain_track_peak,rating,play_count,last_played_at,added_at,updated_at FROM tracks ORDER BY id",
            "SELECT * FROM track_artists",
            "SELECT * FROM track_genres",
            "SELECT * FROM track_extra_tags",
            "SELECT * FROM favorites",
            "SELECT * FROM playlists",
            "SELECT * FROM playlist_tracks ORDER BY id",
            "SELECT * FROM playlist_views",
            "SELECT * FROM home_shortcuts ORDER BY id",
            "SELECT * FROM desktop_queue ORDER BY id",
            "SELECT * FROM desktop_session",
            "SELECT * FROM desktop_history",
            "SELECT * FROM playback_queue ORDER BY position",
            "SELECT * FROM playback_state",
            "SELECT rowid,* FROM tracks_fts ORDER BY rowid",
        ] {
            let mut stmt = c.prepare(sql)?;
            let n = stmt.column_count();
            for row in stmt.query_map([], |r| {
                (0..n)
                    .map(|i| r.get::<_, Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })? {
                state.push(row?);
            }
        }
        Ok(state)
    };
    let before = snapshot(&c)?;
    for _ in 0..3 {
        run_migrations(&mut c)?;
        assert_eq!(snapshot(&c)?, before);
        assert_eq!(
            c.query_row(
                "SELECT rowid FROM tracks_fts WHERE tracks_fts MATCH 'agua'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        assert!(
            !c.prepare("SELECT * FROM tracks ORDER BY id LIMIT 10 OFFSET 2")?
                .exists([])?
        );
        logical_checks(&c)?;
    }
    Ok(())
}
