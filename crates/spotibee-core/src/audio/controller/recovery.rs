use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

const STALL: Duration = Duration::from_millis(750);
const OPEN: Duration = Duration::from_secs(2);
const WAITS: [u64; 3] = [1, 2, 4];

#[derive(Default)]
pub(super) struct Watchdog {
    last: Option<(u64, Instant)>,
}

impl Watchdog {
    fn stalled(&mut self, now: Instant, expected: bool, frames: u64) -> bool {
        if !expected {
            self.last = None;
            return false;
        }
        if let Some((previous, at)) = self.last
            && frames == previous
        {
            return now.saturating_duration_since(at) >= STALL;
        }
        self.last = Some((frames, now));
        false
    }
}

struct Attempt {
    rx: mpsc::Receiver<Result<AudioOutput>>,
    deadline: Instant,
}

pub(super) struct Recovery {
    id: String,
    rate: u32,
    ms: u64,
    reliable: bool,
    next: Option<Instant>,
    attempts: usize,
    job: Option<Attempt>,
}

impl Recovery {
    fn new(output: &AudioOutput, ms: u64, now: Instant) -> Self {
        let reliable = output.device.reconnectable;
        Self {
            id: output.device.id.clone(),
            rate: output.sample_rate,
            ms,
            reliable,
            next: reliable.then(|| now + Duration::from_secs(WAITS[0])),
            attempts: 0,
            job: None,
        }
    }

    fn failed(&mut self, now: Instant) {
        self.job = None;
        self.next = WAITS
            .get(self.attempts)
            .map(|delay| now + Duration::from_secs(*delay));
    }

    pub(super) fn exhausted(&self) -> bool {
        self.next.is_none() && self.job.is_none()
    }

    fn retry(&mut self, now: Instant) {
        if self.reliable && self.job.is_none() {
            self.attempts = 0;
            self.next = Some(now);
        }
    }

    fn start(
        &mut self,
        now: Instant,
        clock: Arc<SharedAudioAtomics>,
        busy: Arc<AtomicBool>,
    ) -> Result<()> {
        self.attempts += 1;
        self.next = None;
        if busy.swap(true, Ordering::AcqRel) {
            return Err(SpotibeeError::Busy);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let id = self.id.clone();
        let rate = self.rate;
        let slot = busy.clone();
        let spawned = thread::Builder::new()
            .name("spotibee-reconnect".into())
            .spawn(move || {
                let result = AudioOutput::open(rate, clock, Some(&id));
                slot.store(false, Ordering::Release);
                let _ = tx.send(result);
            });
        if let Err(err) = spawned {
            busy.store(false, Ordering::Release);
            return Err(err.into());
        }
        self.job = Some(Attempt {
            rx,
            deadline: now + OPEN,
        });
        Ok(())
    }
}

impl AudioWorker {
    pub(super) fn watch_output(&mut self, now: Instant) -> bool {
        if self.recovery.is_some() {
            return self.poll_recovery(now);
        }
        let Some(out) = &self.output else {
            return false;
        };
        let expected = self.status == PlaybackStatus::Playing
            && (out.producer.slots() < out.capacity || self.transition.is_some());
        if !out.failed()
            && !self
                .watchdog
                .stalled(now, expected, self.atomics.played_frames())
        {
            return false;
        }
        self.atomics.set_paused(true);
        out.disable();
        self.transition = None;
        self.after_boundary.clear();
        self.preparation.cancel();
        self.atomics.invalidate_play();
        let ms = self.current_position_ms();
        let incident = Recovery::new(out, ms, now);
        let reliable = incident.reliable;
        self.recovery = Some(incident);
        self.watchdog = Watchdog::default();
        if let Some(old) = self.output.take() {
            // Um backend pode bloquear ao destruir o stream perdido.
            let _ = thread::Builder::new()
                .name("spotibee-close".into())
                .spawn(move || drop(old));
        }
        if let Some(nav) = &mut self.navigation
            && nav.pending > 0
        {
            nav.session = Arc::new(());
            nav.pending = 0;
            if let (Some(i), Some(t)) = (self.queue.current_index(), self.queue.current()) {
                let _ = nav.requests.send(QueueRequest::Restore(i, t.clone()));
            }
        }
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.converter = None;
        self.reset_eq();
        self.atomics.clear_flush();
        self.atomics
            .set_played_frames(ms.saturating_mul(44100).div_ceil(1000));
        self.set_status(PlaybackStatus::Paused);
        if reliable {
            self.report(
                FailureKind::OutputLost,
                "Saída perdida. Tentando o mesmo dispositivo.",
                true,
            );
        } else {
            self.report(
                FailureKind::OutputUnavailable,
                "Identidade física não confirmada. Selecione uma saída para continuar.",
                true,
            );
        }
        true
    }

    fn poll_recovery(&mut self, now: Instant) -> bool {
        let Some(incident) = self.recovery.as_mut() else {
            return false;
        };
        if incident.next.is_some_and(|due| now >= due) {
            if incident
                .start(now, self.atomics.clone(), self.opening.clone())
                .is_err()
            {
                incident.failed(now);
                if incident.next.is_none() {
                    self.unavailable();
                }
                return true;
            }
            return false;
        }
        let Some(job) = &incident.job else {
            return false;
        };
        let result = if now >= job.deadline {
            None
        } else {
            match job.rx.try_recv() {
                Ok(Ok(output))
                    if output.device.id == incident.id
                        && output.device.reconnectable
                        && !output.failed() =>
                {
                    Some(output)
                }
                Err(TryRecvError::Empty) => return false,
                _ => None,
            }
        };
        if let Some(output) = result {
            let ms = incident.ms;
            self.recovery = None;
            self.atomics.invalidate_play();
            if let Err(err) = self.install_output(output, ms) {
                self.pending_seek(ms, &err.to_string());
            } else {
                self.set_status(PlaybackStatus::Paused);
                self.report(
                    FailureKind::OutputRestored,
                    "Saída recuperada em pausa. Pressione Play.",
                    true,
                );
            }
        } else {
            incident.failed(now);
            if incident.next.is_none() {
                self.unavailable();
            }
        }
        true
    }

    fn unavailable(&self) {
        self.report(
            FailureKind::OutputUnavailable,
            "Saída indisponível. Tente novamente ou selecione outra saída.",
            true,
        );
    }

    pub(super) fn retry_output(&mut self) {
        if let Some(incident) = self.recovery.as_mut() {
            if incident.reliable {
                incident.retry(Instant::now());
            } else {
                self.unavailable();
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn player(path: &std::path::Path) -> (AudioWorker, Rx<PlayerEvent>) {
        let (events, rx) = mailbox::channel();
        let mut w = AudioWorker::new(
            mailbox::channel().1,
            events,
            Arc::new(SharedAudioAtomics::new(0.45)),
            Arc::default(),
        );
        let mut track = super::super::tests::track(3, "Teste");
        track.path = path.to_owned();
        track.duration_ms = 12000;
        w.queue = PlaybackQueue::single(track, 2, 5);
        w.queue.set_repeat_mode(RepeatMode::One);
        w.output = Some(AudioOutput::simulated().0);
        w.decoder = Some(AudioDecoder::open(path, 0).unwrap());
        w.atomics.set_played_frames(480000);
        w.status = PlaybackStatus::Playing;
        w.confirmed = true;
        (w, rx)
    }

    fn fake_job(w: &mut AudioWorker, now: Instant) -> mpsc::Sender<Result<AudioOutput>> {
        let incident = w.recovery.as_mut().unwrap();
        let (tx, rx) = mpsc::channel();
        incident.next = None;
        incident.attempts += 1;
        incident.job = Some(Attempt {
            rx,
            deadline: now + OPEN,
        });
        tx
    }

    #[test]
    fn congelamento_so_quando_ha_consumo_esperado() {
        let now = Instant::now();
        let mut wd = Watchdog::default();
        assert!(!wd.stalled(now, true, 10));
        assert!(!wd.stalled(now + STALL, false, 10));
        assert!(!wd.stalled(now + STALL * 2, true, 10));
        assert!(!wd.stalled(now + STALL * 3, true, 20));
        assert!(wd.stalled(now + STALL * 4, true, 20));
    }

    #[test]
    fn reconexao_na_segunda_tentativa_exige_novo_play() {
        let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
        crate::audio::decoder::tests::write_wav(tmp.path(), 48000, 12.);
        let (mut w, rx) = player(tmp.path());
        let now = Instant::now();
        w.output
            .as_ref()
            .unwrap()
            .fault
            .store(true, Ordering::Release);
        w.pcm_buf.resize(38400, 0.5);
        assert!(w.watch_output(now));
        assert!(!w.watch_output(now));
        assert!(w.pcm_buf.is_empty());
        assert_eq!(w.current_position_ms(), 10000);
        assert_eq!(
            w.recovery.as_ref().unwrap().next,
            Some(now + Duration::from_secs(1))
        );
        w.handle_command(PlayerCommand::Resume(0));
        assert_eq!(w.status, PlaybackStatus::Paused);
        let mut other = AudioOutput::simulated().0;
        other.device.name = "Teste".into();
        other.device.id = "outro-padrao".into();
        fake_job(&mut w, now).send(Ok(other)).unwrap();
        assert!(w.poll_recovery(now));
        assert_eq!(
            w.recovery.as_ref().unwrap().next,
            Some(now + Duration::from_secs(2))
        );
        let mut same = AudioOutput::simulated().0;
        same.sample_rate = 44100;
        fake_job(&mut w, now).send(Ok(same)).unwrap();
        assert!(w.poll_recovery(now));
        assert!(w.recovery.is_none());
        assert_eq!(w.atomics.played_frames(), 441000);
        w.handle_command(PlayerCommand::Resume(1));
        assert_eq!(w.status, PlaybackStatus::Paused);
        assert!(w.atomics.is_paused());
        assert_eq!(w.queue.current_index(), Some(2));
        assert_eq!(w.atomics.volume(), 0.45);
        assert_eq!(w.queue.repeat_mode(), RepeatMode::One);
        w.handle_command(PlayerCommand::Resume(w.atomics.epoch()));
        assert_eq!(w.status, PlaybackStatus::Playing);
        let mut warnings = 0;
        while let Ok(event) = rx.try_recv() {
            assert!(!matches!(
                event,
                PlayerEvent::TrackChanged { .. } | PlayerEvent::PlaybackEnded
            ));
            if matches!(
                event,
                PlayerEvent::Error(PlaybackFailure {
                    kind: FailureKind::OutputLost,
                    ..
                })
            ) {
                warnings += 1;
            }
        }
        assert_eq!(warnings, 1);
    }

    #[test]
    fn erro_em_pausa_tres_prazos_nova_tentativa_e_stop() {
        let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
        crate::audio::decoder::tests::write_wav(tmp.path(), 48000, 12.);
        let (mut w, _) = player(tmp.path());
        let now = Instant::now();
        w.handle_command(PlayerCommand::Pause);
        assert!(!w.watch_output(now));
        w.output
            .as_ref()
            .unwrap()
            .fault
            .store(true, Ordering::Release);
        assert!(w.watch_output(now));
        let mut at = now;
        for wait in WAITS {
            at += Duration::from_secs(wait);
            assert_eq!(w.recovery.as_ref().unwrap().next, Some(at));
            let late = fake_job(&mut w, at);
            at += OPEN;
            assert!(w.watch_output(at));
            assert!(late.send(Ok(AudioOutput::simulated().0)).is_err());
        }
        assert!(w.recovery.as_ref().unwrap().exhausted());
        w.handle_command(PlayerCommand::RetryOutput);
        assert_eq!(w.recovery.as_ref().unwrap().attempts, 0);
        let late = fake_job(&mut w, now);
        w.handle_command(PlayerCommand::Stop);
        assert!(late.send(Ok(AudioOutput::simulated().0)).is_err());
        assert!(w.recovery.is_none());
        assert_eq!(w.status, PlaybackStatus::Stopped);
    }

    #[test]
    fn alias_sem_identidade_nao_segue_novo_padrao() {
        let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
        crate::audio::decoder::tests::write_wav(tmp.path(), 48000, 12.);
        let (mut w, _) = player(tmp.path());
        let out = w.output.as_mut().unwrap();
        out.device.reconnectable = false;
        out.producer.push(0.25).unwrap();
        let now = Instant::now();
        assert!(!w.watch_output(now));
        assert!(w.watch_output(now + STALL));
        w.handle_command(PlayerCommand::RetryOutput);
        w.handle_command(PlayerCommand::Next);
        assert!(w.recovery.as_ref().unwrap().exhausted());
        assert_eq!(w.queue.current_index(), Some(2));
        assert_eq!(w.status, PlaybackStatus::Paused);
        w.switch_output(None, |_, _, _| Ok(AudioOutput::simulated().0))
            .unwrap();
        assert_eq!(w.status, PlaybackStatus::Paused);
        assert!(w.recovery.is_none());
    }
}
