#![allow(clippy::unwrap_used)]
use super::tests::track;
use super::*;
use crate::audio::output::write_audio_callback;

#[test]
fn saida_nova_nao_exige_callback_antes_do_primeiro_frame() {
    let file = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
    crate::audio::decoder::tests::write_wav(file.path(), 48000, 1.);
    let mut a = track(1, "A");
    a.path = file.path().into();
    let (events, rx) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(0.));
    let mut w = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (device, mut input) = AudioOutput::simulated();
    w.queue = PlaybackQueue::new(vec![a], 0);

    // O dispositivo pode acordar só depois de o produtor preparar o áudio.
    w.open_current_track_with(0, |_, _, _| Ok(device));
    assert_eq!(w.status, PlaybackStatus::Playing);
    w.pump_audio();
    assert_eq!(clock.metrics().callbacks, 0);
    assert!(!clock.is_flushing());
    assert!(!w.confirmed);

    write_audio_callback(&mut [0f32; 128], &mut input, &clock, 2);
    w.pump_audio();
    assert_eq!(clock.metrics().media_frames, 64);
    assert_eq!(clock.metrics().underruns, 0);
    assert!(w.confirmed);
    assert_eq!(
        rx.try_recv().unwrap(),
        PlayerEvent::StateChanged(PlaybackStatus::Playing)
    );
    assert!(matches!(
        rx.try_recv(),
        Ok(PlayerEvent::TrackChanged { .. })
    ));
    assert!(rx.try_recv().is_err());
}

#[test]
fn primeiro_frame_confirma_inclusive_mudo_sem_duplicar_apos_pausa() {
    let file = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
    crate::audio::decoder::tests::write_wav(file.path(), 48000, 0.5);
    let mut a = track(1, "A");
    a.path = file.path().into();
    let (events, rx) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(0.));
    let mut w = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (device, mut input) = AudioOutput::simulated();
    w.output = Some(device);
    w.queue = PlaybackQueue::new(vec![a], 0);
    thread::scope(|scope| {
        scope.spawn(|| {
            let start = Instant::now();
            while !clock.is_flushing() {
                assert!(start.elapsed() < Duration::from_secs(2));
                thread::yield_now();
            }
            write_audio_callback(&mut [0f32; 8], &mut input, &clock, 2);
        });
        w.open_current_track(0);
    });
    assert!(!w.confirmed, "abertura ainda não entregou áudio");
    assert!(!matches!(
        rx.try_recv(),
        Ok(PlayerEvent::TrackChanged { .. })
    ));
    w.pump_audio();
    let mut frame = [1f32; 2];
    write_audio_callback(&mut frame, &mut input, &clock, 2);
    assert_eq!(frame, [0.; 2]);
    w.handle_command(PlayerCommand::Pause);
    assert!(w.confirmed);
    w.handle_command(PlayerCommand::Resume(clock.epoch()));
    write_audio_callback(&mut frame, &mut input, &clock, 2);
    w.pump_audio();
    let mut starts = 0;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, PlayerEvent::TrackChanged { .. }) {
            starts += 1;
        }
    }
    assert_eq!(starts, 1);
}

#[test]
fn inicio_duplo_no_mesmo_callback_e_fechamento_antes_do_consumo_dos_eventos() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = track(1, "A");
    let mut b = track(1, "A");
    a.path = tmp.path().join("a.wav");
    b.path = tmp.path().join("b.wav");
    crate::audio::decoder::tests::write_wav(&a.path, 48000, 0.0025);
    crate::audio::decoder::tests::write_wav(&b.path, 48000, 0.025);
    let (events, rx) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(1.));
    let mut w = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (device, mut consumer) = AudioOutput::simulated();
    w.output = Some(device);
    w.queue = PlaybackQueue::new(vec![a.clone(), b], 0);
    let d = AudioDecoder::open(&a.path, 0).unwrap();
    w.converter = Some(PcmConverter::for_output(d.spec(), 48000, 2).unwrap());
    w.decoder = Some(d);
    w.status = PlaybackStatus::Playing;
    w.start_at = Some(0);
    let start = Instant::now();
    while w.transition.is_none() {
        w.pump_audio();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    assert!(rx.try_recv().is_err());
    write_audio_callback(&mut [0f32; 960], &mut consumer, &clock, 2);
    assert_eq!(clock.frames_for(0), 120);
    assert_eq!(clock.played_frames(), 360);
    assert!(!w.freeze().unwrap());
    assert_eq!(w.current_position_ms(), 7);
    let mut events = vec![];
    while let Ok(ev) = rx.try_recv() {
        if let PlayerEvent::TrackChanged { start, .. } = ev {
            events.push((start.execution, start.index));
        }
    }
    assert_eq!(events, [(1, 0), (2, 1)]);
}
