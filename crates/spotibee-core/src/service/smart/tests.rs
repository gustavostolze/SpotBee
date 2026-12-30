use super::*;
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
