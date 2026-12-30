pub(crate) mod origin;
mod stability;
use crate::service::verification::signature;
use rusqlite::{OptionalExtension, params};
use std::fs;
use std::path::Path;
use std::time::{Instant, UNIX_EPOCH};

use tracing::{info, warn};
use walkdir::WalkDir;

use crate::db::Database;
use crate::db::library_repo::{
    ArtworkRecordInput, ScannedTrackInput, find_existing_track_meta, next_scan_generation,
    reconcile_missing, register_or_get_root, touch_track_generation, update_external_artwork,
    update_root_last_scan, upsert_scanned_track,
};
use crate::error::{Result, SpotibeeError};
use crate::metadata::artwork::FolderArtwork;
use crate::metadata::hash::compute_partial_hash;
use crate::metadata::{extract_with_folder_artwork, is_supported_audio_file};
use crate::model::{ScanProgress, ScanReport};

const BATCH_SIZE: usize = 250;

/// Opções para execução do scanner incremental.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScanOptions {
    /// Quando `true`, remove definitivamente do banco arquivos que sumiram do disco.
    /// Quando `false`, apenas marca `is_missing = 1` preservando playlists e estatísticas.
    pub prune: bool,
}

enum PendingAction {
    Touch {
        track_id: i64,
        updated_mtime_ns: Option<i64>,
    },
    Artwork {
        track_id: i64,
        mtime_ns: i64,
        artwork: Option<ArtworkRecordInput>,
    },
    Upsert {
        existing_id: Option<i64>,
        input: Box<ScannedTrackInput>,
    },
}

/// Scanner incremental lazy que mantém o SQLite e o índice FTS5 sincronizados com o disco.
pub struct LibraryScanner<'a> {
    automatic: bool,
    pub(crate) committed: ScanReport,
    proceed: &'a dyn Fn() -> bool,
    origin: Option<origin::Origin>,
    db: &'a mut Database,
    artwork_cache_dir: &'a Path,
}

impl<'a> LibraryScanner<'a> {
    pub fn new(db: &'a mut Database, artwork_cache_dir: &'a Path) -> Self {
        Self {
            automatic: false,
            committed: ScanReport::default(),
            proceed: &|| true,
            origin: None,
            db,
            artwork_cache_dir,
        }
    }

    pub(crate) fn automatic(mut self, proceed: &'a dyn Fn() -> bool) -> Self {
        self.proceed = proceed;
        self.automatic = true;
        self
    }

    /// Executa a varredura incremental de `root_path` com commits em lote e callback opcional de progresso.
    pub fn scan<F>(
        &mut self,
        root_path: &Path,
        options: ScanOptions,
        mut on_progress: F,
    ) -> Result<ScanReport>
    where
        F: FnMut(ScanProgress),
    {
        if !root_path.is_dir() {
            return Err(SpotibeeError::InvalidInput(format!(
                "diretório de biblioteca não existe ou não é pasta: '{}'",
                root_path.display()
            )));
        }

        let canonical_root = fs::canonicalize(root_path)?;
        if self.automatic && canonical_root != root_path {
            return Err(SpotibeeError::Offline(root_path.display().to_string()));
        }
        let started = Instant::now();

        let tx = self
            .db
            .conn_mut()
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        crate::service::watch::ensure_owner(&tx, &canonical_root)?;
        let root = register_or_get_root(&tx, &canonical_root)?;
        tx.commit()?;
        // O bloqueio do SO cobre todos os lotes e é liberado mesmo se o processo cair.
        let _scan_lock = lock_root(self.db, root.id)?;
        self.origin = Some(origin::Origin::bind(
            self.db.conn(),
            root.id,
            &canonical_root,
        )?);
        let generation = next_scan_generation(self.db.conn(), root.id)?;

        info!(
            root_id = root.id,
            path = %canonical_root.display(),
            generation,
            prune = options.prune,
            "iniciando varredura incremental"
        );

        self.committed = ScanReport {
            root_id: root.id,
            ..Default::default()
        };
        let mut report = ScanReport {
            root_id: root.id,
            ..ScanReport::default()
        };
        let mut batch: Vec<PendingAction> = Vec::with_capacity(BATCH_SIZE);
        let mut folder = FolderArtwork::default();
        let mut checked_folder = None;
        if self.automatic {
            stability::observe(self.db.conn(), &canonical_root, self.proceed)?;
        }
        self.db.conn().execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS proposed_moves(path TEXT UNIQUE,old_id INTEGER,stamp INTEGER,size INTEGER,partial TEXT,digest TEXT);
             CREATE INDEX IF NOT EXISTS temp.proposed_id ON proposed_moves(old_id);
             DELETE FROM proposed_moves;")?;

        for entry in WalkDir::new(&canonical_root).follow_links(false) {
            continuing(self.proceed)?;
            let entry = match entry {
                Ok(e) => e,
                Err(err) => {
                    warn!(error = %err, "falha ao acessar entrada durante varredura");
                    report.first_error.get_or_insert_with(|| err.to_string());
                    report.failed += 1;
                    continue;
                }
            };

            if !entry.file_type().is_file() {
                continue;
            }

            let path = entry.path();
            if !is_supported_audio_file(path) {
                continue;
            }

            report.scanned_files += 1;
            on_progress(ScanProgress {
                scanned_files: report.scanned_files,
                current_path: path.to_path_buf(),
            });

            let mut classify = || -> Result<_> {
                if self.automatic && checked_folder.as_deref() != path.parent() {
                    stability::cover(self.db.conn(), path)?;
                    checked_folder = path.parent().map(Path::to_owned);
                }
                self.classify_file(root.id, generation, path, &mut folder)
            };
            match classify() {
                Ok(None) => continue,
                Ok(Some((action, outcome))) => {
                    match outcome {
                        FileOutcome::Added => report.added += 1,
                        FileOutcome::Updated => report.updated += 1,
                        FileOutcome::Unchanged => report.unchanged += 1,
                    }
                    batch.push(action);
                }
                Err(err) => {
                    warn!(path = %path.display(), error = %err, "arquivo ignorado por erro de leitura");
                    report.first_error.get_or_insert_with(|| match &err {
                        SpotibeeError::Metadata { .. } => err.to_string(),
                        _ => format!("{}: {err}", path.display()),
                    });
                    report.failed += 1;
                }
            }

            if batch.len() >= BATCH_SIZE {
                self.flush_batch(root.id, generation, &mut batch)?;
                self.committed = report.clone();
            }
        }

        if !batch.is_empty() {
            self.flush_batch(root.id, generation, &mut batch)?;
            self.committed = report.clone();
        }

        self.check()?;
        if report.failed == 0 {
            self.finish_moves(root.id, generation, &mut report)?;
        }
        if report.scanned_files == 0
            && report.failed == 0
            && self.db.conn().query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE root_id=?1 AND is_missing=0)",
                [root.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            stable_wait(self.proceed)?;
            for entry in WalkDir::new(&canonical_root).follow_links(false) {
                continuing(self.proceed)?;
                let item = entry.map_err(|err| SpotibeeError::Offline(err.to_string()))?;
                if item.file_type().is_file() && is_supported_audio_file(item.path()) {
                    return Err(SpotibeeError::Offline("árvore em alteração".into()));
                }
            }
        }
        self.check()?;

        // Uma entrada não visitada pode estar apenas inacessível. Só reconciliar
        // e registrar a conclusão se toda a raiz tiver sido lida com sucesso.
        let (missing, pruned) = if report.failed > 0 {
            warn!(
                root_id = root.id,
                "varredura incompleta, reconciliação de ausentes suspensa"
            );
            (0, 0)
        } else {
            let tx = self.db.conn_mut().transaction()?;
            let counts = reconcile_missing(&tx, root.id, generation, options.prune)?;
            update_root_last_scan(&tx, root.id)?;
            check_origin(self.origin.as_ref(), self.proceed)?;
            tx.commit()?;
            counts
        };

        report.missing = missing;
        report.pruned = pruned;
        report.elapsed = started.elapsed();

        info!(
            root_id = root.id,
            scanned = report.scanned_files,
            added = report.added,
            updated = report.updated,
            moved = report.moved,
            unchanged = report.unchanged,
            missing = report.missing,
            pruned = report.pruned,
            failed = report.failed,
            elapsed_ms = report.elapsed.as_millis(),
            "varredura incremental concluída"
        );

        Ok(report)
    }

    fn check(&self) -> Result<()> {
        check_origin(self.origin.as_ref(), self.proceed)
    }

    fn classify_file(
        &self,
        root_id: i64,
        generation: i64,
        path: &Path,
        folder: &mut FolderArtwork,
    ) -> Result<Option<(PendingAction, FileOutcome)>> {
        let meta = fs::metadata(path)?;
        let file_size = i64::try_from(meta.len()).unwrap_or(i64::MAX);
        let mtime_ns = modified_time_ns(&meta);

        let existing = find_existing_track_meta(self.db.conn(), path)?;
        if self.automatic
            && !existing
                .as_ref()
                .is_some_and(|t| t.file_size == file_size && t.mtime_ns == mtime_ns)
        {
            stability::audio(self.db.conn(), path, &meta)?;
        }
        let (existing_id, outcome, hashed_size, content_hash) = if let Some(track) = existing {
            if track.root_id != root_id {
                return Err(SpotibeeError::InvalidInput(format!(
                    "faixa já indexada por outra raiz: {}",
                    path.display()
                )));
            }
            let same_stat = track.file_size == file_size && track.mtime_ns == mtime_ns;
            let (size, hash, unchanged) = if same_stat {
                (file_size, track.content_hash, true)
            } else {
                let (size, hash) = compute_partial_hash(path)?;
                (size, hash, false)
            };
            // Capas de bancos antigos têm origem desconhecida. Nesse caso,
            // reler as tags uma vez antes de aceitar alterações na pasta.
            if unchanged && let Some(embedded) = track.artwork_embedded {
                if !embedded {
                    let artwork = folder.external(path, self.artwork_cache_dir)?;
                    if artwork.map(|a| &a.hash) != track.artwork_hash.as_ref() {
                        return Ok(Some((
                            PendingAction::Artwork {
                                track_id: track.id,
                                mtime_ns,
                                artwork: artwork.cloned(),
                            },
                            FileOutcome::Updated,
                        )));
                    }
                }
                return Ok(Some((
                    PendingAction::Touch {
                        track_id: track.id,
                        updated_mtime_ns: (!same_stat).then_some(mtime_ns),
                    },
                    FileOutcome::Unchanged,
                )));
            }
            (Some(track.id), FileOutcome::Updated, size, hash)
        } else {
            let (size, hash) = compute_partial_hash(path)?;
            let conn = self.db.conn();
            let possible:bool=conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE root_id=?1 AND content_hash=?2 AND file_size=?3
                 AND scan_generation<?4 AND full_hash IS NOT NULL)",params![root_id,hash,size,generation],|r|r.get(0))?;
            if possible
                && let Some(digest) = signature(path, size, mtime_ns, || {
                    continuing(self.proceed)?;
                    Ok(true)
                })?
            {
                let old=conn.query_row(
                    "SELECT min(id) FROM tracks WHERE root_id=?1 AND full_hash=?2 HAVING count(*)=1",
                    params![root_id,digest], |r| r.get::<_,i64>(0)).optional()?;
                if let Some(old) = old {
                    conn.execute(
                        "INSERT INTO proposed_moves VALUES(?1,?2,?3,?4,?5,?6)",
                        params![path.to_string_lossy(), old, mtime_ns, size, hash, digest],
                    )?;
                    return Ok(None);
                }
            }
            (None, FileOutcome::Added, size, hash)
        };

        // Uma mudança de caminho afeta o título derivado do nome e a capa externa.
        let scanned = extract_with_folder_artwork(
            path,
            hashed_size,
            mtime_ns,
            content_hash,
            self.artwork_cache_dir,
            folder,
        )?;
        let end = path.metadata()?;
        if modified_time_ns(&end) != mtime_ns || end.len() != meta.len() {
            return Err(SpotibeeError::InvalidInput(
                "Arquivo alterado durante a leitura".into(),
            ));
        }
        Ok(Some((
            PendingAction::Upsert {
                existing_id,
                input: Box::new(scanned),
            },
            outcome,
        )))
    }

    // Só após descobrir todas as cópias é possível confirmar uma sucessora.
    fn finish_moves(&mut self, root: i64, generation: i64, report: &mut ScanReport) -> Result<()> {
        let mut cursor = 0;
        loop {
            let mut stmt = self.db.conn().prepare(
                "SELECT p.rowid,p.path,p.old_id,p.stamp,p.size,p.partial,p.digest,t.path,
                 t.scan_generation<?2 AND t.full_hash=p.digest AND NOT EXISTS
                 (SELECT 1 FROM proposed_moves x WHERE x.old_id=p.old_id AND x.rowid!=p.rowid)
                 FROM proposed_moves p JOIN tracks t ON t.id=p.old_id
                 WHERE p.rowid>?1 ORDER BY p.rowid LIMIT 250",
            )?;
            let mut rows = stmt.query(params![cursor, generation])?;
            let mut batch = Vec::new();
            while let Some(r) = rows.next()? {
                cursor = r.get(0)?;
                let path = std::path::PathBuf::from(r.get::<_, String>(1)?);
                let old: i64 = r.get(2)?;
                let stamp = r.get(3)?;
                let size = r.get(4)?;
                let hash = r.get(5)?;
                let digest: String = r.get(6)?;
                let absent = !Path::new(&r.get::<_, String>(7)?).try_exists()?;
                let unique = r.get::<_, bool>(8)?;
                if signature(&path, size, stamp, || {
                    continuing(self.proceed)?;
                    Ok(true)
                })?
                .as_ref()
                    != Some(&digest)
                {
                    return Err(SpotibeeError::InvalidInput(
                        "Arquivo alterado durante a varredura".into(),
                    ));
                }
                let input = crate::metadata::extract_track_metadata(
                    &path,
                    size,
                    stamp,
                    hash,
                    self.artwork_cache_dir,
                )?;
                batch.push((
                    (report.failed == 0 && absent && unique).then_some(old),
                    input,
                    digest,
                ));
            }
            drop(rows);
            drop(stmt);
            if batch.is_empty() {
                break;
            }
            self.check()?;
            let tx = self.db.conn_mut().transaction()?;
            for (old, input, digest) in batch {
                let id = upsert_scanned_track(&tx, root, generation, old, &input)?;
                tx.execute(
                    "UPDATE tracks SET full_hash=?1 WHERE id=?2",
                    params![digest, id],
                )?;
                if old.is_some() {
                    report.moved += 1;
                } else {
                    report.added += 1;
                }
            }
            check_origin(self.origin.as_ref(), self.proceed)?;
            tx.commit()?;
            self.committed = report.clone();
        }
        Ok(())
    }

    fn flush_batch(
        &mut self,
        root_id: i64,
        generation: i64,
        batch: &mut Vec<PendingAction>,
    ) -> Result<()> {
        self.check()?;
        let tx = self.db.conn_mut().transaction()?;
        for action in batch.drain(..) {
            match action {
                PendingAction::Touch {
                    track_id,
                    updated_mtime_ns,
                } => {
                    touch_track_generation(&tx, track_id, generation, updated_mtime_ns)?;
                }
                PendingAction::Artwork {
                    track_id,
                    mtime_ns,
                    artwork,
                } => {
                    touch_track_generation(&tx, track_id, generation, Some(mtime_ns))?;
                    update_external_artwork(&tx, track_id, artwork.as_ref())?;
                }
                PendingAction::Upsert { existing_id, input } => {
                    let id = upsert_scanned_track(&tx, root_id, generation, existing_id, &input)?;
                    // Neste intervalo a leitura de triagem já cobriu todos os bytes.
                    if input.file_size <= 65536 {
                        tx.execute("UPDATE tracks SET full_hash=content_hash WHERE id=?1", [id])?;
                    }
                }
            }
        }
        check_origin(self.origin.as_ref(), self.proceed)?;
        tx.commit()?;
        Ok(())
    }
}

fn continuing(proceed: &dyn Fn() -> bool) -> Result<()> {
    if !proceed() {
        return Err(SpotibeeError::Offline(
            "passagem interrompida ou nova alteração pendente".into(),
        ));
    }
    Ok(())
}

fn check_origin(origin: Option<&origin::Origin>, proceed: &dyn Fn() -> bool) -> Result<()> {
    continuing(proceed)?;
    if let Some(o) = origin {
        o.check()?
    }
    continuing(proceed)
}

fn stable_wait(proceed: &dyn Fn() -> bool) -> Result<()> {
    for _ in 0..30 {
        continuing(proceed)?;
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    continuing(proceed)
}

pub(crate) fn lock_root(db: &Database, root_id: i64) -> Result<Option<fs::File>> {
    let Some(path) = db.conn().path().filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    let file = fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(format!("{path}.scan-{root_id}.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Err(SpotibeeError::ScanInProgress(root_id)),
        Err(fs::TryLockError::Error(err)) => Err(err.into()),
    }
}

enum FileOutcome {
    Added,
    Updated,
    Unchanged,
}

pub(crate) fn modified_time_ns(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Remove registros de metadados auxiliares ou retorna contagem simples de faixas (helper de diagnóstico).
pub fn count_active_tracks(db: &Database) -> Result<u64> {
    let count: i64 = db.conn().query_row(
        "SELECT COUNT(*) FROM tracks WHERE is_missing = 0",
        [],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(count.max(0)).unwrap_or(0))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::f32::consts::PI;

    use tempfile::tempdir;

    use super::*;
    use crate::db::library_repo;
    use crate::model::ListTracksFilter;

    /// Gera um arquivo WAV PCM 16-bit válido e determinístico (sem depender de arquivos externos).
    fn write_test_wav(path: &Path, freq_hz: f32, duration_secs: f32) {
        let sample_rate: u32 = 44_100;
        let channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let num_frames = (sample_rate as f32 * duration_secs) as u32;
        let data_size = num_frames * u32::from(channels) * u32::from(bits_per_sample / 8);

        let mut bytes = Vec::with_capacity((44 + data_size) as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_size).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        let block_align = channels * (bits_per_sample / 8);
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&bits_per_sample.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_size.to_le_bytes());

        for i in 0..num_frames {
            let t = i as f32 / sample_rate as f32;
            let sample = (2.0 * PI * freq_hz * t).sin();
            let pcm = (sample * i16::MAX as f32 * 0.25) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }

        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn r02_diferenca_no_meio_nao_transfere_identidade() {
        let dir = tempdir().unwrap();
        let cache = dir.path().join("cache");
        let old = dir.path().join("old.wav");
        let new = dir.path().join("new.wav");
        write_test_wav(&old, 440., 2.);
        let mut db = Database::open_in_memory().unwrap();
        let scan = |db: &mut Database| {
            LibraryScanner::new(db, &cache)
                .scan(dir.path(), ScanOptions::default(), |_| {})
                .unwrap()
        };
        scan(&mut db);
        let digest = signature(
            &old,
            old.metadata().unwrap().len() as i64,
            modified_time_ns(&old.metadata().unwrap()),
            || Ok(true),
        )
        .unwrap()
        .unwrap();
        db.conn()
            .execute("UPDATE tracks SET full_hash=?1", [digest])
            .unwrap();
        let mut bytes = fs::read(&old).unwrap();
        bytes[170_000] ^= 1;
        fs::write(&new, bytes).unwrap();
        assert_eq!(
            compute_partial_hash(&old).unwrap(),
            compute_partial_hash(&new).unwrap()
        );
        fs::remove_file(&old).unwrap();
        let report = scan(&mut db);
        assert_eq!((report.moved, report.added, report.missing), (0, 1, 1));
    }

    #[test]
    fn erro_de_leitura_preserva_faixa_historico_playlist_e_fila() {
        let dir = tempdir().unwrap();
        let track = dir.path().join("alpha-beta.wav");
        let cache = dir.path().join("cache");
        write_test_wav(&track, 440.0, 0.2);
        let mut service = crate::LibraryService::open_in_memory(cache).unwrap();
        let scan = |service: &mut crate::LibraryService, prune| {
            service
                .scan_directory(dir.path(), ScanOptions { prune }, |_| {})
                .unwrap()
        };
        assert_eq!(scan(&mut service, false).added, 1);
        let id = service.search_tracks("alpha-beta", 1).unwrap()[0].id;
        service.record_track_played(id).unwrap();
        service.create_playlist("teste", None).unwrap();
        service.add_track_to_playlist("teste", id).unwrap();
        service.replace_queue(&[id]).unwrap();

        fs::write(&track, b"bad").unwrap();
        for prune in [false, true] {
            let report = scan(&mut service, prune);
            assert!(
                report
                    .first_error
                    .as_deref()
                    .unwrap()
                    .contains("alpha-beta.wav")
            );
            assert_eq!((report.failed, report.missing, report.pruned), (1, 0, 0));
            assert_eq!(service.search_tracks("alpha beta", 1).unwrap()[0].id, id);
            assert_eq!(service.get_playlist_tracks("teste").unwrap()[0].id, id);
            assert_eq!(service.load_queue().unwrap()[0].track.id, id);
        }
        write_test_wav(&track, 440.0, 0.2);
        assert_eq!(scan(&mut service, true).failed, 0);
        let detail = service.get_track_detail(id).unwrap().unwrap();
        assert_eq!(detail.play_count, 1);
        assert!(!detail.is_missing);
    }

    #[test]
    fn atualiza_capa_externa_sem_modificar_audio() {
        let dir = tempdir().unwrap();
        let track = dir.path().join("teste.wav");
        let cover = dir.path().join("cover.png");
        write_test_wav(&track, 440.0, 0.2);
        let mut service = crate::LibraryService::open_in_memory(dir.path().join("cache")).unwrap();
        let scan = |service: &mut crate::LibraryService| {
            service
                .scan_directory(dir.path(), ScanOptions::default(), |_| {})
                .unwrap()
        };
        assert_eq!(scan(&mut service).added, 1);
        let id = service.search_tracks("teste", 1).unwrap()[0].id;
        let cached = |service: &crate::LibraryService| {
            service
                .get_track_detail(id)
                .unwrap()
                .unwrap()
                .artwork_cache_path
        };
        assert!(cached(&service).is_none());
        for byte in [1, 2] {
            let bytes = crate::metadata::artwork::test_png(byte);
            fs::write(&cover, &bytes).unwrap();
            assert_eq!(scan(&mut service).updated, 1);
            assert_eq!(fs::read(cached(&service).unwrap()).unwrap(), bytes);
            assert_eq!(scan(&mut service).unchanged, 1);
        }
        fs::remove_file(cover).unwrap();
        assert_eq!(scan(&mut service).updated, 1);
        assert!(cached(&service).is_none());
    }

    #[test]
    fn atualiza_raizes_sem_podar_e_isola_raiz_desconectada() {
        let dir = tempdir().unwrap();
        let mut lib = crate::LibraryService::open_in_memory(dir.path().join("cache")).unwrap();
        for folder in ["a", "b"] {
            let path = dir.path().join(folder);
            fs::create_dir(&path).unwrap();
            write_test_wav(&path.join("original.wav"), 440., 0.2);
            lib.scan_directory(&path, ScanOptions::default(), |_| {})
                .unwrap();
        }
        fs::rename(dir.path().join("a"), dir.path().join("offline")).unwrap();
        fs::remove_file(dir.path().join("b/original.wav")).unwrap();
        write_test_wav(&dir.path().join("b/nova.wav"), 880., 0.2);
        let r = lib.refresh_roots(|_| {}).unwrap();
        assert_eq!((r.failed, r.added, r.missing, r.pruned), (1, 1, 1, 0));
        assert_eq!(lib.count_tracks("").unwrap(), 2);
        assert!(lib.get_track_summary(2).unwrap().unwrap().is_missing);
        assert_eq!(lib.refresh_roots(|_| {}).unwrap().unchanged, 1);
    }

    #[test]
    fn impede_scans_simultaneos_da_mesma_raiz_e_libera_ao_terminar() {
        let dir = tempdir().unwrap();
        let music = dir.path().join("music");
        fs::create_dir(&music).unwrap();
        write_test_wav(&music.join("teste.wav"), 440.0, 0.2);
        let config = crate::AppConfig::from_base_dir(dir.path().join("data"));
        let mut first = crate::LibraryService::open(&config).unwrap();
        let mut second = crate::LibraryService::open(&config).unwrap();

        let report = first
            .scan_directory(&music, ScanOptions::default(), |_| {
                let result = second.scan_directory(&music, ScanOptions { prune: true }, |_| {});
                assert!(matches!(result, Err(SpotibeeError::ScanInProgress(_))));
            })
            .unwrap();
        assert_eq!(report.added, 1);
        assert_eq!(
            second
                .scan_directory(&music, ScanOptions::default(), |_| {})
                .unwrap()
                .unchanged,
            1
        );
    }

    #[test]
    fn scanner_incremental_cobre_add_noop_move_update_e_remove() {
        let workspace = tempdir().unwrap();
        let music_dir = workspace.path().join("music");
        let cache_dir = workspace.path().join("cache");
        fs::create_dir_all(&music_dir).unwrap();

        let track_a = music_dir.join("alpha.wav");
        let track_b = music_dir.join("beta.wav");
        write_test_wav(&track_a, 440.0, 0.2);
        write_test_wav(&track_b, 554.37, 0.2);

        let mut db = Database::open_in_memory().unwrap();

        // 1. Scan inicial: adiciona 2 faixas.
        let r1 = LibraryScanner::new(&mut db, &cache_dir)
            .scan(&music_dir, ScanOptions::default(), |_| {})
            .unwrap();
        assert_eq!(r1.added, 2);
        assert_eq!(r1.unchanged, 0);
        assert_eq!(count_active_tracks(&db).unwrap(), 2);

        // 2. Re-scan sem alterações: 100% fast-path unchanged.
        let r2 = LibraryScanner::new(&mut db, &cache_dir)
            .scan(&music_dir, ScanOptions::default(), |_| {})
            .unwrap();
        assert_eq!(r2.added, 0);
        assert_eq!(r2.unchanged, 2);

        // 3. Mover arquivo preserva o mesmo track_id.
        let tracks_before =
            library_repo::list_tracks(db.conn(), &ListTracksFilter::with_limit(10, 0)).unwrap();
        let alpha_id = tracks_before
            .iter()
            .find(|t| t.title == "alpha")
            .unwrap()
            .id;

        let sub_dir = music_dir.join("moved");
        fs::create_dir_all(&sub_dir).unwrap();
        let moved_alpha = sub_dir.join("alpha_renamed.wav");
        fs::rename(&track_a, &moved_alpha).unwrap();

        let r3 = LibraryScanner::new(&mut db, &cache_dir)
            .scan(&music_dir, ScanOptions::default(), |_| {})
            .unwrap();
        assert_eq!(r3.moved, 1);
        assert_eq!(r3.unchanged, 1);
        assert_eq!(r3.missing, 0);

        let alpha_after = library_repo::get_track_summary(db.conn(), alpha_id)
            .unwrap()
            .unwrap();
        assert_eq!(alpha_after.path, fs::canonicalize(&moved_alpha).unwrap());
        assert_eq!(alpha_after.title, "alpha_renamed");
        assert_eq!(
            library_repo::search_tracks(db.conn(), "alpha_renamed", 1).unwrap()[0].id,
            alpha_id
        );

        // 4. Alteração de conteúdo detecta update.
        write_test_wav(&track_b, 880.0, 0.25);
        let r4 = LibraryScanner::new(&mut db, &cache_dir)
            .scan(&music_dir, ScanOptions::default(), |_| {})
            .unwrap();
        assert_eq!(r4.updated, 1);
        assert_eq!(r4.unchanged, 1);

        // 5. Remoção marca is_missing = 1 sem prune, e remove com prune = true.
        fs::remove_file(&track_b).unwrap();
        let r5 = LibraryScanner::new(&mut db, &cache_dir)
            .scan(&music_dir, ScanOptions { prune: false }, |_| {})
            .unwrap();
        assert_eq!(r5.missing, 1);
        assert_eq!(count_active_tracks(&db).unwrap(), 1);

        let r6 = LibraryScanner::new(&mut db, &cache_dir)
            .scan(&music_dir, ScanOptions { prune: true }, |_| {})
            .unwrap();
        assert_eq!(r6.pruned, 1);
    }
}

#[test]
fn rejeita_sobreposicao_nas_duas_ordens_e_aceita_irmas() -> Result<()> {
    for reverse in [true, false] {
        let tmp = tempfile::tempdir()?;
        let parent = tmp.path().join("Música");
        let child = parent.join("Rock");
        let sibling = parent.join("Rock2");
        fs::create_dir_all(&child)?;
        fs::create_dir(&sibling)?;
        let mut db = Database::open_in_memory()?;
        let mut scanner = LibraryScanner::new(&mut db, tmp.path());
        let mut scan = |p: &Path| scanner.scan(p, ScanOptions::default(), |_| {});
        let (a, b) = if reverse {
            (&child, &parent)
        } else {
            (&parent, &child)
        };
        let id = scan(a)?.root_id;
        assert_eq!(scan(&a.join("."))?.root_id, id);
        assert!(matches!(scan(b), Err(SpotibeeError::InvalidInput(_))));
        if reverse {
            scan(&sibling)?;
        }
        assert_eq!(scan(a)?.root_id, id);
    }
    Ok(())
}
