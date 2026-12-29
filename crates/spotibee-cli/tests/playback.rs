#![allow(clippy::unwrap_used)]

use std::fs;
use std::process::Command;

use spotibee_core::{AppConfig, LibraryService, PlaybackState, ScanOptions};

#[test]
fn falha_ao_abrir_arquivo_nao_substitui_sessao_anterior() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig::from_base_dir(dir.path());
    let mut library = LibraryService::open(&config).unwrap();

    // WAV PCM mono de 8 kHz, 16 bits, com duas amostras de silêncio.
    let wav = b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0\0\0\0\0";
    let missing = dir.path().join("ausente.wav");
    fs::write(&missing, wav).unwrap();
    fs::write(dir.path().join("anterior.wav"), wav).unwrap();
    library
        .scan_directory(dir.path(), ScanOptions::default(), |_| {})
        .unwrap();
    let previous_id = library.search_tracks("anterior", 1).unwrap()[0].id;
    let missing_id = library.search_tracks("ausente", 1).unwrap()[0].id;
    let state = PlaybackState {
        current_position: Some(1),
        seek_ms: 1250,
        ..Default::default()
    };
    library
        .save_playback_session(&[previous_id, previous_id], &state)
        .unwrap();
    fs::remove_file(missing).unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_spotibee"))
        .arg("--data-dir")
        .arg(dir.path())
        .arg("play")
        .arg(missing_id.to_string())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("erro de I/O"));
    let queue = library.load_queue().unwrap();
    assert_eq!(queue.len(), 2);
    assert!(queue.iter().all(|item| item.track.id == previous_id));
    assert_eq!(library.load_playback_state().unwrap(), state);
}
