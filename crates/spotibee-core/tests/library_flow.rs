#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::f32::consts::PI;
use std::fs;
use std::path::Path;

use spotibee_core::{
    AppConfig, LibraryService, ListTracksFilter, PlaybackState, RepeatMode, ScanOptions,
};
use tempfile::tempdir;

fn write_wav(path: &Path, sample_rate: u32, freq_hz: f32, duration_secs: f32) {
    let channels: u16 = 2;
    let bits: u16 = 16;
    let frames = (sample_rate as f32 * duration_secs) as u32;
    let data_size = frames * u32::from(channels) * 2;
    let mut bytes = Vec::with_capacity((44 + data_size) as usize);

    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_size.to_le_bytes());

    for i in 0..frames {
        let s = (2.0 * PI * freq_hz * (i as f32 / sample_rate as f32)).sin();
        let v = (s * i16::MAX as f32 * 0.2) as i16;
        bytes.extend_from_slice(&v.to_le_bytes());
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

#[test]
fn fluxo_completo_library_service_scan_busca_playlists_e_fila() {
    let tmp = tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let music_dir = tmp.path().join("music");
    let album_dir = music_dir.join("AlbumDemo");
    fs::create_dir_all(&album_dir).unwrap();

    // Capa externa compartilhada por todas as faixas da pasta.
    fs::write(album_dir.join("cover.png"), png(3)).unwrap();
    let song1 = album_dir.join("01 - Horizonte.wav");
    let song2 = album_dir.join("02 - Nebulosa.wav");
    write_wav(&song1, 44_100, 440.0, 0.2);
    write_wav(&song2, 48_000, 660.0, 0.2);

    let config = AppConfig::from_base_dir(&data_dir);
    let mut service = LibraryService::open(&config).unwrap();

    let r1 = service
        .scan_directory(&music_dir, ScanOptions::default(), |_| {})
        .unwrap();
    assert_eq!(r1.added, 2);
    assert_eq!(r1.failed, 0);
    let mut scanned = 0;
    let repeated = service
        .scan_directory(&music_dir, ScanOptions::default(), |progress| {
            scanned = progress.scanned_files;
        })
        .unwrap();
    assert_eq!((scanned, repeated.added, repeated.unchanged), (2, 0, 2));

    // Listagem paginada e busca instantânea via FTS5.
    let all = service
        .list_tracks(&ListTracksFilter::with_limit(20, 0))
        .unwrap();
    assert_eq!(all.len(), 2);

    let found = service.search_tracks("nebulosa", 10).unwrap();
    assert_eq!(found.len(), 1);
    let nebulosa_id = found[0].id;

    // Detalhes trazem propriedades de áudio e capa deduplicada em cache de disco.
    let detail = service.get_track_detail(nebulosa_id).unwrap().unwrap();
    assert_eq!(detail.audio.sample_rate, Some(48_000));
    assert_eq!(detail.audio.codec, "wav");
    let cover_path = detail.artwork_cache_path.expect("capa deve estar em cache");
    assert!(cover_path.is_file());

    // Mesma faixa em múltiplas playlists sem duplicar arquivo.
    service.create_playlist("Treino", Some("Energia")).unwrap();
    service.create_playlist("Estudo", None).unwrap();
    service
        .add_track_to_playlist("Treino", nebulosa_id)
        .unwrap();
    service
        .add_track_to_playlist("Estudo", nebulosa_id)
        .unwrap();

    let playlists = service.list_playlists().unwrap();
    assert_eq!(playlists.len(), 2);
    assert_eq!(service.get_playlist_tracks("Treino").unwrap().len(), 1);
    assert_eq!(service.get_playlist_tracks("Estudo").unwrap().len(), 1);

    service
        .add_track_to_playlist("Treino", nebulosa_id)
        .unwrap();
    assert_eq!(
        service.get_playlist_page("Treino", 1, 1).unwrap()[0].id,
        nebulosa_id
    );
    assert!(
        service
            .get_playlist_page("Treino", 1, 2)
            .unwrap()
            .is_empty()
    );

    // Fila e estado de reprodução persistem entre reinicializações do LibraryService.
    let ids: Vec<i64> = all.iter().map(|t| t.id).collect();
    service.replace_queue(&ids).unwrap();
    service
        .save_playback_state(&PlaybackState {
            current_position: Some(1),
            seek_ms: 150,
            volume: 0.8,
            repeat_mode: RepeatMode::All,
            shuffle: false,
        })
        .unwrap();

    drop(service);

    let reopened = LibraryService::open(&config).unwrap();
    assert_eq!(reopened.count_tracks("").unwrap(), 2);
    let found = reopened.track_page("nebu", 1, 0).unwrap();
    assert_eq!(found[0].track.id, nebulosa_id);
    assert_eq!(found[0].artwork_cache_path.as_ref(), Some(&cover_path));
    assert_eq!(reopened.load_queue().unwrap().len(), 2);
    let page = reopened.load_queue_page(1, 1).unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].position, 1);
    assert_eq!(page[0].track.id, ids[1]);
    let state = reopened.load_playback_state().unwrap();
    assert_eq!(state.current_position, Some(1));
    assert_eq!(state.seek_ms, 150);
    assert_eq!(state.repeat_mode, RepeatMode::All);
}

#[test]
fn ranking_paginado_preserva_ordem_e_invalida_apos_scan_externo() {
    let tmp = tempdir().unwrap();
    let config = AppConfig::from_base_dir(tmp.path().join("db"));
    let folder = tmp.path().join("music");
    fs::create_dir(&folder).unwrap();
    for (i, name) in ["Teste C", "Teste B", "Teste A"].iter().enumerate() {
        write_wav(
            &folder.join(format!("{name}.wav")),
            44100,
            300. + i as f32 * 50.,
            0.1,
        );
    }
    let mut writer = LibraryService::open(&config).unwrap();
    writer
        .scan_directory(&folder, ScanOptions::default(), |_| {})
        .unwrap();
    let reader = LibraryService::open(&config).unwrap();
    let expected = reader.search_tracks("teste", 10).unwrap();
    assert!(reader.prepare_search("teste").unwrap());
    for (i, track) in expected.iter().enumerate() {
        assert_eq!(&reader.track_page("teste", 1, i).unwrap()[0].track, track);
    }
    fs::rename(folder.join("Teste B.wav"), folder.join("Teste D.wav")).unwrap();
    writer
        .scan_directory(&folder, ScanOptions::default(), |_| {})
        .unwrap();
    assert_eq!(
        reader.track_page("teste", 1, 1).unwrap()[0].track.title,
        "Teste C"
    );
    assert_eq!(
        reader.track_page("teste", 1, 2).unwrap()[0].track.id,
        expected[1].id
    );
}

#[test]
fn prune_nao_reutiliza_id_da_sessao_aberta_em_outra_conexao() {
    use spotibee_core::db::Database;
    let tmp = tempdir().unwrap();
    let config = AppConfig::from_base_dir(tmp.path().join("data"));
    let folder = tmp.path().join("music");
    fs::create_dir(&folder).unwrap();
    let mut scanner = LibraryService::open(&config).unwrap();
    let reader = Database::open(config.db_path()).unwrap();
    let conn = reader.conn();
    let scan = |service: &mut LibraryService| {
        let report = service
            .scan_directory(&folder, ScanOptions { prune: true }, |_| {})
            .unwrap();
        assert_eq!(report.failed, 0);
    };
    let old = folder.join("Old.wav");
    write_wav(&old, 44100, 440., 0.1);
    scan(&mut scanner);
    let id = scanner.search_tracks("Old", 1).unwrap()[0].id;
    conn.execute(
        "INSERT INTO desktop_queue(id,position,manual,track_id) VALUES(1,0,0,?1)",
        [id],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO desktop_session VALUES(1,1,42,0.5,'off',NULL,0)",
        [],
    )
    .unwrap();
    let resolved = || {
        conn.query_row("SELECT max(title) FROM desktop_session s JOIN desktop_queue q ON q.id=s.current_id JOIN tracks t ON t.id=q.track_id", [], |r| r.get::<_, Option<String>>(0)).unwrap()
    };
    assert_eq!(resolved().as_deref(), Some("Old"));
    fs::remove_file(old).unwrap();
    scan(&mut scanner);
    assert_eq!(resolved(), None);
    write_wav(&folder.join("New.wav"), 44100, 880., 0.1);
    scan(&mut scanner);
    assert_eq!(resolved(), None);
    assert!(scanner.search_tracks("New", 1).unwrap()[0].id > id);
}

#[test]
fn copia_ambigua_exige_confirmacao_e_reverte_conflito() {
    use spotibee_core::{Reconciliation as R, db::Database};
    for names in [["B.wav", "C.wav"], ["C.wav", "B.wav"]] {
        let dir = tempdir().unwrap();
        let cfg = AppConfig::from_base_dir(dir.path().join("db"));
        let mut lib = LibraryService::open(&cfg).unwrap();
        let old = dir.path().join("A.wav");
        write_wav(&old, 44100, 440., 2.);
        let scan = |lib: &mut LibraryService| {
            lib.scan_directory(dir.path(), ScanOptions::default(), |_| {})
                .unwrap()
        };
        scan(&mut lib);
        assert_eq!(lib.verify_content(true, || false).unwrap(), 1);
        lib.set_rating(1, Some(80)).unwrap();
        lib.set_favorite(1, true).unwrap();
        lib.create_playlist("Teste", None).unwrap();
        lib.add_track_to_playlist("Teste", 1).unwrap();
        for name in names {
            fs::copy(&old, dir.path().join(name)).unwrap();
        }
        fs::remove_file(&old).unwrap();
        let r = scan(&mut lib);
        assert_eq!((r.added, r.missing, r.moved), (2, 1, 0));
        assert_eq!(lib.move_candidates(1, 0).unwrap(), [2, 3]);
        lib.reconcile_move(1, 3, R::Independent).unwrap();
        lib.reconcile_move(1, 2, R::Defer).unwrap();
        assert_eq!(lib.move_candidates(1, 0).unwrap(), [2]);
        lib.set_rating(2, Some(20)).unwrap();
        lib.add_track_to_playlist("Teste", 2).unwrap();
        assert!(lib.reconcile_move(1, 2, R::Associate).is_err());
        let db = Database::open(cfg.db_path()).unwrap();
        db.conn().execute_batch("CREATE TRIGGER inject BEFORE DELETE ON tracks BEGIN SELECT raise(ABORT,'falha'); END;").unwrap();
        assert!(lib.reconcile_move(1, 2, R::KeepNewRating).is_err());
        assert_eq!(lib.get_track_detail(1).unwrap().unwrap().rating, Some(80));
        assert_eq!(lib.get_track_detail(2).unwrap().unwrap().rating, Some(20));
        db.conn().execute_batch("DROP TRIGGER inject").unwrap();
        lib.reconcile_move(1, 2, R::KeepNewRating).unwrap();
        assert_eq!(lib.get_track_detail(1).unwrap().unwrap().rating, Some(20));
        assert!(lib.is_favorite(1).unwrap());
        assert_eq!(
            lib.get_playlist_tracks("Teste")
                .unwrap()
                .iter()
                .map(|t| t.id)
                .collect::<Vec<_>>(),
            [1, 1]
        );
        assert!(lib.get_track_detail(2).unwrap().is_none());
        assert_eq!(lib.get_track_detail(3).unwrap().unwrap().rating, None);
    }
}

#[test]
fn verificacao_concorrente_preserva_pcm_e_prova_movimentacao() {
    use spotibee_core::audio::{AudioDecoder, DecodeOutcome};
    let dir = tempdir().unwrap();
    let cfg = AppConfig::from_base_dir(dir.path().join("db"));
    let mut lib = LibraryService::open(&cfg).unwrap();
    let old = dir.path().join("A.wav");
    let new = dir.path().join("B.wav");
    write_wav(&old, 44100, 440., 2.);
    let scan = |lib: &mut LibraryService| {
        lib.scan_directory(dir.path(), ScanOptions::default(), |_| {})
            .unwrap()
    };
    scan(&mut lib);
    let decode = || {
        let mut decoder = AudioDecoder::open(&old, 2000).unwrap();
        let mut samples = Vec::new();
        let mut pcm = blake3::Hasher::new();
        let mut count = 0;
        while decoder.decode_next(&mut samples).unwrap() == DecodeOutcome::Samples {
            for value in samples.drain(..) {
                pcm.update(&value.to_le_bytes());
                count += 1;
            }
        }
        (count, pcm.finalize())
    };
    let reference = decode();
    assert_eq!(reference.0, 176400);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            LibraryService::open(&cfg)
                .unwrap()
                .verify_content(false, || false)
                .unwrap()
        });
        assert_eq!(lib.track_page("", 1, 0).unwrap().len(), 1);
        assert_eq!(decode(), reference);
        assert_eq!(worker.join().unwrap(), 1);
    });
    assert_eq!(
        LibraryService::open(&cfg)
            .unwrap()
            .verify_content(true, || false)
            .unwrap(),
        0
    );
    fs::rename(&old, &new).unwrap();
    assert_eq!(scan(&mut lib).moved, 1);
    assert_eq!(lib.get_track_detail(1).unwrap().unwrap().title, "B");
    fs::copy(&new, &old).unwrap();
    assert_eq!(scan(&mut lib).added, 1);
    assert_eq!(lib.count_tracks("").unwrap(), 2);
}

#[test]
fn sem_referencia_antiga_ou_com_tags_novas_mantem_separadas() {
    use std::io::Write;
    for changed in [false, true] {
        let temp = tempdir().unwrap();
        let old = temp.path().join("old.wav");
        let new = temp.path().join("new.wav");
        write_wav(&old, 44100, 440., 1.);
        let mut lib = LibraryService::open_in_memory(temp.path().join("cache")).unwrap();
        lib.scan_directory(temp.path(), ScanOptions::default(), |_| {})
            .unwrap();
        if changed {
            assert_eq!(lib.verify_content(true, || false).unwrap(), 1);
        }
        fs::rename(&old, &new).unwrap();
        if changed {
            let mut f = fs::OpenOptions::new().append(true).open(&new).unwrap();
            f.write_all(b"LIST\x10\x00\x00\x00INFOINAM\x04\x00\x00\x00ABC\x00")
                .unwrap();
        }
        let report = lib
            .scan_directory(temp.path(), ScanOptions::default(), |_| {})
            .unwrap();
        assert_eq!((report.added, report.missing, report.moved), (1, 1, 0));
    }
}

fn png(color: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2, 2, image::Rgb([color, 0, 0]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn r07_recupera_capa_embutida_sem_reimportar() {
    use lofty::{
        config::WriteOptions,
        picture::{MimeType, Picture, PictureType},
        prelude::TagExt,
        tag::{Tag, TagType},
    };
    let temp = tempdir().unwrap();
    let file = temp.path().join("teste.mp3");
    let mut frame = [0u8; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    fs::write(&file, frame.repeat(64)).unwrap();
    let mut tag = Tag::new(TagType::Id3v2);
    let bytes = png(1);
    tag.push_picture(Picture::new_unchecked(
        PictureType::CoverFront,
        Some(MimeType::Png),
        None,
        bytes.clone(),
    ));
    tag.save_to_path(&file, WriteOptions::default()).unwrap();
    fs::write(temp.path().join("cover.png"), png(2)).unwrap();
    let mut lib = LibraryService::open_in_memory(temp.path().join("cache")).unwrap();
    lib.scan_directory(temp.path(), ScanOptions::default(), |_| {})
        .unwrap();
    let cache = lib
        .get_track_detail(1)
        .unwrap()
        .unwrap()
        .artwork_cache_path
        .unwrap();
    assert_eq!(fs::read(&cache).unwrap(), bytes);
    fs::remove_file(&cache).unwrap();
    assert_eq!(
        lib.scan_directory(temp.path(), ScanOptions::default(), |_| {})
            .unwrap()
            .unchanged,
        1
    );
    assert!(!cache.exists());
    assert!(lib.ensure_cover(&cache).unwrap());
    assert_eq!(fs::read(&cache).unwrap(), bytes);
    fs::write(&cache, &bytes[..8]).unwrap();
    assert!(lib.ensure_cover(&cache).unwrap());
    assert_eq!(fs::read(&cache).unwrap(), bytes);
}

#[test]
fn originais_compartilhados_sobrevivem_a_limpeza_e_reparos_concorrentes() {
    use spotibee_core::{CoverEdit, CoverMaintenance::*};
    let tmp = tempdir().unwrap();
    let cfg = AppConfig::from_base_dir(tmp.path());
    let lib = LibraryService::open(&cfg).unwrap();
    let a = lib.create_playlist("A", None).unwrap();
    let b = lib.create_playlist("B", None).unwrap();
    let file = tmp.path().join("importada.png");
    fs::write(&file, png(1)).unwrap();
    for (id, name) in [(a, "A"), (b, "B")] {
        lib.edit_playlist(id, name, "", &CoverEdit::Replace(fs::read(&file).unwrap()))
            .unwrap();
    }
    fs::remove_file(file).unwrap();
    let path = lib.playlist_covers(a).unwrap().remove(0);
    let original = tmp
        .path()
        .join("playlist-originals")
        .join(path.file_stem().unwrap());
    assert_eq!(fs::read(&original).unwrap(), png(1));
    fs::remove_file(&original).unwrap(); // simula capa importada antes da migração
    assert_eq!(lib.maintain_covers(Clear, |_| {}).unwrap().cleared, 1);
    assert_eq!(fs::read(&original).unwrap(), png(1));
    assert!(!path.exists());
    lib.edit_playlist(a, "A", "", &CoverEdit::Replace(png(2)))
        .unwrap();
    assert_eq!(lib.maintain_covers(Verify, |_| {}).unwrap().unavailable, 1);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                assert!(
                    LibraryService::open(&cfg)
                        .unwrap()
                        .ensure_cover(&path)
                        .unwrap()
                )
            });
        }
    });
    assert_eq!(
        fs::read(&lib.playlist_covers(b).unwrap()[0]).unwrap(),
        png(1)
    );
    fs::remove_file(original).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(lib.maintain_covers(Repair, |_| {}).unwrap().unavailable, 1);
}

#[test]
fn repara_externa_apos_reconectar_e_preserva_cache_sem_fonte() {
    use spotibee_core::CoverMaintenance::*;
    let dir = tempdir().unwrap();
    let root = dir.path().join("music");
    let offline = dir.path().join("offline");
    fs::create_dir(&root).unwrap();
    write_wav(&root.join("teste.wav"), 44100, 440., 0.2);
    fs::write(root.join("cover.png"), png(3)).unwrap();
    let mut lib = LibraryService::open_in_memory(dir.path().join("cache")).unwrap();
    lib.scan_directory(&root, ScanOptions::default(), |_| {})
        .unwrap();
    let path = lib
        .get_track_detail(1)
        .unwrap()
        .unwrap()
        .artwork_cache_path
        .unwrap();
    fs::rename(&root, &offline).unwrap();
    assert_eq!(lib.maintain_covers(Clear, |_| {}).unwrap().cleared, 0);
    assert!(path.is_file());
    fs::remove_file(&path).unwrap();
    assert!(!lib.ensure_cover(&path).unwrap());
    fs::rename(&offline, &root).unwrap();
    let mut progress = 0;
    let r = lib
        .maintain_covers(Repair, |r| progress = r.checked)
        .unwrap();
    assert_eq!((r.checked, r.recovered, r.failed, progress), (1, 1, 0, 1));
    assert_eq!(fs::read(path).unwrap(), png(3));
}

#[test]
fn falha_depois_da_publicacao_preserva_original_e_referencia() {
    use spotibee_core::{CoverEdit, db::Database};
    let tmp = tempdir().unwrap();
    let cfg = AppConfig::from_base_dir(tmp.path());
    let lib = LibraryService::open(&cfg).unwrap();
    let id = lib.create_playlist("A", None).unwrap();
    let change = |n| lib.edit_playlist(id, "A", "", &CoverEdit::Replace(png(n)));
    change(1).unwrap();
    let old = lib.playlist_covers(id).unwrap().remove(0);
    let db = Database::open(cfg.db_path()).unwrap();
    db.conn().execute_batch("CREATE TRIGGER fail_cover BEFORE UPDATE ON playlists BEGIN SELECT raise(ABORT,'teste'); END;").unwrap();
    assert!(change(2).is_err());
    assert_eq!(lib.playlist_covers(id).unwrap(), std::slice::from_ref(&old));
    assert_eq!(
        tmp.path()
            .join("playlist-originals")
            .read_dir()
            .unwrap()
            .count(),
        2
    );
    fs::remove_file(&old).unwrap();
    assert!(lib.ensure_cover(&old).unwrap());
    assert_eq!(fs::read(&old).unwrap(), png(1));
    db.conn().execute_batch("DROP TRIGGER fail_cover").unwrap();
    change(2).unwrap();
    assert_eq!(
        fs::read(lib.playlist_covers(id).unwrap().remove(0)).unwrap(),
        png(2)
    );
}

#[test]
fn fila_capturada_sobrevive_a_revisao_que_invalida_lote_inteligente() -> spotibee_core::Result<()> {
    use spotibee_core::{Batch, BatchAction, Collection, QueueSource, Selection, SmartRule};

    let tmp = tempdir()?;
    let cfg = AppConfig::from_base_dir(tmp.path().join("base"));
    let root = tmp.path().join("áudio");
    fs::create_dir(&root)?;
    for name in ["B", "C"] {
        write_wav(&root.join(format!("{name}.wav")), 48000, 440., 0.2);
    }

    let mut lib = LibraryService::open(&cfg)?;
    let scan = |lib: &mut LibraryService| lib.scan_directory(&root, ScanOptions::default(), |_| {});
    assert_eq!(scan(&mut lib)?.added, 2);
    let rule = SmartRule::parse(r#"{"version":1,"rule":"never_played"}"#)?;
    let list = lib.create_smart("Inéditas", None, &rule)?;
    let source = Collection::Playlist(list.key.id);
    let (count, page) = lib.collection_page(&source, "", 10, 0)?;
    assert_eq!(count, 2);
    let original = [page[0].track.id, page[1].track.id];
    let batch = Batch {
        source: source.clone(),
        query: String::new(),
        selection: Selection::new(count, 0..1),
    };
    lib.freeze_batch(&batch, lib.view_revision()?)?;
    let queue = LibraryService::open(&cfg)?.capture_queue(QueueSource::Playlist("Inéditas"))?;

    // A reprodução e o scanner alteram a primeira linha da mesma visão.
    queue.record_play(original[0])?;
    write_wav(&root.join("A.wav"), 44100, 660., 0.2);
    assert_eq!(scan(&mut lib)?.added, 1);
    let (count, updated) = lib.collection_page(&source, "", 10, 0)?;
    assert_eq!(count, 2);
    assert_ne!(updated[0].track.id, original[0]);
    assert!(lib.apply_batch(&batch, BatchAction::Favorite).is_err());
    assert!(!lib.is_favorite(updated[0].track.id)?);

    queue.confirm(&PlaybackState {
        current_position: Some(0),
        ..Default::default()
    })?;
    let saved = lib.load_queue_page(3, 0)?;
    assert_eq!(
        saved.iter().map(|i| i.track.id).collect::<Vec<_>>(),
        original
    );
    assert_eq!(lib.get_track_detail(original[0])?.unwrap().play_count, 1);
    Ok(())
}
