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
