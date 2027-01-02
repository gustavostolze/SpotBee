use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct List {
    pub source: crate::Collection,
    pub filter: String,
    pub selection: Option<crate::Selection>,
    pub index: usize,
    pub expected: i64,
    pub staged: bool,
}

pub(super) struct PreparedList {
    epoch: Arc<AtomicU64>,
    ticket: u64,
    reader: SyncSender<ReaderJob>,
    result: Result<(PlaybackQueue, ReaderJob, Navigation)>,
}

impl PlayerController {
    /// Substitui a fila pela seleção congelada na ordem da visão.
    pub fn play_batch(
        &self,
        config: AppConfig,
        batch: crate::Batch,
        first: TrackSummary,
    ) -> Result<()> {
        let total = batch.selection.count();
        self.start_catalog(
            config,
            Some((batch.source, batch.query, Some(batch.selection))),
            first,
            0,
            total,
            false,
        )
    }

    pub(super) fn cancel_list(&self) -> u64 {
        self.list_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    // O leitor da fila anterior permanece disponível até validar a nova
    // captura. Uma troca posterior ou Stop torna o resultado descartável.
    pub(super) fn prepare_list(&self, config: AppConfig, list: List) -> Result<()> {
        let reader = Self::job_sender(&self.reader, "spotibee-queue")?;
        let pending = Self::job_sender(&self.lists, "spotibee-playlist")?;
        let epoch = self.list_epoch.clone();
        let ticket = self.cancel_list();
        let output = self.cmd_tx.clone();
        let shuffle = self.snapshot().shuffle;
        pending
            .try_send(Box::new(move || {
                if epoch.load(Ordering::Acquire) != ticket {
                    return;
                }
                let result = (|| {
                    let db = Database::open(config.db_path())?;
                    let dynamic = if let crate::Collection::Playlist(id) = list.source.base() {
                        crate::service::smart::dynamic(db.conn(), *id)?
                    } else {
                        false
                    };
                    let mut q = ActiveQueue::capture_selection(
                        db,
                        &list.source,
                        Some(&list.filter),
                        list.index,
                        list.expected,
                        list.selection.as_ref(),
                    )?;
                    if shuffle {
                        q.shuffle(Some(crate::db::unix_timestamp_secs()))?;
                    }
                    let queue = q.current()?;
                    if dynamic
                        && !list.staged
                        && let Some(first) = queue.current()
                    {
                        crate::audio::decoder::check_start(first)?;
                    }
                    let (requests, input) = output.related();
                    let nav = Navigation {
                        session: Arc::new(()),
                        requests,
                        pending: 0,
                        failed: 0,
                        staged: list.staged,
                    };
                    let tx = output.clone();
                    let job: ReaderJob = Box::new(move || Self::serve_catalog(Ok(q), input, tx));
                    Ok((queue, job, nav))
                })();
                let _ = output.send(PlayerCommand::PreparedList(Box::new(PreparedList {
                    epoch,
                    ticket,
                    reader,
                    result,
                })));
            }))
            .map_err(|_| SpotibeeError::Busy)
    }
}

impl AudioWorker {
    pub(super) fn install_list(&mut self, list: PreparedList) {
        if list.epoch.load(Ordering::Acquire) != list.ticket {
            return;
        }
        match list.result {
            Err(e) => self.report(FailureKind::Queue, e.to_string(), true),
            Ok((queue, job, nav)) => {
                if list.reader.try_send(job).is_err() {
                    return self.report(FailureKind::Queue, SpotibeeError::Busy.to_string(), true);
                }
                self.handle_command(PlayerCommand::LoadQueue {
                    queue,
                    navigation: Some(nav),
                    initial_seek_ms: 0,
                });
            }
        }
    }
}
