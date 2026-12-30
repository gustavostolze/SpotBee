use super::*;
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use rusqlite::Connection;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Default)]
pub struct RootStatus {
    pub id: i64,
    pub path: PathBuf,
    pub enabled: bool,
    pub active: bool,
    pub pending: bool,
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
            "SELECT r.id,r.path,w.root_id IS NOT NULL
            FROM library_roots r LEFT JOIN watched_roots w ON w.root_id=r.id ORDER BY r.id",
        )?;
        let mut roots = stmt
            .query_map([], |r| {
                Ok(RootStatus {
                    id: r.get(0)?,
                    path: PathBuf::from(r.get::<_, String>(1)?),
                    enabled: r.get(2)?,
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
        };
        let wake = Arc::new(wake);
        for root in &mut observer.roots {
            if !root.enabled || root.error.is_some() {
                continue;
            }
            let dirty = Arc::new(AtomicBool::default());
            let signal = dirty.clone();
            let wake = wake.clone();
            let opened = (|| {
                if !root.path.is_dir() {
                    return Err(notify::Error::path_not_found());
                }
                let mut source = RecommendedWatcher::new(
                    move |event: notify::Result<notify::Event>| {
                        if !matches!(event,Ok(ref e) if matches!(e.kind,EventKind::Access(_)))
                            && !signal.swap(true, Ordering::Release)
                        {
                            wake();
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
        Ok(observer)
    }
}

pub struct RootObserver {
    roots: Vec<RootStatus>,
    sources: Vec<(i64, RecommendedWatcher, Arc<AtomicBool>)>,
}

impl RootObserver {
    /// Uma importação só acrescenta raízes desativadas. Preserva as assinaturas
    /// existentes e os sinais chegados durante a leitura da outra pasta.
    pub fn reload_roots(&mut self, library: &LibraryService) -> Result<()> {
        self.roots = library.root_statuses()?;
        for root in &mut self.roots {
            root.active = self.sources.iter().any(|(id, _, _)| *id == root.id);
        }
        Ok(())
    }

    pub fn status(&self) -> Vec<RootStatus> {
        let mut roots = self.roots.clone();
        for (id, _, dirty) in &self.sources {
            if let Some(root) = roots.iter_mut().find(|r| r.id == *id) {
                root.pending = dirty.load(Ordering::Acquire);
            }
        }
        roots
    }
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
