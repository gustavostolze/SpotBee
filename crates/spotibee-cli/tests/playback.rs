#![allow(clippy::unwrap_used)]

use std::fs;
use std::process::Command;

use spotibee_core::{AppConfig, LibraryService, PlaybackState, ScanOptions};

#[test]
fn falha_ao_abrir_arquivo_nao_substitui_sessao_anterior() {
    check_failure(true);
}

#[cfg(target_os = "linux")]
#[test]
fn falha_ao_abrir_saida_nao_substitui_sessao_anterior() {
    check_failure(false);
}

fn check_failure(remove_file: bool) {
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
    let playlist = library.create_playlist("Falha", None).unwrap();
    library.append_checked(playlist, missing_id, true).unwrap();
    library.append_checked(playlist, missing_id, true).unwrap();
    if remove_file {
        fs::remove_file(missing).unwrap();
    }
    let conf = dir.path().join("alsa.conf");
    fs::write(&conf, "pcm.!default { type spotibee_inexistente }").unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_spotibee"))
        .env("ALSA_CONFIG_PATH", conf)
        .arg("--data-dir")
        .arg(dir.path())
        .arg("play")
        .args(["--playlist", "Falha"])
        .env("RUST_LOG", "warn")
        .output()
        .unwrap();
    assert!(!result.status.success());
    let err = String::from_utf8_lossy(&result.stderr);
    assert!(
        err.contains(if remove_file { "erro de I/O" } else { "saída" }),
        "{err}"
    );
    if remove_file {
        assert_eq!(err.matches("falha ao abrir faixa").count(), 1, "{err}");
    }
    let queue = library.load_queue().unwrap();
    assert_eq!(queue.len(), 2);
    assert!(queue.iter().all(|item| item.track.id == previous_id));
    assert_eq!(library.load_playback_state().unwrap(), state);
}
