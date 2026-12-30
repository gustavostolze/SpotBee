use super::*;
use crate::PlaybackStart;

impl AudioWorker {
    /// O contador de mídia não muda em pausas, seek ou reposição de silêncio.
    pub(super) fn confirm_delivered(&mut self) {
        if self
            .start_at
            .is_some_and(|baseline| self.atomics.metrics().media_frames != baseline)
        {
            self.start_at = None;
            self.publish_start();
        }
    }

    pub(super) fn publish_start(&mut self) {
        let Some(track) = self.queue.current().cloned() else {
            return;
        };
        self.execution = self.execution.wrapping_add(1);
        let queue_index = self.queue.current_index().unwrap_or_default();
        let start = PlaybackStart {
            session: self.session_id,
            execution: self.execution,
            occurrence: self.queue.active_id.or(self.queue.occurrence_id),
            index: queue_index,
        };
        self.confirmed = true;
        self.reset_gain_clock();
        self.sync_ui_state();
        if let Some(nav) = &self.navigation
            && self.queue.active_id.is_some()
            && let Err(e) = nav
                .requests
                .send(QueueRequest::Played(nav.session.clone(), start))
        {
            self.report(FailureKind::Session, e.to_string(), true);
        }
        info!(
            track_id = track.id,
            execution = start.execution,
            queue_index,
            "iniciando reprodução"
        );
        if self
            .event_tx
            .send(PlayerEvent::TrackChanged {
                start,
                track,
                queue_index,
                queue_len: self.queue.len(),
            })
            .is_err()
        {
            self.stop_playback(false);
        }
    }
}

impl PlayerController {
    /// Interrompe o consumo para fechar um cliente. Os inícios já entregues
    /// estarão no canal antes da resposta, inclusive se o cliente estiver atrasado.
    pub fn freeze_at_exit(&self) -> Result<bool> {
        self.cancel_list();
        let (tx, rx) = mpsc::channel();
        self.cmd_tx.send(PlayerCommand::Freeze(tx))?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| SpotibeeError::Queue("sem confirmação da posição final".into()))?
    }
}

impl AudioWorker {
    pub(super) fn waiting_next(&self) -> bool {
        self.resume_next
            || (self.decoder_eof
                && self.pcm_offset >= self.pcm_buf.len()
                && self.output.as_ref().is_some_and(|out| {
                    out.producer.slots() == out.capacity
                        && (out.reserved()
                            || self.tail_finished
                            || self
                                .converter
                                .as_ref()
                                .is_some_and(|c| c.pending_frames() == 0))
                }))
    }

    pub(super) fn freeze(&mut self) -> Result<bool> {
        self.atomics.set_paused(true);
        let deadline = Instant::now() + Duration::from_millis(500);
        while self.atomics.writing() {
            if Instant::now() >= deadline {
                return Err(SpotibeeError::Busy);
            }
            thread::yield_now();
        }
        self.synchronize_transition();
        if self.status == PlaybackStatus::Playing {
            self.set_status(PlaybackStatus::Paused)
        }
        Ok(self.waiting_next())
    }
}
