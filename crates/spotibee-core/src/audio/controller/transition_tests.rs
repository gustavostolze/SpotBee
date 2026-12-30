#![allow(clippy::unwrap_used)]
use super::tests::track;
use super::*;
use crate::audio::{decoder::tests::write_wav, output::write_audio_callback};
use std::path::Path;

fn split(path: &Path, rate: u32, samples: &[i16]) {
    write_wav(path, rate, samples.len() as f32 / rate as f32);
    let mut data = std::fs::read(path).unwrap();
    assert_eq!(data.len(), 44 + 4 * samples.len());
    for (frame, s) in data[44..].as_chunks_mut::<4>().0.iter_mut().zip(samples) {
        frame[..2].copy_from_slice(&s.to_le_bytes());
        frame[2..].copy_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, data).unwrap();
}

fn pair(a: &Path, b: &Path, rate: u32, quantum: usize) -> Vec<f32> {
    let mut first = track(1, "A");
    first.path = a.into();
    let mut second = track(2, "B");
    second.path = b.into();
    let (events, rx) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(1.));
    let mut worker = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (mut device, mut input) = AudioOutput::simulated();
    device.sample_rate = rate;
    worker.output = Some(device);
    worker.queue = PlaybackQueue::new(vec![first, second], 0);
    let d = AudioDecoder::open(a, 0).unwrap();
    worker.converter = Some(PcmConverter::for_output(d.spec(), rate, 2).unwrap());
    worker.decoder = Some(d);
    worker.status = PlaybackStatus::Playing;
    worker.confirmed = true;
    let mut actual = vec![];
    let start = Instant::now();
    for round in 0..20000 {
        assert!(start.elapsed() < Duration::from_secs(5));
        worker.pump_audio();
        if worker.status != PlaybackStatus::Playing {
            break;
        }
        let output = worker.output.as_ref().unwrap();
        if output.producer.slots() > output.capacity / 4 && !worker.decoder_eof {
            continue;
        }
        if worker.decoder_eof && worker.transition.is_none() && !worker.tail_finished {
            thread::yield_now();
            continue;
        }
        let frames = if round % 2 == 0 {
            quantum
        } else {
            quantum / 2 + 1
        };
        let mut buf = vec![0.; 2 * frames];
        let before = clock.metrics().media_frames;
        write_audio_callback(&mut buf, &mut input, &clock, 2);
        let delivered = clock.metrics().media_frames - before;
        actual.extend_from_slice(&buf[..2 * delivered as usize]);
    }
    assert_eq!(worker.status, PlaybackStatus::Stopped);
    let mut order = vec![];
    while let Ok(event) = rx.try_recv() {
        match event {
            PlayerEvent::Error(e) => panic!("{e:?}"),
            PlayerEvent::TrackChanged { queue_index, .. } => order.push(queue_index),
            _ => {}
        }
    }
    assert_eq!(order, [1]);
    assert_eq!(clock.metrics().missing_frames, 0);
    actual
}

#[test]
fn passagem_continua_preserva_impulsos_silencio_e_fase() {
    for (rate, cut, len, quantum) in [
        (48000, 120, 470, 480),
        (48000, 480, 960, 480),
        (48000, 31011, 73003, 481),
        (44100, 2303, 11441, 257),
        (96000, 1235, 5997, 128),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A.wav");
        let b = dir.path().join("B.wav");
        let mut signal: Vec<i16> = (0..len)
            .map(|i| if i % 701 < 150 { 0 } else { (i * 2071) as i16 })
            .collect();
        signal[0] = 32000;
        signal[cut - 1] = -27000;
        signal[cut] = 11000;
        signal[len - 1] = 31000;
        split(&a, rate, &signal[..cut]);
        split(&b, rate, &signal[cut..]);
        let mut reference = Vec::new();
        let continuous: Vec<f32> = signal
            .iter()
            .flat_map(|&n| [f32::from(n) / 32768.; 2])
            .collect();
        let mut converter = PcmConverter::new(rate, 48000, 2, 2).unwrap();
        converter.process(&continuous, &mut reference);
        converter.finish(&mut reference);
        let actual = pair(&a, &b, 48000, quantum);
        assert_eq!(actual.len(), reference.len());
        // Mesmo limite da conversão f32 no driver, após o filtro.
        reference.iter_mut().for_each(|x| *x = x.clamp(-1., 1.));
        assert_eq!(
            actual.iter().zip(&reference).position(|(x, y)| x != y),
            None,
            "{rate} Hz"
        );
        eprintln!(
            "WAV {rate} → 48000, corte {cut}, {} frames sem diferenças",
            actual.len() / 2
        );
    }
}

#[test]
fn passagem_continua_muda_taxa_com_duracao_acumulada() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    split(&a, 44100, &[0; 44100]);
    split(&b, 48000, &[8192; 48000]);
    let data = pair(&a, &b, 48000, 480);
    assert_eq!(data.len() / 2, 96000);
    assert!(data[..96000].iter().all(|v| *v == 0.));
    assert!(data[96000..].iter().all(|v| *v == 0.25));
}

fn decode(path: &Path) -> Vec<f32> {
    let mut d = AudioDecoder::open(path, 0).unwrap();
    let mut result = vec![];
    while d.decode_next(&mut result).unwrap() != DecodeOutcome::Eof {}
    assert_eq!(d.spec().sample_rate, 48000);
    result.iter_mut().for_each(|x| *x = x.clamp(-1., 1.));
    result
}

#[test]
fn passagem_continua_formatos_sinteticos() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = vec![];
    let signal: Vec<_> = (0..19200)
        .map(|i| {
            if i == 9599 {
                16000
            } else if i == 9600 {
                -16000
            } else {
                ((i * 3703) as i16) / 5
            }
        })
        .collect();
    for (n, samples) in signal.as_chunks::<9600>().0.iter().enumerate() {
        let path = dir.path().join(format!("{n}.wav"));
        split(&path, 48000, samples);
        paths.push(path);
    }
    let start = Instant::now();
    for ext in ["wav", "flac", "mp3", "ogg", "m4a", "aac"] {
        let mut files = vec![];
        for path in &paths {
            let file = path.with_extension(ext);
            if ext != "wav" {
                let status = std::process::Command::new("ffmpeg")
                    .args(["-nostdin", "-loglevel", "error", "-i"])
                    .arg(path)
                    .arg(&file)
                    .status();
                if matches!(&status,Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
                    eprintln!("Gerador externo indisponível. Só WAV exercitado.");
                    return;
                }
                assert!(status.unwrap().success());
            }
            files.push(file);
        }
        let mut reference = decode(&files[0]);
        let cut = reference.len() / 2;
        reference.extend(decode(&files[1]));
        let actual = pair(&files[0], &files[1], 48000, 481);
        assert_eq!(actual.len(), reference.len());
        assert_eq!(
            actual.iter().zip(&reference).position(|(x, y)| x != y),
            None,
            "{ext}"
        );
        if matches!(ext, "wav" | "flac") {
            assert_eq!(actual.len() / 2, signal.len());
            assert!(
                actual
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .zip(&signal)
                    .all(|(pair, n)| *pair == [f32::from(*n) / 32768.; 2])
            );
        }
        eprintln!(
            "elapsed {ext} 48000 Hz estéreo, corte {cut}, {} de {} frames sem diferenças, faltas 0",
            actual.len() / 2,
            reference.len() / 2
        );
    }
    eprintln!("elapsed {:?}", start.elapsed());
}

#[test]
fn passagem_atrasada_registra_apenas_o_silencio_do_driver() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = track(1, "A");
    a.path = dir.path().join("a.wav");
    let mut b = track(2, "B");
    b.path = dir.path().join("b.wav");
    split(&a.path, 48000, &[16384; 120]);
    split(&b.path, 48000, &[8192; 480]);
    let (events, rx) = mailbox::channel();
    let (requests, input) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(1.));
    let mut w = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (device, mut consumer) = AudioOutput::simulated();
    w.output = Some(device);
    w.queue = PlaybackQueue::single(a.clone(), 0, 2);
    w.navigation = Some(Navigation {
        requests,
        session: Arc::new(()),
        pending: 0,
        failed: 0,
        staged: false,
    });
    let d = AudioDecoder::open(&a.path, 0).unwrap();
    w.converter = Some(PcmConverter::for_output(d.spec(), 48000, 2).unwrap());
    w.decoder = Some(d);
    w.status = PlaybackStatus::Playing;
    w.confirmed = true;
    for _ in 0..5 {
        w.pump_audio();
    }
    let mut data = [1.; 960];
    write_audio_callback(&mut data, &mut consumer, &clock, 2);
    assert_eq!(clock.played_frames(), 120);
    assert!(data[..240].iter().all(|v| *v == 0.5));
    assert!(data[240..].iter().all(|v| *v == 0.));
    w.pump_audio();
    assert!(rx.try_recv().is_err());
    assert_eq!(w.queue.current_index(), Some(0));
    let start = Instant::now();
    while w.transition.is_none() {
        if let Ok(QueueRequest::Preview(req)) = input.try_recv() {
            req.complete(Ok(Some(PlaybackQueue::single(b.clone(), 1, 2))));
        }
        w.pump_audio();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    write_audio_callback(&mut data, &mut consumer, &clock, 2);
    w.synchronize_transition();
    assert_eq!(data, [0.25; 960]);
    assert_eq!(w.queue.current_index(), Some(1));
    assert_eq!(clock.played_frames(), 480);
    assert_eq!(clock.metrics().missing_frames, 360);
    assert_eq!(clock.metrics().underruns, 1);
}

#[test]
fn passagem_revogada_descarta_influencia_da_candidata_no_filtro() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = track(1, "A");
    let mut b = track(2, "B");
    let mut c = track(3, "C");
    for (item, value) in [(&mut a, 0), (&mut b, 30000), (&mut c, 0)] {
        item.path = dir.path().join(format!("{}.wav", item.title));
        split(&item.path, 44100, &[value; 2205]);
    }
    let (events, rx) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(1.));
    let mut w = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (device, mut consumer) = AudioOutput::simulated();
    w.output = Some(device);
    w.queue = PlaybackQueue::new(vec![a.clone(), b.clone()], 0);
    let d = AudioDecoder::open(&a.path, 0).unwrap();
    w.converter = Some(PcmConverter::for_output(d.spec(), 48000, 2).unwrap());
    w.decoder = Some(d);
    w.status = PlaybackStatus::Playing;
    w.confirmed = true;
    let start = Instant::now();
    while w.transition.is_none() {
        w.pump_audio();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    w.handle_command(PlayerCommand::SetRepeatMode(RepeatMode::Off));
    assert!(w.transition.is_none());
    w.queue = PlaybackQueue::new(vec![a, c, b], 0);
    let mut data = [1.; 960];
    write_audio_callback(&mut data, &mut consumer, &clock, 2);
    assert_eq!(data, [0.; 960]);
    while w.transition.is_none() {
        w.pump_audio();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    for _ in 0..4 {
        write_audio_callback(&mut data, &mut consumer, &clock, 2);
        assert_eq!(data, [0.; 960]);
    }
    assert_eq!(clock.played_frames(), 2400);
    assert!(rx.try_recv().is_err());
    assert!(w.output.as_ref().unwrap().reserved());
    w.handle_command(PlayerCommand::Pause);
    assert_eq!(w.queue.current_index(), Some(0));
    w.handle_command(PlayerCommand::Resume(clock.epoch()));
    write_audio_callback(&mut data, &mut consumer, &clock, 2);
    w.synchronize_transition();
    assert_eq!(data, [0.; 960]);
    assert_eq!(clock.played_frames(), 480);
    assert_eq!(w.queue.current().unwrap().id, 3);
    assert_eq!(clock.metrics().missing_frames, 0);
}

#[test]
fn ganho_troca_no_frame_exato_e_nao_altera_volume_ou_historico() {
    use crate::{GainMode, ReplayGain, audio::gain::GainStage};
    let tmp = tempfile::tempdir().unwrap();
    let mut a = track(1, "A");
    let mut b = track(2, "B");
    a.path = tmp.path().join("a.wav");
    b.path = tmp.path().join("b.wav");
    split(&a.path, 48000, &[8192; 120]);
    split(&b.path, 48000, &[8192; 480]);
    let (events, rx) = mailbox::channel();
    let clock = Arc::new(SharedAudioAtomics::new(1.));
    let mut w = AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
    let (device, mut consumer) = AudioOutput::simulated();
    w.output = Some(device);
    w.queue = PlaybackQueue::single(a.clone(), 0, 2);
    let d = AudioDecoder::open(&a.path, 0).unwrap();
    w.converter = Some(PcmConverter::for_output(d.spec(), 48000, 2).unwrap());
    w.decoder = Some(d);
    w.status = PlaybackStatus::Playing;
    let (requests, input) = mailbox::channel();
    w.navigation = Some(Navigation {
        requests,
        session: Arc::new(()),
        pending: 0,
        failed: 0,
        staged: false,
    });
    let choice = |db| {
        ReplayGain {
            track_gain_db: Some(db),
            track_peak: Some(0.8),
            ..Default::default()
        }
        .choose(GainMode::Track)
    };
    w.gain_mode = GainMode::Track;
    w.gain = GainStage::new(choice(-6.));
    let start = Instant::now();
    while w.transition.is_none() {
        if let Ok(QueueRequest::Preview(req)) = input.try_recv() {
            req.complete_using(
                Ok(Some(PlaybackQueue::single(b.clone(), 1, 2))),
                |id, mode| {
                    assert_eq!((id, mode), (2, GainMode::Track));
                    choice(6.)
                },
            );
        }
        w.pump_audio();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    let mut data = [0.; 960];
    write_audio_callback(&mut data, &mut consumer, &clock, 2);
    assert!(
        data[..240]
            .iter()
            .all(|&x| x == 0.25 * choice(-6.).level().factor)
    );
    assert!(data[240..].iter().all(|&x| x == 0.3125));
    assert_eq!(clock.played_frames(), 360);
    w.synchronize_transition();
    assert_eq!(w.gain.choice, choice(6.));
    assert!(matches!(
        rx.try_recv(),
        Ok(PlayerEvent::TrackChanged { queue_index: 1, .. })
    ));
    w.handle_command(PlayerCommand::Gain(GainMode::Off));
    assert!(rx.try_recv().is_err());
    assert_eq!(clock.volume(), 1.);
    assert_eq!(clock.metrics().underruns, 0);
}
