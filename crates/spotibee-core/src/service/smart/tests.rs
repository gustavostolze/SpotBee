use super::*;
use crate::CoverEdit;
fn catalog() -> Result<LibraryService> {
    let lib = LibraryService::open_in_memory(PathBuf::new())?;
    lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
    INSERT INTO artists VALUES(1,'José',NULL,'jose'),(2,'Lia',NULL,'lia'),(3,'Compositor',NULL,'comp'),(4,'Banda',NULL,'banda');
    INSERT INTO albums VALUES(1,'Álbum',NULL,'album',4,2001,NULL,1,NULL);
    INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,primary_artist_id,album_id,duration_ms,codec,added_at,updated_at,rating)
    VALUES(1,1,'a',1,1,'a',1,'Ás%_''',1,1,1000,'wav',1,1,0),
    (2,1,'b',1,1,'b',1,'Asdf',NULL,NULL,1000,'wav',1,1,NULL),
    (3,1,'c',1,1,'c',1,'Legada',NULL,NULL,1000,'wav',1,1,89);
    INSERT INTO track_artists VALUES(1,2,'featuring',1),(1,3,'composer',2);
    INSERT INTO genres VALUES(1,'Rock','rock'),(2,'Blues','blues');
    INSERT INTO track_genres VALUES(1,1,0),(1,2,1);
    INSERT INTO track_extra_tags VALUES(1,'bpm','142.5'),(2,'bpm','140 bpm');
    INSERT INTO favorites VALUES(1,1);")?;
    Ok(lib)
}

#[test]
fn regras_por_faixa_preservam_desconhecidos_e_multiplos_creditos() -> Result<()> {
    let lib = catalog()?;
    for (test, expected) in [
        (r#"{"text":["artist",{"eq":"JOSE"}]}"#, [true, false, false]),
        (
            r#"{"text":["artist",{"starts_with":"li"}]}"#,
            [true, false, false],
        ),
        (r#"{"text":["artist",{"eq":"Compositor"}]}"#, [false; 3]),
        (
            r#"{"text":["album_artist",{"eq":"Banda"}]}"#,
            [true, false, false],
        ),
        (
            r#"{"text":["title",{"contains":"as%_'"}]}"#,
            [true, false, false],
        ),
        (
            r#"{"not":{"text":["genre",{"contains":"Rock"}]}}"#,
            [false; 3],
        ),
        (r#"{"text":["genre","absent"]}"#, [false, true, true]),
        (
            r#"{"not":{"number":["bpm",{"lt":130}]}}"#,
            [true, false, false],
        ),
        (
            r#"{"not":{"number":["rating",{"ge":4.5}]}}"#,
            [true, false, true],
        ),
        (r#""unrated""#, [false, true, false]),
        (r#"{"number":["rating",{"eq":0}]}"#, [true, false, false]),
        (
            r#"{"not":{"all":[{"favorite":true},{"number":["year",{"eq":2000}]}]}}"#,
            [false, true, true],
        ),
        (
            r#"{"any":[{"favorite":true},{"number":["year",{"eq":2000}]}]}"#,
            [true, false, false],
        ),
    ] {
        let def = SmartRule::parse(&format!(r#"{{"version":1,"rule":{test}}}"#))?;
        for (id, want) in (1..).zip(expected) {
            assert_eq!(lib.matches_smart(&def, id, 0)?, want, "{test} faixa {id}");
        }
    }
    Ok(())
}

fn scale() -> Result<LibraryService> {
    let lib = catalog()?;
    let t = std::time::Instant::now();
    lib.db.conn().execute_batch("BEGIN;
    WITH RECURSIVE n(i) AS (VALUES(4) UNION ALL SELECT i+1 FROM n WHERE i<100000)
    INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,primary_artist_id,album_id,duration_ms,codec,added_at,updated_at,rating)
    SELECT i,1,i,1,1,i,1,printf('Grupo %06d',i/5),1,1,3000,'wav',1,1,i%11*10 FROM n;
    INSERT INTO track_artists SELECT id,2,'featuring',1 FROM tracks WHERE id>=4;
    INSERT INTO track_genres SELECT id,1,0 FROM tracks WHERE id>=4;
    INSERT INTO track_genres SELECT id,2,1 FROM tracks WHERE id>=4;
    INSERT INTO track_extra_tags SELECT id,'bpm','142.5' FROM tracks WHERE id>=4; COMMIT;")?;
    eprintln!(
        "elapsed escrita 100 mil com créditos, gêneros e BPM {:?}",
        t.elapsed()
    );
    Ok(lib)
}

#[test]
fn escala_inteligente() -> Result<()> {
    let lib = scale()?;
    let t = std::time::Instant::now();
    let (n, rows) = browse::page(lib.db.conn(), &Collection::LocalTracks, "", 100, 99900)?;
    assert_eq!((n, rows.len()), (100000, 100));
    eprintln!("elapsed base página local profunda {:?}", t.elapsed());
    let def = SmartRule::parse(
        r#"{"version":1,"rule":{"all":[{"text":["artist",{"eq":"lia"}]},{"text":["genre",{"contains":"rock"}]},{"number":["bpm",{"between":[130,165]}]}]}}"#,
    )?;
    let mut q = Query::selection(&def.0, 0);
    q.sql.insert_str(0, "EXPLAIN QUERY PLAN ");
    let mut stmt = lib.db.conn().prepare(&q.sql)?;
    for row in stmt.query_map(params_from_iter(q.values), |r| r.get::<_, String>(3))? {
        eprintln!("plano {}", row?);
    }
    let t = std::time::Instant::now();
    let view = lib.evaluate_smart(&def, 0)?;
    assert_eq!(view.total, 99998);
    let evaluation = t.elapsed();
    let t = std::time::Instant::now();
    let (_, first) = lib.smart_page(&view, "", None, 100, 0)?;
    let first_time = t.elapsed();
    let t = std::time::Instant::now();
    let (_, last) = lib.smart_page(&view, "", None, 100, view.total - 100)?;
    assert_eq!(first[0].track.id, 4);
    assert_eq!(last[99].track.id, 1);
    eprintln!(
        "elapsed avaliação {evaluation:?} inicial {first_time:?} profunda {:?}",
        t.elapsed()
    );
    let mut latencies = Vec::new();
    for offset in (0..view.total).step_by(512) {
        let t = std::time::Instant::now();
        let (n, page) = lib.smart_page(&view, "", None, 512, offset)?;
        latencies.push(t.elapsed());
        assert_eq!(n, view.total);
        for (i, row) in page.iter().enumerate() {
            let pos = i + offset;
            assert_eq!(
                row.track.id,
                if pos + 1 == view.total {
                    1
                } else {
                    pos as i64 + 4
                }
            );
        }
    }
    latencies.sort();
    eprintln!(
        "elapsed {} páginas de 512 p95 {:?}",
        latencies.len(),
        latencies[latencies.len() * 95 / 100]
    );
    Ok(())
}

#[test]
fn avaliacao_fixa_instante_limita_antes_do_filtro_e_expira() -> Result<()> {
    let lib = catalog()?;
    let day = 86400;
    let now = 100 * day;
    lib.db.conn().execute_batch(
        "UPDATE tracks SET last_played_at=CASE id WHEN 1 THEN 864000 WHEN 2 THEN 777600 END;
         UPDATE tracks SET added_at=8640001 WHERE id=3;",
    )?;
    let def = SmartRule::parse(
        r#"{"version":1,"rule":{"any":["never_played",{"time":["last_played",{"older_days":90}]}]},"order":"last_played","never_first":true}"#,
    )?;
    let view = lib.evaluate_smart(&def, now)?;
    assert_eq!(view.expires, Some(now + 1));
    assert_eq!(view.total, 2);
    let (_, page) = lib.smart_page(&view, "", None, 9, 0)?;
    assert_eq!(page.iter().map(|t| t.track.id).collect::<Vec<_>>(), [3, 2]);
    let view = lib.evaluate_smart(&def, now + 1)?;
    assert_eq!(view.total, 3);
    let rule = SmartRule::parse(r#"{"version":1,"rule":{"time":["added",{"last_days":30}]}}"#)?;
    let future = lib.evaluate_smart(&rule, now)?;
    assert_eq!((future.total, future.expires), (0, Some(now + 1)));
    assert_eq!(lib.evaluate_smart(&rule, now + 1)?.total, 1);
    let limited =
        SmartRule::parse(r#"{"version":1,"rule":"available","order":"rating","limit":2}"#)?;
    let view = lib.evaluate_smart(&limited, now)?;
    assert_eq!(lib.smart_page(&view, "asdf", None, 7, 0)?.0, 0);
    let (n, items) = lib.smart_page(
        &view,
        "",
        Some(TrackOrder {
            key: SortKey::Rating,
            descending: true,
        }),
        1,
        0,
    )?;
    assert_eq!((n, items[0].track.id), (2, 3));
    let (n, items) = lib.smart_page(&view, "", None, 5, 50)?;
    assert_eq!((n, items.len()), (2, 0));
    lib.db
        .conn()
        .execute("UPDATE track_extra_tags SET tag_val='150'", [])?;
    assert!(lib.smart_page(&view, "", None, 5, 0).is_err());
    Ok(())
}

#[test]
fn avaliacao_invalida_apos_outra_conexao() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = AppConfig::from_base_dir(dir.path());
    let first = LibraryService::open(&cfg)?;
    let other = LibraryService::open(&cfg)?;
    let rule = SmartRule::parse(r#"{"version":1,"rule":"available"}"#)?;
    let view = first.evaluate_smart(&rule, 0)?;
    other.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
        INSERT INTO tracks(root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
        VALUES(1,'a',1,1,'a',1,'abc',1000,'wav',1,1);")?;
    assert!(first.smart_page(&view, "", None, 1, 0).is_err());
    assert_eq!(first.evaluate_smart(&rule, 1)?.total, 1);
    Ok(())
}

#[test]
fn inteligente_preserva_copia_comum_e_recusa_membros() -> Result<()> {
    let lib = catalog()?;
    lib.db
        .conn()
        .execute_batch("UPDATE tracks SET rating=90 WHERE id<3")?;
    let rule = SmartRule::parse(r#"{"version":1,"rule":{"number":["rating",{"ge":4.5}]}}"#)?;
    let preview = lib.evaluate_smart(&rule, 0)?;
    assert_eq!(preview.total, 2);
    assert!(lib.list_playlists()?.is_empty());
    let a = lib.create_smart("Top", Some("Minhas"), &rule)?;
    let key = a.key;
    assert!(lib.add_track_to_playlist("Top", 1).is_err());
    assert!(lib.move_playlist_occurrence(key.id, 1, 2, false).is_err());
    assert!(lib.remove_playlist_occurrence(key.id, 1).is_err());
    let db = lib.db.conn();
    db.execute_batch("CREATE TRIGGER falha BEFORE INSERT ON playlist_tracks WHEN NEW.position=1 BEGIN SELECT RAISE(ABORT,'disco cheio'); END;")?;
    assert!(lib.freeze_smart(key, "Cópia").is_err());
    assert_eq!(lib.list_playlists()?.len(), 1);
    db.execute_batch("DROP TRIGGER falha")?;
    let id = lib.freeze_smart(key, "Cópia")?;
    assert_eq!(lib.playlist_occurrences(id, 10, 0)?.len(), 2);
    db.execute_batch("UPDATE tracks SET rating=80 WHERE id=2")?;
    assert_eq!(lib.evaluate_smart(&rule, 0)?.total, 1);
    assert_eq!(lib.get_playlist_page("Cópia", 10, 0)?.len(), 2);
    let copy = lib.duplicate_smart(key, "Outra")?;
    let edited = lib.rename_smart(key, "Nova")?;
    assert_ne!(key, edited.key);
    assert!(lib.edit_smart(key, &rule).is_err());
    let edited = lib.edit_smart(
        edited.key,
        &SmartRule::parse(r#"{"version":1,"rule":"available"}"#)?,
    )?;
    assert_eq!(edited.description.as_deref(), Some("Minhas"));
    assert_eq!(lib.smart_playlist(copy.key.id)?.rule, rule);
    lib.delete_smart(edited.key)?;
    assert!(lib.smart_playlist(key.id).is_err());
    assert!(lib.get_track_summary(2)?.is_some());
    Ok(())
}

#[test]
fn inteligente_legada_conflitante_ou_futura_fica_intacta() -> Result<()> {
    let lib = catalog()?;
    let db = lib.db.conn();
    db.execute_batch("INSERT INTO playlists(id,name,is_smart,smart_query,created_at,updated_at)
        VALUES(1,'Futura',1,'{\"version\":2}',1,1),(2,'Conflito',0,NULL,1,1);
        INSERT INTO playlist_tracks VALUES(1,2,0,1,1);
        UPDATE playlists SET is_smart=1,smart_query='{\"version\":1,\"rule\":\"available\"}' WHERE id=2;")?;
    for id in 1..=2 {
        assert!(lib.smart_playlist(id).is_err());
        assert!(
            lib.edit_playlist(id, "Mudar", "", &CoverEdit::Keep)
                .is_err()
        );
        assert!(lib.remove_playlist_occurrence(id, 1).is_err());
    }
    assert_eq!(
        db.query_row("SELECT count(*) FROM playlist_tracks", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn inteligente_recusa_destino_de_lote_e_revisao_de_outra_conexao() -> Result<()> {
    use crate::{Batch, BatchAction, Destination, Duplicates, Selection};
    let rule = SmartRule::parse(r#"{"version":1,"rule":"available"}"#)?;
    let lib = catalog()?;
    let p = lib.create_smart("Origem", None, &rule)?;
    let batch = Batch {
        source: Collection::LocalTracks,
        query: String::new(),
        selection: Selection::new(3, 0..3),
    };
    lib.freeze_batch(&batch, lib.view_revision()?)?;
    let error = lib
        .apply_batch(
            &batch,
            BatchAction::Append(Destination::Existing(p.key.id), Duplicates::All),
        )
        .err();
    assert!(error.is_some_and(|e| e.to_string().contains("congele")));
    let dir = tempfile::tempdir()?;
    let config = AppConfig::from_base_dir(dir.path());
    let a = LibraryService::open(&config)?;
    let b = LibraryService::open(&config)?;
    let p = a.create_smart("Origem", None, &rule)?;
    let changed = b.rename_smart(p.key, "Alterada")?;
    assert!(a.delete_smart(p.key).is_err());
    assert_eq!(a.smart_playlist(p.key.id)?.key, changed.key);
    b.delete_smart(changed.key)?;
    let new = a.create_smart("Nova", None, &rule)?;
    assert_ne!(new.key.revision, changed.key.revision);
    assert!(b.rename_smart(changed.key, "Antiga").is_err());
    Ok(())
}

#[test]
fn inteligente_fila_desktop_e_cli_conservam_ordem_e_retomada() -> Result<()> {
    use crate::{QueueSource, queue::active::ActiveQueue};
    let dir = tempfile::tempdir()?;
    let config = AppConfig::from_base_dir(dir.path());
    let lib = LibraryService::open(&config)?;
    let db = lib.db.conn();
    db.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<57)
        INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
        SELECT i,1,i,1,1,'a',1,printf('A%02d',i),1000,'wav',1,1 FROM n;")?;
    let wav = dir.path().join("a.wav");
    crate::audio::decoder::tests::write_wav(&wav, 48000, 1.);
    db.execute(
        "UPDATE tracks SET path=?1 WHERE id=1",
        [wav.to_string_lossy()],
    )?;
    let def = SmartRule::parse(r#"{"version":1,"rule":"never_played"}"#)?;
    let key = lib.create_smart("Novas", None, &def)?.key;
    let source = Collection::Playlist(key.id);
    assert_eq!(lib.collection_page(&source, "", 10, 0)?.0, 57);
    let mut q = ActiveQueue::capture(Database::open(config.db_path())?, &source, Some(""), 0, 1)?;
    let cli = LibraryService::open(&config)?.capture_queue(QueueSource::Playlist("Novas"))?;
    assert_eq!(cli.count, 57);
    lib.record_track_played(1)?;
    assert_eq!(lib.collection_page(&source, "", 10, 0)?.0, 56);
    assert_eq!(cli.page(2, 0)?[1].id, 2);
    assert_eq!(q.page(0)?[0].track.id, 1);
    assert_eq!(q.page(0)?[1].track.id, 2);
    q.insert_collection(&source, "A57", None, true)?;
    q.insert_collection(&source, "A56", None, true)?;
    q.insert_collection(&source, "A02", None, false)?;
    lib.delete_smart(key)?;
    let page = q.page(0)?;
    assert_eq!(page.len(), 60);
    assert_eq!(page.last().map(|o| o.track.id), Some(2));
    assert_eq!(
        page.iter().take(4).map(|o| o.track.id).collect::<Vec<_>>(),
        [1, 57, 56, 2]
    );
    let state = PlaybackState {
        current_position: Some(0),
        seek_ms: 231,
        ..Default::default()
    };
    q.save(&state, Some(page[0].id))?;
    cli.confirm(&state)?;
    let (restored, state) = ActiveQueue::restore(Database::open(config.db_path())?)?
        .ok_or_else(|| SpotibeeError::Queue("sem sessão".into()))?;
    assert_eq!(state.seek_ms, 231);
    assert_eq!(restored.page(0)?[1].track.id, 57);
    assert_eq!(lib.capture_queue(QueueSource::Resume)?.page(2, 0)?[1].id, 2);
    Ok(())
}

#[test]
fn inteligente_mosaico_total_filtro_e_favoritas() -> Result<()> {
    let lib = catalog()?;
    lib.db.conn().execute_batch("INSERT INTO artwork VALUES(1,'a','image/png',1,1,1,'a.png',0),(2,'b','image/png',1,1,1,'b.png',0);
        UPDATE tracks SET artwork_id=CASE id WHEN 1 THEN 1 ELSE 2 END;INSERT INTO favorites VALUES(2,1),(3,1);")?;
    let rule = SmartRule::parse(r#"{"version":1,"rule":{"favorite":true}}"#)?;
    let id = lib.create_smart("Curtidas", None, &rule)?.key.id;
    let source = Collection::Playlist(id);
    assert_eq!(lib.collection_page(&source, "legada", 10, 0)?.0, 1);
    assert_eq!(
        lib.playlist_covers(id)?,
        [PathBuf::from("b.png"), PathBuf::from("a.png")]
    );
    assert_eq!(lib.playlist_by_id(id)?.map(|p| p.track_count), Some(3));
    let batch = crate::Batch {
        source: source.clone(),
        query: String::new(),
        selection: crate::Selection::new(3, 0..1),
    };
    lib.freeze_batch(&batch, lib.view_revision()?)?;
    lib.db
        .conn()
        .execute("DELETE FROM favorites WHERE track_id=2", [])?;
    assert_eq!(lib.collection_page(&source, "", 10, 0)?.0, 2);
    assert!(
        lib.apply_batch(&batch, crate::BatchAction::Favorite)
            .is_err()
    );
    assert_eq!(lib.collection_page(&source, "", 10, 0)?.0, 2);
    lib.db
        .conn()
        .execute("UPDATE playlists SET artwork_id=1 WHERE id=?1", [id])?;
    assert_eq!(lib.playlist_covers(id)?, [PathBuf::from("a.png")]);
    Ok(())
}

#[test]
fn inteligente_primeira_abertura_invalida_preserva_sessao() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = AppConfig::from_base_dir(dir.path());
    let mut lib = LibraryService::open(&config)?;
    lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
    INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
    VALUES(1,1,'primeira',1,1,'a',1,'A',1000,'wav',1,1),(2,1,'segunda',1,1,'b',1,'B',1000,'wav',1,1);
    INSERT INTO desktop_queue VALUES(21,0,0,2,NULL,0);
    INSERT INTO desktop_session VALUES(1,21,456,0.4,'off',NULL,0);")?;
    let previous = dir.path().join("anterior.wav");
    crate::audio::decoder::tests::write_wav(&previous, 48000, 1.);
    lib.db.conn().execute(
        "UPDATE tracks SET path=?1 WHERE id=2",
        [previous.to_string_lossy()],
    )?;
    let broken = dir.path().join("broken.wav");
    std::fs::write(&broken, b"erro de abertura")?;
    lib.db.conn().execute(
        "UPDATE tracks SET path=?1 WHERE id=1",
        [broken.to_string_lossy()],
    )?;
    let def = SmartRule::parse(r#"{"version":1,"rule":"available"}"#)?;
    let key = lib.create_smart("Falha", None, &def)?.key;
    lib.save_playback_session(
        &[2],
        &PlaybackState {
            current_position: Some(0),
            seek_ms: 123,
            ..Default::default()
        },
    )?;
    assert!(
        LibraryService::open(&config)?
            .capture_queue(crate::QueueSource::Playlist("Falha"))
            .is_err()
    );
    assert_eq!(lib.load_playback_state()?.seek_ms, 123);
    let player = crate::PlayerController::new(0.)?;
    player.restore_desktop(config.clone())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while player.snapshot().current_track.is_none() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let first = lib
        .get_track_summary(1)?
        .ok_or_else(|| SpotibeeError::NotFound("A".into()))?;
    player.play_catalog(
        config,
        Collection::Playlist(key.id),
        String::new(),
        first,
        0,
        2,
    )?;
    while !matches!(player.try_recv_event()?, Some(crate::PlayerEvent::Error(_))) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert_eq!(player.snapshot().current_track.map(|t| t.id), Some(2));
    assert_eq!(player.snapshot().status, crate::PlaybackStatus::Paused);
    Ok(())
}

#[test]
fn lote_filtrado_preserva_3427_de_cem_mil() -> Result<()> {
    let lib = scale()?;
    lib.db
        .conn()
        .execute("UPDATE tracks SET codec='flac' WHERE id<=3427", [])?;
    let source = Collection::LocalTracks.filtered(crate::Facets {
        formats: vec!["FLAC".into()],
        ..Default::default()
    });
    let (count, rows) = lib.collection_page(&source, "", 100, 3400)?;
    assert_eq!((count, rows.len()), (3427, 27));
    let batch = crate::Batch {
        source,
        query: String::new(),
        selection: crate::Selection::new(3427, 0..3427),
    };
    lib.freeze_batch(&batch, lib.view_revision()?)?;
    lib.apply_batch(&batch, crate::BatchAction::Favorite)?;
    let n: usize = lib.db.conn().query_row(
        "SELECT count(*) FROM favorites WHERE track_id<=3427",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(n, 3427);
    Ok(())
}

#[test]
fn sem_avaliacao_difere_de_nota_zero() -> Result<()> {
    let lib = catalog()?;
    for (rating, id) in [
        (crate::RatingFilter::Unrated, 2),
        (crate::RatingFilter::Exact(0), 1),
    ] {
        let source = Collection::LocalTracks.filtered(crate::Facets {
            rating,
            ..Default::default()
        });
        let (count, rows) = lib.collection_page(&source, "", 10, 0)?;
        assert_eq!(count, 1);
        assert_eq!(rows[0].track.id, id);
    }
    Ok(())
}
