use super::*;
use crate::NextOccurrence;

pub(super) type PreviewResult = Result<Option<NextOccurrence>>;

pub(super) struct Preview {
    pub mode: RepeatMode,
    gain: crate::GainMode,
    session: u64,
    revision: u64,
    from_index: usize,
    origin: Option<i64>,
    reply: Sender<PreviewResult>,
}

impl Preview {
    pub fn complete(self, result: Result<Option<PlaybackQueue>>) {
        self.complete_using(result, |_, mode| gain::unavailable(mode))
    }

    pub fn complete_using(
        self,
        result: Result<Option<PlaybackQueue>>,
        lookup: impl FnOnce(i64, crate::GainMode) -> crate::GainChoice,
    ) {
        let target = result.and_then(|target| {
            let Some(q) = target else { return Ok(None) };
            let Some((track, index)) = q.current().zip(q.current_index()) else {
                return Err(SpotibeeError::Queue("previsão sem ocorrência".into()));
            };
            Ok(Some(NextOccurrence {
                gain: if self.gain == crate::GainMode::Off {
                    Default::default()
                } else {
                    lookup(track.id, self.gain)
                },
                session: self.session,
                revision: self.revision,
                origin: self.origin,
                from_index: self.from_index,
                repeat_mode: self.mode,
                cycle_seed: q.cycle_seed,
                active_id: q.active_id,
                occurrence_id: q.occurrence_id,
                index,
                total: q.len(),
                track: track.clone(),
            }))
        });
        let _ = self.reply.send(target);
    }
}

impl PlayerController {
    /// A consulta não move o cursor. Descartar o receptor cancela o interesse.
    pub fn preview_next(&self) -> Result<mpsc::Receiver<Result<Option<NextOccurrence>>>> {
        let (tx, rx) = mpsc::channel();
        self.send(PlayerCommand::Preview(tx))?;
        Ok(rx)
    }
}

impl AudioWorker {
    pub(super) fn preview(&mut self, reply: Sender<PreviewResult>) {
        let Some(from_index) = self.queue.current_index() else {
            let _ = reply.send(Ok(None));
            return;
        };
        let request = Preview {
            reply,
            session: self.session_id,
            revision: self.revision,
            from_index,
            origin: self.queue.active_id,
            mode: self.queue.repeat_mode(),
            gain: self.gain_mode,
        };
        if let Some(nav) = &self.navigation {
            if nav.pending != 0 {
                request.complete(Err(SpotibeeError::Busy));
            } else {
                let _ = nav.requests.send(QueueRequest::Preview(request));
            }
        } else {
            let result = self.queue.preview(request.mode);
            request.complete(result);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::tests::track;
    use super::*;

    #[test]
    fn previsao_vincula_sessao_origem_e_revisao_sem_eventos() {
        let player = PlayerController::new(0.).unwrap();
        assert!(
            player
                .preview_next()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
                .is_none()
        );
        let (events, rx) = mailbox::channel();
        let mut worker = AudioWorker::new(
            mailbox::channel().1,
            events,
            Arc::new(SharedAudioAtomics::new(0.)),
            Arc::default(),
        );
        worker.session_id = 8;
        worker.queue = PlaybackQueue::new(vec![track(42, "A"), track(42, "A")], 0);
        let query = |worker: &mut AudioWorker| {
            let (tx, rx) = mpsc::channel();
            worker.handle_command(PlayerCommand::Preview(tx));
            rx.try_recv().unwrap().unwrap().unwrap()
        };
        let first = query(&mut worker);
        assert_eq!((first.session, first.from_index, first.index), (8, 0, 1));
        assert!(rx.try_recv().is_err());
        worker.handle_command(PlayerCommand::SetRepeatMode(RepeatMode::One));
        let second = query(&mut worker);
        assert_ne!(first.revision, second.revision);
        assert_eq!(second.index, 0);
        assert_eq!(second.repeat_mode, RepeatMode::One);
    }
}
