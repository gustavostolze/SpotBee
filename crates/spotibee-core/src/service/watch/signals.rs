use super::*;
use std::collections::HashSet;
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

const LOCAL: usize = 1024;
const GLOBAL: usize = 4096;
const QUIET: Duration = Duration::from_millis(750);
const LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Burst {
    first: Option<Instant>,
    last: Option<Instant>,
    paths: HashSet<PathBuf>,
    full: bool,
    retries: u8,
    retry: Option<Instant>,
}

impl Burst {
    fn deadline(&self) -> Option<Instant> {
        self.first
            .zip(self.last)
            .map(|(first, last)| (first + LIMIT).min(last + QUIET))
            .or(self.retry)
    }
    fn record(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
        self.retries = 0;
        self.retry = None;
    }
}

#[derive(Default)]
pub(in crate::service) struct Signal {
    state: Mutex<Burst>,
    lost: AtomicBool,
    events: AtomicU64,
    count: Arc<AtomicUsize>,
    publication: Mutex<RootStatus>,
}

impl Signal {
    pub fn new(count: Arc<AtomicUsize>) -> Self {
        Self {
            count,
            ..Self::default()
        }
    }

    fn clear(&self, s: &mut Burst) {
        self.count.fetch_sub(s.paths.len(), Ordering::Relaxed);
        s.paths.clear();
    }

    // O produtor não espera pelo consumidor. A perda de detalhe obriga
    // uma revisão integral, inclusive quando a raiz é desconhecida.
    pub fn record(&self, now: Instant, paths: &[PathBuf]) -> bool {
        self.events.fetch_add(1, Ordering::AcqRel);
        let Ok(mut s) = self.state.try_lock() else {
            return !self.lost.swap(true, Ordering::AcqRel);
        };
        let wake = s.first.is_none();
        s.record(now);
        if paths.is_empty() {
            s.full = true;
            self.clear(&mut s);
        }
        for path in paths {
            if s.full {
                break;
            }
            if s.paths.contains(path) {
                continue;
            }
            if self.count.fetch_add(1, Ordering::Relaxed) >= GLOBAL || s.paths.len() >= LOCAL {
                self.count.fetch_sub(1, Ordering::Relaxed);
                self.clear(&mut s);
                s.full = true;
                break;
            }
            s.paths.insert(path.clone());
        }
        wake
    }

    fn read(&self, now: Instant) -> MutexGuard<'_, Burst> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.lost.swap(false, Ordering::AcqRel) {
            s.record(now);
            s.full = true;
            self.clear(&mut s);
        }
        s
    }

    pub fn version(&self) -> u64 {
        self.events.load(Ordering::Acquire)
    }

    pub fn begin(&self) {
        self.publication
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running = true;
    }

    pub fn publish(&self, r: &ScanReport, revision: Option<crate::ViewRevision>, offline: bool) {
        let mut p = self.publication.lock().unwrap_or_else(|e| e.into_inner());
        p.last = Some(r.clone());
        p.revision = revision;
        p.running = false;
        p.unavailable = offline;
        p.passes += 1;
    }

    pub fn status(&self, root: &mut RootStatus) {
        let p = self.publication.lock().unwrap_or_else(|e| e.into_inner());
        root.passes = p.passes;
        root.running = p.running;
        root.last = p.last.clone();
        root.revision = p.revision;
        root.unavailable = p.unavailable;
        if root.unavailable {
            root.active = false;
        }
        if let Some(msg) = root.last.as_ref().and_then(|r| r.first_error.as_ref()) {
            root.error = Some(msg.clone());
        }
        drop(p);
        let s = self.read(Instant::now());
        root.pending = s.deadline().is_some() || s.retries > 3;
        root.paths = s.paths.len();
        root.full = s.full;
        root.events = self.version();
        if s.retries > 3 {
            root.error = Some("Verificação pendente · tente F5".into());
        }
    }

    pub fn delay(&self, now: Instant) -> Option<Duration> {
        self.read(now)
            .deadline()
            .map(|d| d.saturating_duration_since(now))
    }

    pub fn take(&self, now: Instant) -> bool {
        let mut s = self.read(now);
        if !s.deadline().is_some_and(|d| d <= now) {
            return false;
        }
        self.clear(&mut s);
        s.full = false;
        s.first = None;
        s.last = None;
        s.retry = None;
        true
    }

    pub fn busy(&self) {
        let now = Instant::now();
        let mut s = self.read(now);
        s.retry = Some(now + Duration::from_secs(2));
    }

    pub fn finish(&self, now: Instant, complete: bool) {
        let mut s = self.read(now);
        if complete {
            s.retries = 0;
            return;
        }
        if s.first.is_some() {
            return;
        }
        s.retries = s.retries.saturating_add(1);
        s.retry = [1, 2, 4]
            .get(usize::from(s.retries - 1))
            .map(|&n| now + Duration::from_secs(n));
    }
}

pub(super) struct Excluded {
    cache: PathBuf,
    originals: PathBuf,
    db: Option<PathBuf>,
}
impl Excluded {
    pub fn new(lib: &LibraryService) -> Self {
        Self {
            cache: normalized(&lib.artwork_cache_dir),
            originals: normalized(&lib.originals),
            db: lib
                .db
                .conn()
                .path()
                .filter(|p| !p.is_empty())
                .map(|p| normalized(Path::new(p))),
        }
    }

    pub fn own(&self, path: &Path) -> bool {
        #[cfg(windows)]
        let path_owned = PathBuf::from(path.to_string_lossy().to_lowercase());
        #[cfg(windows)]
        let path = path_owned.as_path();
        if path.starts_with(&self.cache) || path.starts_with(&self.originals) {
            return true;
        }
        let Some(db) = &self.db else { return false };
        if path.parent() != db.parent() {
            return false;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let base = db.file_name().unwrap_or_default().to_string_lossy();
        matches!(
            &*name,
            "desktop.json" | "desktop.json.tmp" | "desktop.lock" | "desktop.port"
        ) || name.starts_with(".desktop.json-")
            || name.strip_prefix(&*base).is_some_and(|suffix| {
                matches!(suffix, "" | "-wal" | "-shm" | "-journal")
                    || (suffix.starts_with(".scan-") && suffix.ends_with(".lock"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rajada_dez_mil_e_limites() {
        let now = Instant::now();
        let all = Arc::new(AtomicUsize::default());
        let signals = (0..5).map(|_| Signal::new(all.clone())).collect::<Vec<_>>();
        let mut max = 0;
        let mut wakes = 0;
        for i in 0..10000 {
            wakes += usize::from(signals[i % 5].record(now, &[PathBuf::from(i.to_string())]));
            max = max.max(all.load(Ordering::Relaxed));
        }
        assert_eq!((wakes, max), (5, GLOBAL));
        for s in &signals {
            assert!(s.read(now).full);
            assert!(s.take(now + QUIET));
            assert!(!s.take(now + LIMIT));
        }
        eprintln!(
            "10000 eventos, {wakes} pedidos, pico {max} caminhos, elapsed {:?}",
            now.elapsed()
        );
    }

    #[test]
    fn prazos_independentes_perda_e_tres_tentativas() {
        let t = Instant::now();
        let a = Signal::default();
        let b = Signal::default();
        let p = PathBuf::from("temp");
        for i in [0, 200, 600] {
            a.record(t + Duration::from_millis(i), std::slice::from_ref(&p));
        }
        assert_eq!(a.read(t).paths.len(), 1);
        assert_eq!(a.delay(t), Some(Duration::from_millis(1350)));
        for i in 0..=10 {
            b.record(t + Duration::from_millis(500 * i), &[]);
        }
        assert_eq!(b.delay(t), Some(LIMIT));
        assert!(a.take(t + LIMIT));
        let guard = a.read(t);
        assert!(a.record(t + LIMIT, &[]));
        drop(guard);
        assert!(a.read(t + LIMIT).full);
        let mut now = t + LIMIT + QUIET;
        assert!(a.take(now));
        for secs in [1, 2, 4] {
            a.finish(now, false);
            now += Duration::from_secs(secs);
            assert!(a.take(now));
        }
        a.finish(now, false);
        assert_eq!(a.delay(now), None);
        assert!(a.record(now, &[]));
        assert!(a.take(now + QUIET));
    }
}
