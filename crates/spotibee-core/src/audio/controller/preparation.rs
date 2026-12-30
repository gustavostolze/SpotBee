//! O leitor da fila resolve as identidades. Uma única tarefa de disco por
//! controlador mantém o decoder privado até a segunda consulta, perto do fim.
use super::*;
use crate::{NextOccurrence, metadata::hash::compute_partial_hash, scanner::modified_time_ns};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const MAX_FRAMES: usize = 16384;
const MAX_SAMPLES: usize = 65536;
const MAX_PACKETS: usize = 4;

#[derive(PartialEq)]
struct Stamp {
    size: i64,
    modified: i64,
    hash: String,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

fn stamp(track: &TrackSummary) -> Result<Stamp> {
    let path = &track.path;
    let meta = path.metadata()?;
    if track.is_missing || !meta.is_file() {
        return Err(SpotibeeError::NotFound(track.title.clone()));
    }
    let (size, hash) = compute_partial_hash(path)?;
    Ok(Stamp {
        size,
        hash,
        modified: modified_time_ns(&meta),
        #[cfg(unix)]
        identity: {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
        },
    })
}

pub(super) struct Prepared {
    pub target: NextOccurrence,
    pub decoder: AudioDecoder,
    pub samples: Vec<f32>,
    pub end: bool,
}

impl Prepared {
    fn read(target: NextOccurrence, cancelled: &AtomicBool) -> Result<(Self, Stamp)> {
        let track = &target.track;
        let signature = stamp(track)?;
        if cancelled.load(Ordering::Acquire) {
            return Err(SpotibeeError::Busy);
        }
        let mut decoder = AudioDecoder::open(&track.path, track.duration_ms)?;
        let mut samples = Vec::new();
        let mut end = false;
        let mut spec = None;
        for _ in 0..MAX_PACKETS {
            if cancelled.load(Ordering::Acquire) {
                return Err(SpotibeeError::Busy);
            }
            match decoder.decode_bounded(&mut samples, MAX_FRAMES, MAX_SAMPLES)? {
                DecodeOutcome::Pending => continue,
                DecodeOutcome::Eof => {
                    end = true;
                    break;
                }
                DecodeOutcome::Samples => {
                    let current = decoder.spec();
                    if spec.replace(current).is_some_and(|s| s != current) {
                        return Err(SpotibeeError::Busy);
                    }
                    if samples.len() / usize::from(current.channels) >= 4096 {
                        break;
                    }
                }
            }
        }
        if samples.is_empty() || signature != stamp(track)? {
            return Err(SpotibeeError::Busy);
        }
        Ok((
            Self {
                target,
                decoder,
                samples,
                end,
            },
            signature,
        ))
    }
}

struct Slot(Arc<AtomicBool>);
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Task {
    cancel: Arc<AtomicBool>,
    check: Option<Sender<mpsc::Receiver<preview::PreviewResult>>>,
    result: mpsc::Receiver<Option<Prepared>>,
    read: Arc<AtomicU64>,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(super) struct Preparation {
    busy: Arc<AtomicBool>,
    task: Option<Task>,
    checked: Option<Prepared>,
    pub(super) done: bool,
    lead_ms: u64,
}

impl Preparation {
    pub fn pending(&self) -> bool {
        self.task.is_some()
    }

    pub fn cancel(&mut self) {
        self.task = None;
        self.checked = None;
        self.done = false;
    }

    pub fn take(&mut self) -> Option<Prepared> {
        let prepared = self.checked.take()?;
        self.cancel();
        Some(prepared)
    }

    #[cfg(test)]
    pub fn ready(&self) -> bool {
        self.task
            .as_ref()
            .is_some_and(|t| t.read.load(Ordering::Acquire) > 0)
    }

    fn start(&mut self, first: mpsc::Receiver<preview::PreviewResult>) {
        let slot = Slot(self.busy.clone());
        slot.0.store(true, Ordering::Release);
        let (send, result) = mpsc::channel();
        let (check, confirm) = mpsc::channel::<mpsc::Receiver<preview::PreviewResult>>();
        let cancel = Arc::<AtomicBool>::default();
        let stopped = cancel.clone();
        let read = Arc::<AtomicU64>::default();
        let ready = read.clone();
        let started = Instant::now();
        let spawned = thread::Builder::new()
            .name("spotibee-prepare".into())
            .spawn(move || {
                let _slot = slot;
                let work = || {
                    let target = first.recv_timeout(Duration::from_secs(2)).ok()?.ok()??;
                    if stopped.load(Ordering::Acquire) {
                        return None;
                    }
                    let (p, signature) = Prepared::read(target, &stopped).ok()?;
                    ready.store(
                        (started.elapsed().as_millis() as u64).max(1),
                        Ordering::Release,
                    );
                    let second = confirm
                        .recv()
                        .ok()?
                        .recv_timeout(Duration::from_secs(2))
                        .ok()?
                        .ok()??;
                    if stopped.load(Ordering::Acquire)
                        || p.target != second
                        || signature != stamp(&second.track).ok()?
                    {
                        return None;
                    }
                    Some(p)
                };
                let _ = send.send(work());
            });
        if spawned.is_err() {
            self.done = true;
            return;
        }
        self.task = Some(Task {
            cancel,
            check: Some(check),
            result,
            read,
        });
    }
}

impl AudioWorker {
    fn prediction(&mut self) -> mpsc::Receiver<preview::PreviewResult> {
        let (tx, rx) = mpsc::channel();
        self.preview(tx);
        rx
    }

    pub(super) fn prepare_next(&mut self) {
        if self.preparation.done
            || self.output.is_none()
            || self.navigation.as_ref().is_some_and(|n| n.pending > 0)
        {
            return;
        }
        if self.preparation.task.is_none() {
            if self.preparation.busy.load(Ordering::Acquire) || self.event_tx.saturated() {
                return;
            }
            if !self.decoder_eof
                && let (Some(d), Some(o)) = (&self.decoder, &self.output)
            {
                let duration = d.spec().duration_ms;
                let reserve = (o.capacity - o.producer.slots()) as u64 * 1000
                    / u64::from(o.sample_rate)
                    / u64::from(o.channels);
                let lead = self.preparation.lead_ms.clamp(1000, 10000) + reserve;
                if reserve == 0 || duration.saturating_sub(self.current_position_ms()) > lead {
                    return;
                }
            }
            let first = self.prediction();
            self.preparation.start(first);
            return;
        }
        let Some(task) = &mut self.preparation.task else {
            return;
        };
        if self.decoder_eof
            && task.read.load(Ordering::Acquire) > 0
            && let Some(sender) = task.check.take()
        {
            let elapsed = task.read.load(Ordering::Acquire);
            self.preparation.lead_ms = elapsed.saturating_mul(4);
            let _ = sender.send(self.prediction());
            return;
        }
        match task.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(p) => self.preparation.checked = p,
            Err(TryRecvError::Disconnected) => {}
        }
        self.preparation.done = true;
        self.preparation.task = None;
    }
}
