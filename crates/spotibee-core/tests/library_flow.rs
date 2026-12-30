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
    let fake_jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
    fs::write(album_dir.join("cover.jpg"), fake_jpg).unwrap();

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
