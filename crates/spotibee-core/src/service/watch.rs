use super::*;
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::Connection;
pub(super) mod signals;
use signals::{Excluded, Signal};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct RootStatus {
    pub id: i64,
    pub path: PathBuf,
    pub enabled: bool,
    pub last_scan_local: Option<String>,
    pub active: bool,
    pub pending: bool,
    pub paths: usize,
    pub full: bool,
    pub events: u64,
    pub running: bool,
    pub unavailable: bool,
    pub last: Option<ScanReport>,
    pub revision: Option<crate::ViewRevision>,
    pub passes: u64,
    pub error: Option<String>,
}

fn normalized(path: &Path) -> PathBuf {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    let path = PathBuf::from(path.to_string_lossy().to_lowercase());
    path
}

fn related(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn conflict(path: &Path) -> SpotibeeError {
    SpotibeeError::InvalidInput(format!("conflito com a raiz {}", path.display()))
}

// O cadastro e a verificação usam a mesma transação imediata. Inclusive em
// processos diferentes, nunca há dois donos habilitados para a mesma árvore.
pub(crate) fn ensure_owner(conn: &Connection, path: &Path) -> Result<()> {
    let key = normalized(path);
    let mut stmt = conn.prepare("SELECT path FROM library_roots")?;
    for entry in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let other = PathBuf::from(entry?);
        if other != path && related(&key, &normalized(&other)) {
            return Err(conflict(&other));
        }
    }
    Ok(())
}

impl LibraryService {
    pub fn root_statuses(&self) -> Result<Vec<RootStatus>> {
        let mut stmt = self.db.conn().prepare(
            "SELECT r.id,r.path,w.root_id IS NOT NULL,strftime('%d/%m/%Y %H:%M',r.last_scan_at,'unixepoch','localtime')
            FROM library_roots r LEFT JOIN watched_roots w ON w.root_id=r.id ORDER BY r.id",
        )?;
        let mut roots = stmt
            .query_map([], |r| {
                Ok(RootStatus {
                    id: r.get(0)?,
                    path: PathBuf::from(r.get::<_, String>(1)?),
                    enabled: r.get(2)?,
                    last_scan_local: r.get(3)?,
                    ..Default::default()
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let keys = roots
            .iter()
            .map(|r| normalized(&r.path))
            .collect::<Vec<_>>();
        for i in 0..roots.len() {
            if let Some(j) = (0..roots.len()).find(|&j| j != i && related(&keys[i], &keys[j])) {
                roots[i].error = Some(conflict(&roots[j].path).to_string());
            }
        }
        Ok(roots)
    }

    pub fn set_monitoring(&mut self, id: i64, enabled: bool) -> Result<()> {
        let tx = self
            .db
            .conn_mut()
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let path = tx.query_row("SELECT path FROM library_roots WHERE id=?1", [id], |r| {
            r.get::<_, String>(0)
        })?;
        if enabled {
            ensure_owner(&tx, Path::new(&path))?;
            tx.execute("INSERT OR IGNORE INTO watched_roots VALUES(?1)", [id])?;
        } else {
            tx.execute("DELETE FROM watched_roots WHERE root_id=?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// O cliente mantém a posse até a saída efetiva. A CLI não cria observadores.
    pub fn observe_roots(&self, wake: impl Fn() + Send + Sync + 'static) -> Result<RootObserver> {
        let mut observer = RootObserver {
            roots: self.root_statuses()?,
            sources: Vec::new(),
            pending: Vec::new(),
        };
        let wake = Arc::new(wake);
        let count = Arc::default();
        let exclude = Arc::new(Excluded::new(self));
        let all: Arc<Vec<_>> = Arc::new(
            observer
                .roots
                .iter()
                .filter(|r| r.enabled && r.error.is_none())
                .map(|r| (r.id, Arc::new(Signal::new(Arc::clone(&count)))))
                .collect(),
        );
        for root in &mut observer.roots {
            if !root.enabled || root.error.is_some() {
                continue;
            }
            let Some((_, dirty)) = all.iter().find(|(id, _)| *id == root.id) else {
                continue;
            };
            let dirty = dirty.clone();
            let exclude = exclude.clone();
            let all = all.clone();
            let signal = dirty.clone();
            let wake = wake.clone();
            let opened = (|| {
                if !root.path.is_dir() {
                    return Err(notify::Error::path_not_found());
                }
                let mut source = RecommendedWatcher::new(
                    move |event: notify::Result<notify::Event>| {
                        let now = Instant::now();
                        match event {
                            Ok(mut e) if !e.need_rescan() && !e.paths.is_empty() => {
                                if matches!(e.kind, EventKind::Access(_)) {
                                    return;
                                }
                                e.paths.retain(|p| !exclude.own(p));
                                if !e.paths.is_empty() && signal.record(now, &e.paths) {
                                    wake();
                                }
                            }
                            _ => {
                                let mut changed = false;
                                for (_, s) in all.iter() {
                                    changed |= s.record(now, &[]);
                                }
                                if changed {
                                    wake();
                                }
                            }
                        }
                    },
                    Config::default().with_follow_symlinks(false),
                )?;
                source.watch(&root.path, RecursiveMode::Recursive)?;
                Ok(source)
            })();
            match opened {
                Ok(source) => {
                    root.active = true;
                    observer.sources.push((root.id, source, dirty));
                }
                Err(err) => {
                    root.error = Some(format!("Monitoramento inativo · {err} · Atualize com F5"))
                }
            }
        }
        observer.populate();
        Ok(observer)
    }
}

#[derive(Clone)]
pub struct RootActivity {
    roots: Vec<RootStatus>,
    pending: Vec<(i64, Arc<Signal>)>,
}

impl RootActivity {
    pub fn status(&self) -> Vec<RootStatus> {
        status(&self.roots, &self.pending)
    }
}

pub struct RootObserver {
    roots: Vec<RootStatus>,
    sources: Vec<(i64, RecommendedWatcher, Arc<Signal>)>,
    pending: Vec<(i64, Arc<Signal>)>,
}

impl RootObserver {
    fn populate(&mut self) {
        for root in &self.roots {
            if !self.pending.iter().any(|(id, _)| *id == root.id) {
                let signal = self
                    .sources
                    .iter()
                    .find(|(id, _, _)| *id == root.id)
                    .map(|(_, _, s)| s.clone())
                    .unwrap_or_default();
                self.pending.push((root.id, signal));
            }
        }
    }

    pub(super) fn signal(&self, id: i64) -> Option<&Signal> {
        self.pending
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, s)| s.as_ref())
    }

    /// Uma importação só acrescenta raízes desativadas. Preserva as assinaturas
    /// existentes e os sinais chegados durante a leitura da outra pasta.
    pub fn reload_roots(&mut self, library: &LibraryService) -> Result<()> {
        self.roots = library.root_statuses()?;
        for root in &mut self.roots {
            root.active = self.sources.iter().any(|(id, _, _)| *id == root.id);
        }
        self.populate();
        Ok(())
    }

    pub fn next_delay(&self) -> Option<Duration> {
        let now = Instant::now();
        self.pending.iter().filter_map(|(_, s)| s.delay(now)).min()
    }

    pub fn take_due(&mut self) -> Option<i64> {
        let now = Instant::now();
        let i = self.pending.iter().position(|(_, s)| s.take(now))?;
        let id = self.pending[i].0;
        self.pending.rotate_left(i + 1);
        Some(id)
    }

    pub fn activity(&self) -> RootActivity {
        RootActivity {
            roots: self.roots.clone(),
            pending: self.pending.clone(),
        }
    }

    pub fn status(&self) -> Vec<RootStatus> {
        status(&self.roots, &self.pending)
    }
}

fn status(roots: &[RootStatus], pending: &[(i64, Arc<Signal>)]) -> Vec<RootStatus> {
    let mut result = roots.to_vec();
    for (id, dirty) in pending {
        if let Some(root) = result.iter_mut().find(|r| r.id == *id) {
            dirty.status(root);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferencia_por_id_reabre_e_volume_retorna() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let cfg = AppConfig::from_base_dir(tmp.path());
        let a = tmp.path().join("Álbuns");
        let b = tmp.path().join("B");
        std::fs::create_dir(&a)?;
        std::fs::create_dir(&b)?;
        let mut lib = LibraryService::open(&cfg)?;
        let id = lib
            .scan_directory(&a, ScanOptions::default(), |_| {})?
            .root_id;
        lib.scan_directory(&b, ScanOptions::default(), |_| {})?;
        assert!(lib.root_statuses()?.iter().all(|r| !r.enabled));
        lib.set_monitoring(id, true)?;
        drop(lib);
        let mut lib = LibraryService::open(&cfg)?;
        let off = tmp.path().join("offline");
        std::fs::rename(&a, &off)?;
        let obs = lib.observe_roots(|| {})?;
        assert!(
            obs.status()[0].enabled && !obs.status()[0].active && obs.status()[0].error.is_some()
        );
        drop(obs);
        std::fs::rename(&off, &a)?;
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let obs = lib.observe_roots(move || {
            let _ = tx.try_send(());
        })?;
        assert_eq!(obs.sources.len(), 1);
        assert!(obs.status()[0].active && !obs.status()[1].enabled);
        std::fs::write(a.join("nova.wav"), b"test")?;
        assert!(rx.recv_timeout(std::time::Duration::from_secs(3)).is_ok());
        assert!(obs.status()[0].pending);
        drop(obs);
        lib.set_monitoring(id, false)?;
        assert!(lib.observe_roots(|| {})?.sources.is_empty());
        assert_eq!(lib.root_statuses()?.len(), 2);
        Ok(())
    }

    #[test]
    fn suspende_sobreposicao_herdada_e_impede_prune() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let sub = tmp.path().join("a");
        std::fs::create_dir(&sub)?;
        let mut lib = LibraryService::open_in_memory(tmp.path().join("cache"))?;
        let id = lib
            .scan_directory(&sub, ScanOptions::default(), |_| {})?
            .root_id;
        lib.set_monitoring(id, true)?;
        #[cfg(unix)]
        {
            let alias = tmp.path().join("alias");
            std::os::unix::fs::symlink(&sub, &alias)?;
            assert_eq!(
                lib.scan_directory(&alias, ScanOptions::default(), |_| {})?
                    .root_id,
                id
            );
        }
        let old = library_repo::register_or_get_root(lib.db.conn(), tmp.path())?;
        assert!(lib.set_monitoring(old.id, true).is_err());
        let obs = lib.observe_roots(|| {})?;
        assert!(obs.status().iter().all(|r| !r.active && r.error.is_some()));
        assert!(
            lib.scan_directory(&sub, ScanOptions { prune: true }, |_| {})
                .is_err()
        );
        lib.set_monitoring(id, false)?;
        Ok(())
    }
}

#[test]
fn copia_wav_pausada_nao_substitui_versao_integra() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut lib = LibraryService::open_in_memory(tmp.path().join("art"))?;
    let path = tmp.path().join("a.wav");
    crate::audio::decoder::tests::write_wav(&path, 44100, 1.);
    lib.scan_directory(tmp.path(), ScanOptions::default(), |_| {})?;
    let size = path.metadata()?.len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_len(8192)?;
    let r = lib.refresh_roots(|_| {})?;
    assert_eq!(r.failed, 1);
    assert_eq!(
        lib.db
            .conn()
            .query_row("SELECT file_size FROM tracks", [], |r| r.get::<_, u64>(0))?,
        size
    );
    crate::audio::decoder::tests::write_wav(&path, 44100, 0.5);
    let r = lib.refresh_roots(|_| {})?;
    assert_eq!(r.updated, 1);
    assert!(r.elapsed >= std::time::Duration::from_millis(750));
    Ok(())
}

#[test]
fn sinais_reais_cache_capa_temporaria_e_pasta_renomeada() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let cfg = AppConfig::from_base_dir(tmp.path().join("dados"));
    let mut lib = LibraryService::open(&cfg)?;
    let folder = tmp.path().join("rock");
    std::fs::create_dir(&folder)?;
    let path = folder.join("a.wav");
    crate::audio::decoder::tests::write_wav(&path, 44100, 0.1);
    let id = lib
        .scan_directory(tmp.path(), ScanOptions::default(), |_| {})?
        .root_id;
    lib.set_monitoring(id, true)?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut obs = lib.observe_roots(move || {
        let _ = tx.try_send(());
    })?;
    let own = Excluded::new(&lib);
    for name in [
        "library.db",
        "library.db-wal",
        "library.db-shm",
        "library.db.scan-1.lock",
        "desktop.lock",
        "desktop.json.tmp",
        "artwork/1.png",
    ] {
        assert!(own.own(&tmp.path().join("dados").join(name)));
    }
    std::fs::write(cfg.artwork_cache_dir().join("test"), b"cache")?;
    let _ = std::fs::metadata(&path)?;
    assert!(rx.recv_timeout(Duration::from_millis(80)).is_err());
    let start = Instant::now();
    let temp = folder.join("sem-extensao");
    std::fs::write(&temp, crate::metadata::artwork::test_png(8))?;
    std::fs::rename(temp, folder.join("cover.png"))?;
    std::fs::remove_file(&path)?;
    crate::audio::decoder::tests::write_wav(&path, 44100, 0.2);
    std::fs::rename(&folder, tmp.path().join("nova"))?;
    assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
    while let Some(remaining) = obs.next_delay() {
        if remaining.is_zero() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(remaining);
    }
    assert_eq!(obs.take_due(), Some(id));
    assert_eq!(obs.take_due(), None);
    let r = lib.refresh_roots(|_| {})?;
    assert_eq!((r.scanned_files, r.failed, r.added), (1, 0, 1));
    let count = lib.db.conn().query_row(
        "SELECT count(*) FROM tracks WHERE is_missing=0 AND artwork_id IS NOT NULL",
        [],
        |r| r.get::<_, usize>(0),
    )?;
    assert_eq!(count, 1);
    assert_eq!(obs.next_delay(), None);
    eprintln!(
        "eventos {}, uma leitura de faixa, elapsed {:?}",
        obs.status()[0].events,
        start.elapsed()
    );
    Ok(())
}

#[test]
fn montagem_trocada_preserva_oito_mil_e_retorna() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("montagem");
    let offline = tmp.path().join("disco");
    std::fs::create_dir(&root)?;
    let mut lib = LibraryService::open_in_memory(tmp.path().join("cache"))?;
    lib.scan_directory(&root, ScanOptions::default(), |_| {})?;
    lib.db.conn().execute_batch("UPDATE library_roots SET last_scan_at=42;
        WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<8000)
        INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at,rating,play_count)
        SELECT i,1,i,1,1,'a',1,printf('A%02d',i),1000,'wav',1,1,80,4 FROM n;")?;
    lib.create_playlist("Teste", None)?;
    lib.add_track_to_playlist("Teste", 1)?;
    std::fs::rename(&root, &offline)?;
    std::fs::create_dir(&root)?;
    let r = lib.refresh_roots(|_| {})?;
    assert_eq!((r.missing, r.pruned, r.failed), (0, 0, 1));
    assert_eq!(
        lib.db
            .conn()
            .query_row("SELECT last_scan_at FROM library_roots", [], |r| r
                .get::<_, i64>(0))?,
        42
    );
    assert!(
        lib.scan_directory(&root, ScanOptions { prune: true }, |_| {})
            .is_err()
    );
    std::fs::remove_dir(&root)?;
    std::fs::rename(offline, &root)?;
    let r = lib.refresh_roots(|_| {})?;
    assert_eq!((r.missing, r.pruned, r.failed), (8000, 0, 0));
    assert!(r.elapsed >= Duration::from_millis(750));
    assert_eq!(
        lib.db.conn().query_row(
            "SELECT count(*) FROM tracks WHERE rating=80 AND play_count=4",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        8000
    );
    assert_eq!(lib.get_playlist_tracks("Teste")?.len(), 1);
    Ok(())
}

#[test]
fn interrupcao_apos_lote_conserva_so_confirmados_e_reagenda() -> Result<()> {
    use std::cell::Cell;
    let tmp = tempfile::tempdir()?;
    let cfg = AppConfig::from_base_dir(tmp.path().join("dados"));
    let mut lib = LibraryService::open(&cfg)?;
    let root = tmp.path().join("musica");
    std::fs::create_dir(&root)?;
    let a = root.join("a.wav");
    crate::audio::decoder::tests::write_wav(&a, 44100, 0.02);
    let id = lib
        .scan_directory(&root, ScanOptions::default(), |_| {})?
        .root_id;
    let mut other = LibraryService::open(&cfg)?;
    let mut obs = lib.observe_roots(|| {})?;
    lib.db
        .conn()
        .execute("UPDATE library_roots SET last_scan_at=42", [])?;
    let a = root.join("nova.wav");
    crate::audio::decoder::tests::write_wav(&a, 44100, 0.04);
    for i in 1..=254 {
        std::fs::hard_link(&a, root.join(format!("{i}.wav")))?;
    }
    let stop = Cell::new(false);
    let r = lib.refresh_observed(
        Some(&obs),
        Some(id),
        || stop.get(),
        |p| {
            if p.scanned_files == 251 {
                stop.set(true);
            }
        },
    )?;
    assert_eq!(r.failed, 1);
    let status = obs.status();
    assert_eq!(status[0].passes, 1);
    assert_eq!(status[0].revision, Some(other.view_revision()?));
    let partial = status[0].last.as_ref().ok_or(SpotibeeError::Busy)?;
    assert_eq!(partial.added + partial.unchanged, 250);
    assert_eq!(partial.failed, 1);
    assert_eq!(
        other.db.conn().query_row(
            "SELECT count(*) FROM tracks WHERE scan_generation=2",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        250
    );
    assert_eq!(
        other
            .db
            .conn()
            .query_row("SELECT last_scan_at FROM library_roots", [], |r| r
                .get::<_, i64>(0))?,
        42
    );
    let lock = crate::scanner::lock_root(&other.db, id)?;
    assert_eq!(
        lib.refresh_observed(Some(&obs), None, || false, |_| {})?
            .failed,
        1
    );
    assert!(obs.next_delay().is_some());
    drop(lock);
    let signal = obs.signal(id).ok_or(SpotibeeError::Busy)?;
    let r = other.refresh_observed(
        Some(&obs),
        Some(id),
        || false,
        |p| {
            if p.scanned_files == 5 {
                for _ in 0..10 {
                    signal.record(Instant::now() - Duration::from_secs(1), &[]);
                }
            }
        },
    )?;
    assert_eq!(r.failed, 1);
    assert_eq!(obs.take_due(), Some(id));
    assert_eq!(obs.take_due(), None);
    assert_eq!(
        lib.refresh_observed(Some(&obs), Some(id), || false, |_| {})?
            .failed,
        0
    );
    assert_eq!(other.count_tracks("")?, 256);
    Ok(())
}

#[test]
fn troca_no_meio_da_leitura_e_confirmacao_legada() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("raiz");
    let offline = tmp.path().join("outra");
    std::fs::create_dir(&root)?;
    let mut lib = LibraryService::open_in_memory(tmp.path().join("cache"))?;
    crate::audio::decoder::tests::write_wav(&root.join("a.wav"), 44100, 0.03);
    lib.scan_directory(&root, ScanOptions::default(), |_| {})?;
    lib.db
        .conn()
        .execute_batch("DELETE FROM root_origins; UPDATE library_roots SET last_scan_at=42;")?;
    assert_eq!(lib.refresh_roots(|_| {})?.unchanged, 1);
    lib.db.conn().execute_batch("DELETE FROM root_origins;UPDATE tracks SET full_hash=NULL; UPDATE library_roots SET last_scan_at=42;")?;
    assert_eq!(lib.refresh_roots(|_| {})?.failed, 1);
    lib.confirm_root(&root)?;
    let mut replaced = false;
    let r = lib.refresh_roots(|_| {
        replaced = std::fs::rename(&root, &offline).is_ok() && std::fs::create_dir(&root).is_ok();
        if replaced {
            crate::audio::decoder::tests::write_wav(&root.join("a.wav"), 48000, 0.1);
        }
    })?;
    assert!(replaced);
    assert!(r.failed > 0);
    assert_eq!(
        lib.db
            .conn()
            .query_row("SELECT last_scan_at FROM library_roots", [], |r| r
                .get::<_, i64>(0))?,
        42
    );
    Ok(())
}

#[test]
fn revisao_muda_com_capa_externa_mas_nao_com_passagem_identica() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut lib = LibraryService::open_in_memory(tmp.path().join("cache"))?;
    crate::audio::decoder::tests::write_wav(&tmp.path().join("a.wav"), 44100, 0.1);
    let scan =
        |l: &mut LibraryService| l.scan_directory(tmp.path(), ScanOptions::default(), |_| {});
    scan(&mut lib)?;
    let old = lib.view_revision()?;
    std::fs::write(
        tmp.path().join("cover.png"),
        crate::metadata::artwork::test_png(1),
    )?;
    assert_eq!(scan(&mut lib)?.updated, 1);
    let new = lib.view_revision()?;
    assert_ne!(old, new);
    assert_eq!(scan(&mut lib)?.unchanged, 1);
    assert_eq!(new, lib.view_revision()?);
    Ok(())
}
