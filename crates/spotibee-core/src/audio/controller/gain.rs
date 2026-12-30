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
