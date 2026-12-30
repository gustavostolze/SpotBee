use super::*;
use crate::{NextOccurrence, audio::gain::GainStage};
use preparation::Prepared;

/// A conversão de A continua intacta até a decisão atômica do consumidor.
/// Se uma edição vencer, só a cópia que recebeu amostras de B se perde.
pub(super) struct Transition {
    next: Prepared,
    converter: PcmConverter,
    gain: GainStage,
    pub(super) eq: Option<LiveEq>,
    eq_error: Option<SpotibeeError>,
    block: Vec<f32>,
    tail: usize,
    staged: usize,
    last: bool,
}

fn final_item(index: usize, total: usize, mode: RepeatMode) -> bool {
    mode == RepeatMode::Off && index + 1 >= total
}

impl Transition {
    fn new(
        mut next: Prepared,
        current: &PcmConverter,
        out: &AudioOutput,
        late: bool,
        mut gain: GainStage,
        mut eq: Option<LiveEq>,
    ) -> Result<Self> {
        let t = &next.target;
        let last = next.end && final_item(t.index, t.total, t.repeat_mode);
        let spec = next.decoder.spec();
        let mut converter = if late {
            PcmConverter::for_output(spec, out.sample_rate, out.channels)?
        } else {
            current.clone()
        };
        let mut block = Vec::new();
        let tail = converter.pending_frames();
        converter.update_format(spec, &mut block)?;
        let channels = usize::from(out.channels);
        let expected = (next.samples.len() / usize::from(spec.channels)) as u64
            * u64::from(out.sample_rate)
            / u64::from(spec.sample_rate.max(1));
        if expected > 65536 {
            return Err(SpotibeeError::Busy);
        }
        converter.process(&next.samples, &mut block);
        next.samples.clear();
        if next.end && (last || block.len() / channels <= tail) {
            converter.finish(&mut block);
        }
        if block.len() / channels <= tail || tail >= out.capacity / channels {
            return Err(SpotibeeError::Busy);
        }
        // Apenas o prefixo publicado sai do PCM cru. Sobras passam pelo
        // mesmo produtor de B depois da confirmação.
        let n = block.len().min(out.capacity / channels * channels);
        let (end_a, start_b) = block[..n].split_at_mut(tail * channels);
        gain.process(end_a, channels);
        let mut gain = GainStage::new(t.gain);
        gain.process(start_b, channels);
        let eq_error = eq.as_mut().and_then(|f| f.process(&mut block[..n]).err());
        Ok(Self {
            eq,
            eq_error,
            gain,
            next,
            converter,
            block,
            tail,
            staged: 0,
            last,
        })
    }

    fn offer(&mut self, output: &mut AudioOutput) {
        let channels = usize::from(output.channels);
        let n = self.block.len().min(output.capacity / channels * channels);
        if self.staged == 0
            && output.stage(
                &self.block[..n],
                self.tail,
                self.last && n == self.block.len(),
            )
        {
            self.staged = n;
        }
    }
}

impl AudioWorker {
    pub(super) fn cancel_transition(&mut self) {
        self.preparation.cancel();
        if let Some(out) = &self.output {
            out.revoke();
        }
        self.transition = None;
    }

    pub(super) fn synchronize_transition(&mut self) {
        self.confirm_delivered();
        if self.transition.is_none() || !self.output.as_mut().is_some_and(AudioOutput::commit) {
            return;
        }
        let Some(mut step) = self.transition.take() else {
            return;
        };
        let p = step.next;
        let t = p.target;
        self.preparation.cancel();
        self.revision = self.revision.wrapping_add(1);
        if let Some(nav) = &mut self.navigation {
            if let Err(err) = nav.requests.send(QueueRequest::Confirm(
                nav.session.clone(),
                Box::new(t.clone()),
            )) {
                return self.change_track(Err(err));
            }
            let mut current = PlaybackQueue::single(t.track.clone(), t.index, t.total);
            current.active_id = t.active_id;
            current.occurrence_id = t.occurrence_id;
            current.shuffled = t.cycle_seed.is_some();
            current.cycle_seed = t.cycle_seed;
            current.set_repeat_mode(t.repeat_mode);
            self.queue = current;
            nav.failed = 0;
        } else if let Err(error) = confirm_memory(&mut self.queue, &t) {
            return self.change_track(Err(error));
        }
        step.block.drain(..step.staged);
        self.pcm_buf = step.block;
        self.pcm_offset = 0;
        self.decoder = Some(p.decoder);
        self.converter = Some(step.converter);
        self.gain = step.gain;
        self.eq = step.eq;
        self.publish_eq();
        if let Some(e) = step.eq_error {
            self.report(FailureKind::Output, e.to_string(), true);
        }
        self.decoder_eof = p.end;
        self.seeked_to_end = false;
        self.tail_finished = step.last;
        if step.last {
            self.atomics.drain();
        }
        self.publish_start();
        while let Some(cmd) = self.after_boundary.pop_front() {
            self.handle_command(cmd);
        }
    }

    pub(super) fn before_command(&mut self, cmd: PlayerCommand) -> Option<PlayerCommand> {
        self.synchronize_transition();
        let Some(step) = self.transition.as_ref() else {
            return Some(cmd);
        };
        let Some(out) = self.output.as_ref() else {
            return Some(cmd);
        };
        if self.after_boundary.len() >= 128
            && matches!(
                cmd,
                PlayerCommand::Edit(_)
                    | PlayerCommand::Gain(_)
                    | PlayerCommand::SetRepeatMode(_)
                    | PlayerCommand::Next
                    | PlayerCommand::Previous
                    | PlayerCommand::SeekMs(_)
                    | PlayerCommand::SeekRelativeMs(_)
                    | PlayerCommand::SelectOutput(_)
            )
        {
            self.report(FailureKind::Queue, SpotibeeError::Busy.to_string(), true);
            return None;
        }
        match cmd {
            PlayerCommand::Edit(_)
            | PlayerCommand::Gain(_)
            | PlayerCommand::SetRepeatMode(_)
            | PlayerCommand::Edited(..) => {
                if step.staged == 0 || out.revoke() {
                    self.transition = None;
                } else if let Some(nav) = &self.navigation
                    && let Some(id) = step.next.target.active_id
                    && step.next.target.index == step.next.target.from_index + 1
                    && let PlayerCommand::Edit(
                        edit @ (Edit::Insert(_, true) | Edit::Collection(.., true)),
                    ) = cmd
                {
                    // B já reservada, mas A pode continuar em exibição em pausa.
                    // Insere após B sem publicar B ou mover o cursor salvo.
                    let anchor = Some((step.next.target.index, id));
                    if let Err(e) =
                        nav.requests
                            .send(QueueRequest::Edit(nav.session.clone(), edit, anchor))
                    {
                        self.report(FailureKind::Queue, e.to_string(), true);
                    }
                    return None;
                } else {
                    self.after_boundary.push_back(cmd);
                    self.synchronize_transition();
                    return None;
                }
            }
            PlayerCommand::Stop | PlayerCommand::Shutdown | PlayerCommand::LoadQueue { .. } => {
                self.after_boundary.clear();
                self.cancel_transition();
            }
            PlayerCommand::SeekMs(_)
            | PlayerCommand::SeekRelativeMs(_)
            | PlayerCommand::SelectOutput(_)
            | PlayerCommand::Previous
            | PlayerCommand::Next => {
                if step.staged != 0 && !out.revoke() {
                    self.after_boundary.push_back(cmd);
                    self.synchronize_transition();
                    return None;
                }
                self.cancel_transition();
            }
            _ => {}
        }
        Some(cmd)
    }

    pub(super) fn finish_or_transition(&mut self) {
        let (Some(out), Some(conv)) = (&mut self.output, &mut self.converter) else {
            return;
        };
        let queued = out.capacity - out.producer.slots();
        if self.transition.is_none()
            && self.preparation.done
            && let Some(p) = self.preparation.take()
        {
            match Transition::new(p, conv, out, self.tail_finished, self.gain, self.eq.clone()) {
                Ok(step) => self.transition = Some(step),
                Err(e) => {
                    self.preparation.done = true;
                    debug!(error=%e,"sem antecipação compatível");
                }
            }
        }
        if let Some(step) = &mut self.transition {
            step.offer(out);
            thread::sleep(Duration::from_millis(1));
            return;
        }
        let last = self
            .queue
            .current_index()
            .is_none_or(|i| final_item(i, self.queue.len(), self.queue.repeat_mode()));
        if !self.tail_finished {
            if !self.preparation.done && !last && queued > 0 {
                thread::sleep(Duration::from_millis(1));
                return;
            }
            conv.finish(&mut self.pcm_buf);
            self.tail_finished = true;
            if last {
                self.atomics.drain();
            }
            if !self.pcm_buf.is_empty() {
                return;
            }
        }
        if self.preparation.pending() && !last {
            thread::sleep(Duration::from_millis(1));
            return;
        }
        if queued == 0 && self.navigation.as_ref().is_none_or(|nav| nav.pending == 0) {
            self.navigate(Step::Next(false));
        } else {
            thread::sleep(Duration::from_millis(RING_WAIT_MS));
        }
    }
}

pub(super) fn confirm_memory(queue: &mut PlaybackQueue, t: &NextOccurrence) -> Result<()> {
    queue.set_repeat_mode(t.repeat_mode);
    if !queue.advance_next(false)?
        || queue.current_index() != Some(t.index)
        || queue.current().map(|s| s.id) != Some(t.track.id)
    {
        return Err(SpotibeeError::Queue(
            "avanço divergente da ocorrência entregue".into(),
        ));
    }
    Ok(())
}
