#![allow(clippy::unwrap_used)]
use super::tests::track;
use super::*;
use crate::audio::decoder::tests::write_wav;

#[test]
fn preparacao_limitada_conserva_decoder_e_invalida_arquivo_trocado() {
    let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
    write_wav(tmp.path(), 48000, 4.);
    let mut target = track(2, "B");
    target.path = tmp.path().into();
    let mut w = AudioWorker::new(
        mailbox::channel().1,
        mailbox::channel().0,
        Arc::new(SharedAudioAtomics::new(1.)),
        Arc::default(),
    );
    w.queue = PlaybackQueue::new(vec![track(1, "A"), target], 0);
    let (out, _) = AudioOutput::simulated();
    w.output = Some(out);
    let fds = || {
        std::fs::read_dir("/proc/self/fd")
            .map(|f| f.count())
            .unwrap_or_default()
    };
    let before = fds();
    let start = Instant::now();
    w.prepare_next();
    while !w.preparation.ready() {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
    let duration = start.elapsed();
    w.status = PlaybackStatus::Playing;
    w.handle_command(PlayerCommand::Pause);
    w.handle_command(PlayerCommand::SetVolume(0.));
    assert!(w.preparation.ready());
    let after = fds();
    eprintln!(
        "elapsed abertura {:?}, descritores {} → {}",
        duration, before, after
    );
    w.decoder_eof = true;
    while !w.preparation.done {
        w.prepare_next();
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
    let mut p = w.preparation.take().unwrap();
    assert!(p.samples.len() <= 65536);
    assert_eq!(p.target.index, 1);
    assert!(!p.samples.is_empty());
    let mut rest = vec![];
    while p.decoder.decode_next(&mut rest).unwrap() != DecodeOutcome::Eof {}
    assert_eq!(rest.len() + p.samples.len(), 4 * 48000 * 2);
    w.decoder_eof = false;
    let start = Instant::now();
    while !w.preparation.ready() {
        w.prepare_next();
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
    write_wav(tmp.path(), 48000, 1.);
    w.decoder_eof = true;
    while !w.preparation.done {
        w.prepare_next();
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::yield_now();
    }
    assert!(w.preparation.take().is_none());
}

#[test]
fn preparacao_lenta_nao_consome_comandos_nem_publica_resposta_vencida() {
    let (events, rx) = mailbox::channel();
    let mut worker = AudioWorker::new(
        mailbox::channel().1,
        events,
        Arc::new(SharedAudioAtomics::new(1.)),
        Arc::default(),
    );
    let (requests, input) = mailbox::channel();
    worker.navigation = Some(Navigation {
        requests,
        session: Arc::new(()),
        pending: 0,
        failed: 0,
        staged: false,
    });
    worker.queue = PlaybackQueue::single(track(1, "A"), 0, 2);
    let (mut out, mut consumer) = AudioOutput::simulated();
    let mut chunk = out.producer.write_chunk(48000).unwrap();
    chunk.as_mut_slices().0.fill(0.5);
    chunk.commit_all();
    worker.output = Some(out);
    worker.prepare_next();
    let QueueRequest::Preview(old) = input.try_recv().unwrap() else {
        panic!()
    };
    for _ in 0..50 {
        worker.handle_command(PlayerCommand::SetVolume(1.));
        crate::audio::output::write_audio_callback(
            &mut [0f32; 960],
            &mut consumer,
            &worker.atomics,
            2,
        );
        worker.prepare_next();
    }
    assert!(input.try_recv().is_err());
    assert_eq!(worker.atomics.metrics().media_frames, 24000);
    assert_eq!(worker.atomics.metrics().underruns, 0);
    worker.handle_command(PlayerCommand::Stop);
    worker.session_id += 1;
    old.complete(Err(SpotibeeError::NotFound("antiga".into())));
    assert!(matches!(
        rx.try_recv(),
        Ok(PlayerEvent::StateChanged(PlaybackStatus::Stopped))
    ));
    assert!(rx.try_recv().is_err());
    assert!(worker.preparation.take().is_none());
}

#[test]
fn preparacao_invalida_apos_edicao_salto_mudanca_de_saida_e_fim() {
    let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
    write_wav(tmp.path(), 48000, 0.5);
    for command in [
        PlayerCommand::SetRepeatMode(RepeatMode::All),
        PlayerCommand::Edit(Edit::Insert(3, true)),
        PlayerCommand::Edit(Edit::Remove(2)),
        PlayerCommand::Edit(Edit::Move(2, 3, false)),
        PlayerCommand::Edit(Edit::Shuffle(Some(5))),
        PlayerCommand::SeekMs(1),
        PlayerCommand::SeekRelativeMs(1),
        PlayerCommand::Next,
        PlayerCommand::Previous,
        PlayerCommand::SelectOutput(None),
        PlayerCommand::Stop,
        PlayerCommand::Shutdown,
    ] {
        let mut w = AudioWorker::new(
            mailbox::channel().1,
            mailbox::channel().0,
            Arc::new(SharedAudioAtomics::new(1.)),
            Arc::default(),
        );
        let mut b = track(2, "B");
        b.path = tmp.path().into();
        w.queue = PlaybackQueue::new(vec![track(1, "A"), b], 0);
        w.output = Some(AudioOutput::simulated().0);
        w.prepare_next();
        let now = Instant::now();
        while !w.preparation.ready() {
            assert!(now.elapsed() < Duration::from_secs(3));
            thread::yield_now();
        }
        let (requests, _) = mailbox::channel();
        w.navigation = Some(Navigation {
            requests,
            session: Arc::new(()),
            pending: 0,
            failed: 0,
            staged: false,
        });
        w.handle_command(command);
        assert!(!w.preparation.ready());
        assert!(w.preparation.take().is_none());
    }
}
