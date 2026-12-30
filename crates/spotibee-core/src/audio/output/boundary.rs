use super::*;
use std::sync::atomic::AtomicUsize;

const IDLE: u32 = 0;
const READY: u32 = 1;
const DISCARD: u32 = 2;
const RESERVED: u32 = 3;
const DELIVERED: u32 = 4;

#[derive(Default)]
pub(super) struct Gate {
    state: AtomicU32,
    tail: AtomicUsize,
    last: AtomicBool,
}

/// Dois anéis permanentes. A troca só move os cursores, sem destruir
/// buffers ou referências no callback. Cada saída tem sua autorização.
pub(in crate::audio) struct Input {
    pub(super) active: Consumer<f32>,
    next: Consumer<f32>,
    gate: Arc<Gate>,
    remaining: Option<usize>,
}

pub(super) fn rings(capacity: usize) -> (Producer<f32>, Producer<f32>, Arc<Gate>, Input) {
    let (producer, active) = RingBuffer::new(capacity);
    let (spare, next) = RingBuffer::new(capacity);
    let gate = Arc::<Gate>::default();
    (
        producer,
        spare,
        gate.clone(),
        Input {
            active,
            next,
            gate,
            remaining: None,
        },
    )
}

impl AudioOutput {
    /// Entrega um bloco ainda revogável. A cauda é medida em frames de A.
    pub fn stage(&mut self, samples: &[f32], tail: usize, last: bool) -> bool {
        let channels = usize::from(self.channels);
        if self.gate.state.load(Ordering::Acquire) != IDLE
            || samples.len() / channels <= tail
            || !samples.len().is_multiple_of(channels)
        {
            return false;
        }
        let Ok(mut chunk) = self.spare.write_chunk(samples.len()) else {
            return false;
        };
        let (a, b) = chunk.as_mut_slices();
        a.copy_from_slice(&samples[..a.len()]);
        b.copy_from_slice(&samples[a.len()..]);
        chunk.commit_all();
        self.gate.tail.store(tail, Ordering::Relaxed);
        self.gate.last.store(last, Ordering::Relaxed);
        self.gate.state.store(READY, Ordering::Release);
        true
    }

    pub fn revoke(&self) -> bool {
        self.gate
            .state
            .compare_exchange(READY, DISCARD, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn reserved(&self) -> bool {
        self.gate.state.load(Ordering::Acquire) >= RESERVED
    }

    /// Só publica o novo produtor depois do primeiro frame atribuído a B.
    pub fn commit(&mut self) -> bool {
        if self.gate.state.load(Ordering::Acquire) != DELIVERED {
            return false;
        }
        std::mem::swap(&mut self.producer, &mut self.spare);
        self.gate.state.store(IDLE, Ordering::Release);
        true
    }
}

fn clear(rx: &mut Consumer<f32>) {
    let n = rx.slots();
    if n > 0
        && let Ok(chunk) = rx.read_chunk(n)
    {
        chunk.commit_all()
    }
}

impl Input {
    pub(super) fn discard(&mut self) {
        if self.gate.state.load(Ordering::Acquire) == DISCARD {
            clear(&mut self.next);
            self.gate.state.store(IDLE, Ordering::Release);
        }
    }

    pub(super) fn flush(&mut self) {
        if self.gate.state.load(Ordering::Acquire) >= RESERVED {
            std::mem::swap(&mut self.active, &mut self.next);
        }
        clear(&mut self.active);
        clear(&mut self.next);
        self.remaining = None;
        self.gate.state.store(IDLE, Ordering::Release);
    }

    pub(super) fn reserve(&mut self, clock: &SharedAudioAtomics) -> bool {
        if self.gate.state.load(Ordering::Acquire) != READY
            || self.active.slots() != 0
            || self
                .gate
                .state
                .compare_exchange(READY, RESERVED, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return false;
        }
        std::mem::swap(&mut self.active, &mut self.next);
        self.remaining = Some(self.gate.tail.load(Ordering::Relaxed));
        clock
            .draining
            .store(self.gate.last.load(Ordering::Relaxed), Ordering::Release);
        true
    }

    pub(super) fn delivered(&mut self, frames: usize, clock: &SharedAudioAtomics) {
        match self.remaining {
            Some(tail) if frames > tail => {
                self.remaining = None;
                clock
                    .previous_frames
                    .store(clock.played_frames() + tail as u64, Ordering::Release);
                clock.sequence.fetch_add(1, Ordering::AcqRel);
                clock.set_played_frames((frames - tail) as u64);
                self.gate.state.store(DELIVERED, Ordering::Release);
            }
            _ => {
                self.remaining = self.remaining.map(|n| n - frames);
                clock.add_played_frames(frames as u64);
            }
        }
    }
}
