use super::*;
use crate::{GainChoice, GainMode, GainSource, audio::gain::GainStage};

pub(super) struct Query {
    pub id: i64,
    pub mode: GainMode,
    pub reply: Sender<GainChoice>,
}

pub(super) struct Pending {
    rx: mpsc::Receiver<GainChoice>,
    immediate: bool,
    until: Instant,
}

pub(super) fn unavailable(mode: GainMode) -> GainChoice {
    if mode == GainMode::Off {
        return GainChoice::default();
    }
    GainChoice {
        mode,
        source: GainSource::Unavailable,
        ..Default::default()
    }
}

impl PlayerController {
    pub fn set_replay_gain(&self, mode: GainMode) -> Result<()> {
        self.send(PlayerCommand::Gain(mode))
    }
}

impl AudioWorker {
    pub(super) fn request_gain(&mut self, immediate: bool) {
        self.gain_query = None;
        let mode = self.gain_mode;
        if mode != GainMode::Off
            && let Some(nav) = &self.navigation
            && let Some(t) = self.queue.current()
        {
            let (reply, rx) = mpsc::channel();
            if nav
                .requests
                .send(QueueRequest::Gain(Query {
                    id: t.id,
                    mode,
                    reply,
                }))
                .is_ok()
            {
                self.gain_query = Some(Pending {
                    rx,
                    immediate,
                    until: Instant::now() + Duration::from_millis(30),
                });
                return;
            }
        }
        self.update_gain(unavailable(mode), immediate);
    }

    fn update_gain(&mut self, choice: GainChoice, immediate: bool) {
        if immediate {
            self.gain = GainStage::new(choice);
        } else if let Some(out) = &self.output {
            self.gain.change(choice, out.sample_rate);
            let queued = (out.capacity - out.producer.slots()) / usize::from(out.channels);
            let now = self.atomics.played_frames();
            let mut ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
            Arc::make_mut(&mut ui.gains).schedule(now, queued as u64, self.gain);
        }
    }

    pub(super) fn gain_ready(&mut self) -> bool {
        let Some(q) = &self.gain_query else {
            return true;
        };
        let choice = match q.rx.recv_timeout(Duration::from_millis(1)) {
            Ok(choice) => choice,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < q.until => return false,
            Err(_) => unavailable(self.gain_mode),
        };
        self.update_gain(choice, q.immediate);
        self.gain_query = None;
        true
    }
}

/// Só guarda pontos de mudança enquanto ainda há amostras com o fator
/// anterior no anel. O callback não escreve na linha do tempo.
#[derive(Clone, Default, Debug)]
pub(super) struct Timeline {
    pub selected: GainMode,
    changes: std::collections::VecDeque<(u64, GainStage)>,
}

impl Timeline {
    fn report(&self, frames: u64, volume: f32) -> crate::GainReport {
        let mut report = crate::GainReport::new(self.selected, self.delivered(frames), volume);
        report.waiting = frames == 0 || self.changes.is_empty();
        report
    }

    fn delivered(&self, frames: u64) -> GainStage {
        self.changes
            .iter()
            .rev()
            .find(|(at, _)| frames > *at)
            .map_or_else(GainStage::default, |(at, g)| g.after(frames - at))
    }

    fn schedule(&mut self, now: u64, queued: u64, stage: GainStage) {
        while self.changes.get(1).is_some_and(|(at, _)| *at < now) {
            self.changes.pop_front();
        }
        while self
            .changes
            .back()
            .is_some_and(|(at, _)| *at >= now + queued)
        {
            self.changes.pop_back();
        }
        self.changes.push_back((now + queued, stage));
    }
}

impl PlayerController {
    pub fn replay_gain(&self) -> crate::GainReport {
        let ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
        ui.gains
            .report(self.atomics.frames_for(ui.sequence), self.atomics.volume())
    }
}

impl AudioWorker {
    pub(super) fn reset_gain_clock(&self) {
        let mut ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
        let gains = Arc::make_mut(&mut ui.gains);
        gains.changes.clear();
        gains.selected = self.gain_mode;
        if self.decoder.is_some() {
            gains.changes.push_back((0, self.gain));
        }
    }

    pub(super) fn select_gain(&mut self, mode: GainMode) {
        if mode == self.gain_mode {
            return;
        }
        {
            let mut ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
            Arc::make_mut(&mut ui.gains).selected = mode;
        }
        self.gain_mode = mode;
        self.preparation.cancel();
        self.request_gain(self.decoder.is_none() || self.start_at.is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostico_de_ganho_segue_consumo_e_rampa_sem_adiantar_a_tela() {
        let mut timeline = Timeline::default();
        let mut stage = GainStage::default();
        timeline.selected = GainMode::Album;
        let paused = timeline.report(0, 0.4);
        assert!(paused.to_string().contains("aguardando áudio"));
        assert!(!paused.to_string().contains("transição"));
        timeline.schedule(0, 0, stage);
        let tags = crate::ReplayGain {
            track_gain_db: Some(6.),
            track_peak: Some(0.8),
            ..Default::default()
        };
        stage.change(tags.choose(GainMode::Album), 48000);
        timeline.schedule(120, 960, stage);
        assert_eq!(timeline.delivered(1080).factor(), 1.);
        assert_eq!(timeline.delivered(1320).factor(), 1.125);
        let report = crate::GainReport::new(GainMode::Album, timeline.delivered(1560), 1.5);
        assert_eq!(report.delivered_factor, 1.25);
        assert!(!report.moving);
        assert!(report.overload_risk);
        assert!(report.to_string().contains("substituição"));
        assert!(report.to_string().contains("limitado pelo pico"));
        assert_eq!(timeline.delivered(1080).choice.source, GainSource::Disabled);
    }
}
