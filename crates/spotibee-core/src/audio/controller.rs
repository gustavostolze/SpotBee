mod catalog_start;
mod gain;
use super::eq::{LiveEq, Timeline as EqTimeline};
mod preparation;
#[cfg(test)]
mod preparation_tests;
mod preview;
mod recovery;
mod start;
mod transition;

use super::devices;
use super::mailbox::{self, Rx, Tx};
use crate::{FailureKind, PlaybackFailure, model::playback::checked_volume};
use crate::{OutputDevice, OutputStatus};
use std::cell::OnceCell;
use std::sync::mpsc::{self, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use crate::audio::decoder::{AudioDecoder, DecodeOutcome};
use crate::audio::output::{AudioOutput, SharedAudioAtomics};
use crate::audio::resampler::PcmConverter;
use crate::error::{Result, SpotibeeError};
use crate::model::{PlaybackSnapshot, PlaybackStatus, PlayerEvent, RepeatMode, TrackSummary};
use crate::queue::{PlaybackQueue, active::ActiveQueue};
use crate::{AppConfig, Occurrence, PlaybackState, db::Database};

const RING_WAIT_MS: u64 = 5;

/// Comandos aceitos pela thread de reprodução do `PlayerController`.
enum PlayerCommand {
    PreparedList(Box<catalog_start::PreparedList>),
    Gain(crate::GainMode),
    Eq(crate::EqSettings),
    Preview(Sender<preview::PreviewResult>),
    Freeze(Sender<Result<bool>>),
    RestoreDesktop(Box<(Navigation, PlaybackQueue, PlaybackState, bool)>),
    SaveDesktop(Option<SaveAck>),
    SessionError(Option<Arc<()>>, String),
    LoadQueue {
        queue: PlaybackQueue,
        navigation: Option<Navigation>,
        initial_seek_ms: u64,
    },
    Resolved {
        session: Arc<()>,
        result: Result<Option<PlaybackQueue>>,
    },
    Edit(Edit),
    Edited(Arc<()>, Result<(PlaybackQueue, bool)>),
    Page(usize),
    PageReady(Arc<()>, usize, Result<Vec<Occurrence>>),
    Pause,
    Resume(u64),
    TogglePause(u64),
    Stop,
    SeekMs(u64),
    SeekRelativeMs(i64),
    SetVolume(f32),
    SelectOutput(Option<String>),
    RetryOutput,
    Next,
    Previous,
    SetRepeatMode(RepeatMode),
    Shutdown,
}

#[derive(Clone, Copy)]
enum Step {
    Current,
    Next(bool),
    Previous,
}

type ReaderJob = Box<dyn FnOnce() + Send>;

enum Edit {
    Collection(
        crate::Collection,
        String,
        Option<Box<crate::Selection>>,
        bool,
    ),
    Insert(i64, bool),
    Shuffle(Option<i64>),
    Move(i64, i64, bool),
    Remove(i64),
}

struct SaveAck {
    deadline: Instant,
    reply: Sender<Result<()>>,
}

enum QueueRequest {
    Gain(gain::Query),
    Confirm(Arc<()>, Box<crate::NextOccurrence>),
    Preview(preview::Preview),
    Save(Arc<()>, PlaybackState, Option<i64>, bool, Option<SaveAck>),
    Played(Arc<()>, crate::PlaybackStart),
    Edit(Arc<()>, Edit, Option<(usize, i64)>),
    Resolve(Step, RepeatMode, Arc<()>),
    Restore(usize, TrackSummary),
    Page(Arc<()>, usize),
}

struct Navigation {
    session: Arc<()>,
    requests: Tx<QueueRequest>,
    pending: usize,
    failed: usize,
    staged: bool,
}

fn resolve_step(
    queue: &mut PlaybackQueue,
    step: Step,
    refresh: &mut impl FnMut(i64) -> Result<TrackSummary>,
) -> Result<Option<PlaybackQueue>> {
    let found = match step {
        Step::Current => true,
        Step::Next(manual) => queue.advance_next(manual)?,
        Step::Previous => queue.advance_previous()?,
    };
    if !found {
        return Ok(None);
    }
    // A página determina a sequência, mas o caminho pode mudar após um scan.
    let current = queue
        .current()
        .ok_or_else(|| SpotibeeError::Queue("fila vazia".into()))?;
    let track = refresh(current.id)?;
    Ok(Some(queue.current_only(track)))
}

/// Metadados de snapshot compartilhados apenas entre a thread decodificadora e a UI/CLI (NUNCA o callback `cpal`).
#[derive(Debug, Clone)]
struct SharedUiState {
    gains: Arc<gain::Timeline>,
    eq: Arc<EqTimeline>,
    sequence: u64,
    status: PlaybackStatus,
    current_track: Option<TrackSummary>,
    queue_index: Option<usize>,
    occurrence_id: Option<i64>,
    queue_len: usize,
    duration_ms: u64,
    output_sample_rate: u32,
    output_status: Arc<OutputStatus>,
    shuffle: bool,
    repeat_mode: RepeatMode,
}

impl Default for SharedUiState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            sequence: 0,
            gains: Default::default(),
            eq: Default::default(),
            current_track: None,
            queue_index: None,
            occurrence_id: None,
            queue_len: 0,
            duration_ms: 0,
            output_sample_rate: 44_100,
            output_status: Arc::default(),
            shuffle: false,
            repeat_mode: RepeatMode::Off,
        }
    }
}

/// Controlador público da engine de áudio (agnóstico de UI).
pub struct PlayerController {
    cmd_tx: Tx<PlayerCommand>,
    event_rx: Rx<PlayerEvent>,
    atomics: Arc<SharedAudioAtomics>,
    ui_state: Arc<Mutex<SharedUiState>>,
    worker: Option<JoinHandle<()>>,
    reader: OnceCell<SyncSender<ReaderJob>>,
    lists: OnceCell<SyncSender<ReaderJob>>,
    list_epoch: Arc<std::sync::atomic::AtomicU64>,
}

impl PlayerController {
    /// Inicializa o controlador e sua thread dedicada de decodificação/coordenação.
    /// O dispositivo de saída `cpal` só é aberto quando a reprodução efetivamente começa.
    pub fn new(initial_volume: f32) -> Result<Self> {
        Self::with_command_listener(initial_volume, || {})
    }

    /// Sinaliza o processamento dos comandos na thread decodificadora. Permite
    /// acordar consumidores em repouso, inclusive após um seek durante a pausa.
    pub fn with_command_listener(
        initial_volume: f32,
        on_processed: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        Self::spawn(initial_volume, Default::default(), on_processed)
    }

    pub fn set_equalizer(&self, settings: crate::EqSettings) -> Result<()> {
        self.send(PlayerCommand::Eq(settings))
    }

    pub fn equalizer(&self) -> crate::EqState {
        let ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
        ui.eq.at(self.atomics.metrics().media_frames)
    }

    pub fn with_equalizer(initial_volume: f32, settings: crate::EqSettings) -> Result<Self> {
        Self::spawn(initial_volume, settings, || {})
    }

    fn spawn(
        initial_volume: f32,
        settings: crate::EqSettings,
        on_processed: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let initial_volume = checked_volume(initial_volume)?;
        let (cmd_tx, cmd_rx) = mailbox::channel();
        let (event_tx, event_rx) = cmd_tx.related();
        let atomics = Arc::new(SharedAudioAtomics::new(initial_volume));
        let ui_state = Arc::new(Mutex::new(SharedUiState::default()));

        let worker_atomics = Arc::clone(&atomics);
        let worker_state = Arc::clone(&ui_state);

        let worker = thread::Builder::new()
            .name("spotibee-audio".to_string())
            .spawn(move || {
                let mut engine = AudioWorker::new(cmd_rx, event_tx, worker_atomics, worker_state);
                engine.eq_settings = settings;
                engine.reset_eq();
                engine.run(on_processed);
            })
            .map_err(|err| {
                SpotibeeError::Audio(format!("falha ao iniciar thread de áudio: {err}"))
            })?;

        Ok(Self {
            cmd_tx,
            event_rx,
            atomics,
            ui_state,
            worker: Some(worker),
            reader: OnceCell::new(),
            lists: OnceCell::new(),
            list_epoch: Arc::default(),
        })
    }

    pub fn output_devices() -> Result<Vec<OutputDevice>> {
        devices::list()
    }

    /// None acompanha o padrão na próxima abertura deliberada.
    pub fn select_output(&self, id: Option<&str>) -> Result<()> {
        if self.snapshot().status == PlaybackStatus::Stopped
            && let Some(id) = id
        {
            let (_, info) = devices::resolve(Some(id))?;
            devices::config(&info.formats, 48000)?;
        }
        self.send(PlayerCommand::SelectOutput(id.map(str::to_owned)))
    }

    pub fn retry_output(&self) -> Result<()> {
        self.send(PlayerCommand::RetryOutput)
    }

    pub fn output_status(&self) -> Arc<OutputStatus> {
        self.ui_state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .output_status
            .clone()
    }

    pub fn play_track(&self, track: TrackSummary) -> Result<()> {
        self.load_queue(vec![track], 0, 0)
    }

    pub fn load_queue(
        &self,
        tracks: Vec<TrackSummary>,
        start_index: usize,
        initial_seek_ms: u64,
    ) -> Result<()> {
        self.send(PlayerCommand::LoadQueue {
            queue: PlaybackQueue::new(tracks, start_index),
            navigation: None,
            initial_seek_ms,
        })
    }

    // Uma única thread por controlador, mesmo ao trocar de seleção repetidamente.
    // A troca de fila fecha o canal da sessão anterior.
    fn read_queue(&self, job: ReaderJob) -> Result<()> {
        Self::job_sender(&self.reader, "spotibee-queue")?
            .try_send(job)
            .map_err(|_| SpotibeeError::Busy)
    }

    fn job_sender(
        cell: &OnceCell<SyncSender<ReaderJob>>,
        name: &str,
    ) -> Result<SyncSender<ReaderJob>> {
        if cell.get().is_none() {
            let (tx, rx) = mpsc::sync_channel::<ReaderJob>(4);
            thread::Builder::new().name(name.into()).spawn(move || {
                for job in rx {
                    job();
                }
            })?;
            let _ = cell.set(tx);
        }
        cell.get()
            .cloned()
            .ok_or_else(|| SpotibeeError::Queue("leitor indisponível".into()))
    }

    pub fn load_session_queue(&self, queue: &crate::SessionQueue) -> Result<()> {
        let pages = queue.clone();
        let refresh = queue.clone();
        self.load_paged_at(
            queue.first.clone(),
            queue.start,
            queue.count,
            Some(queue.clone()),
            move |limit, offset| pages.page(limit, offset),
            move |id| refresh.refresh(id),
        )
    }

    /// O leitor da fila antecipa uma página e revalida cada ID fora da engine.
    pub fn load_paged_queue(
        &self,
        track: TrackSummary,
        index: usize,
        total: usize,
        fetch: impl FnMut(usize, usize) -> Result<Vec<TrackSummary>> + Send + 'static,
        refresh: impl FnMut(i64) -> Result<TrackSummary> + Send + 'static,
    ) -> Result<()> {
        self.load_paged_at(track, index, total, None, fetch, refresh)
    }

    fn load_paged_at(
        &self,
        track: TrackSummary,
        index: usize,
        total: usize,
        session_queue: Option<crate::SessionQueue>,
        fetch: impl FnMut(usize, usize) -> Result<Vec<TrackSummary>> + Send + 'static,
        mut refresh: impl FnMut(i64) -> Result<TrackSummary> + Send + 'static,
    ) -> Result<()> {
        let session_seek = session_queue.as_ref().map(|q| q.seek_ms);
        let mut queue = PlaybackQueue::paged(track.clone(), index, total, Box::new(fetch))?;
        let initial = queue.current_only(track);
        let (requests, input) = self.cmd_tx.related();
        let session = Arc::new(());
        let output = self.cmd_tx.clone();
        self.read_queue(Box::new(move || {
            let mut first = true;
            let lookup = |id, mode| {
                session_queue
                    .as_ref()
                    .and_then(|q| q.gain(id, mode).ok())
                    .unwrap_or_else(|| gain::unavailable(mode))
            };
            for request in input {
                let (step, mode, session) = match request {
                    QueueRequest::Gain(q) => {
                        let _ = q.reply.send(lookup(q.id, q.mode));
                        continue;
                    }
                    QueueRequest::Confirm(session, t) => {
                        if let Err(err) = transition::confirm_memory(&mut queue, &t) {
                            let _ = output
                                .send(PlayerCommand::SessionError(Some(session), err.to_string()));
                        }
                        continue;
                    }
                    QueueRequest::Preview(request) => {
                        let result = queue.preview(request.mode).and_then(|target| {
                            let Some(q) = target else { return Ok(None) };
                            let id = q
                                .current()
                                .ok_or_else(|| SpotibeeError::Queue("ocorrência vazia".into()))?
                                .id;
                            Ok(Some(q.current_only(refresh(id)?)))
                        });
                        request.complete_using(result, lookup);
                        continue;
                    }
                    QueueRequest::Save(..)
                    | QueueRequest::Played(..)
                    | QueueRequest::Page(..)
                    | QueueRequest::Edit(..) => {
                        continue;
                    }
                    QueueRequest::Restore(index, track) => {
                        queue.restore(index, track);
                        first = true;
                        continue;
                    }
                    QueueRequest::Resolve(step, mode, session) => (step, mode, session),
                };
                queue.set_repeat_mode(mode);
                let result = resolve_step(&mut queue, step, &mut refresh);
                let prepare = first && result.is_ok() && Arc::strong_count(&session) > 1;
                first = false;
                let reply = PlayerCommand::Resolved { session, result };
                if output.send(reply).is_err() {
                    break;
                }
                if prepare && let Err(err) = queue.prefetch() {
                    debug!(error = %err, "pré-carga indisponível, tentando novamente na transição");
                }
            }
        }))?;
        self.send(PlayerCommand::LoadQueue {
            queue: initial,
            navigation: Some(Navigation {
                session,
                requests,
                pending: 0,
                failed: 0,
                staged: false,
            }),
            initial_seek_ms: session_seek.unwrap_or_default(),
        })
    }

    /// Captura os IDs em ordem de apresentação na thread de leitura da fila.
    pub fn play_catalog(
        &self,
        config: AppConfig,
        source: crate::Collection,
        query: String,
        track: TrackSummary,
        index: usize,
        total: usize,
    ) -> Result<()> {
        self.start_catalog(
            config,
            Some((source, query, None)),
            track,
            index,
            total,
            false,
        )
    }

    pub fn stage_track(&self, config: AppConfig, track: TrackSummary) -> Result<()> {
        self.start_catalog(config, None, track, 0, 1, true)
    }

    pub fn enqueue_collection(
        &self,
        config: AppConfig,
        source: crate::Collection,
        query: String,
        first: TrackSummary,
        total: usize,
        next: bool,
    ) -> Result<()> {
        if self.snapshot().queue_len == 0 {
            self.start_catalog(config, Some((source, query, None)), first, 0, total, true)
        } else {
            self.send(PlayerCommand::Edit(Edit::Collection(
                source, query, None, next,
            )))
        }
    }

    pub fn enqueue_batch(
        &self,
        config: AppConfig,
        batch: crate::Batch,
        first: TrackSummary,
        next: bool,
    ) -> Result<()> {
        let crate::Batch {
            source,
            query,
            selection,
        } = batch;
        let total = selection.count();
        if self.snapshot().queue_len == 0 {
            self.start_catalog(
                config,
                Some((source, query, Some(selection))),
                first,
                0,
                total,
                true,
            )
        } else {
            self.send(PlayerCommand::Edit(Edit::Collection(
                source,
                query,
                Some(Box::new(selection)),
                next,
            )))
        }
    }

    fn start_catalog(
        &self,
        config: AppConfig,
        query: Option<(crate::Collection, String, Option<crate::Selection>)>,
        track: TrackSummary,
        index: usize,
        total: usize,
        staged: bool,
    ) -> Result<()> {
        if let Some((source, filter, selection)) = query.as_ref()
            && matches!(source.base(), crate::Collection::Playlist(_))
        {
            return self.prepare_list(
                config,
                catalog_start::List {
                    source: source.clone(),
                    filter: filter.clone(),
                    selection: selection.clone(),
                    index,
                    expected: track.id,
                    staged,
                },
            );
        }
        let (requests, input) = self.cmd_tx.related();
        let output = self.cmd_tx.clone();
        let shuffle = self.snapshot().shuffle;
        let expected = track.id;
        self.read_queue(Box::new(move || {
            let mut source = Database::open(config.db_path()).and_then(|db| match query {
                Some((source, query, selection)) => ActiveQueue::capture_selection(
                    db,
                    &source,
                    Some(&query),
                    index,
                    expected,
                    selection.as_ref(),
                ),
                None => ActiveQueue::capture(db, &crate::Collection::Tracks, None, index, expected),
            });
            if shuffle
                && let Ok(queue) = &mut source
                && let Err(err) = queue.shuffle(Some(crate::db::unix_timestamp_secs()))
            {
                source = Err(err);
            }
            Self::serve_catalog(source, input, output);
        }))?;
        self.send(PlayerCommand::LoadQueue {
            queue: PlaybackQueue::single(track, index, total),
            navigation: Some(Navigation {
                session: Arc::new(()),
                requests,
                pending: 0,
                failed: 0,
                staged,
            }),
            initial_seek_ms: 0,
        })
    }

    fn serve_catalog(
        mut source: Result<ActiveQueue>,
        input: Rx<QueueRequest>,
        output: Tx<PlayerCommand>,
    ) {
        let mut starts = crate::StartCursor::default();
        for request in input {
            let reply = match request {
                QueueRequest::Gain(query) => {
                    let choice = source.as_ref().map_or_else(
                        |_| gain::unavailable(query.mode),
                        |q| q.gain(query.id, query.mode),
                    );
                    let _ = query.reply.send(choice);
                    continue;
                }
                QueueRequest::Confirm(session, t) => {
                    let result = source
                        .as_mut()
                        .map_err(|e| SpotibeeError::Queue(e.to_string()))
                        .and_then(|q| {
                            if !q.next(t.repeat_mode, false)?
                                || q.index != t.index
                                || q.current()?.active_id != t.active_id
                            {
                                return Err(SpotibeeError::Queue(
                                    "ocorrência entregue diverge da fila".into(),
                                ));
                            }
                            Ok(())
                        });
                    if let Err(e) = result {
                        let _ =
                            output.send(PlayerCommand::SessionError(Some(session), e.to_string()));
                    }
                    continue;
                }
                QueueRequest::Preview(request) => {
                    let result = source
                        .as_ref()
                        .map_err(|e| SpotibeeError::Queue(e.to_string()))
                        .and_then(|q| q.preview(request.mode));
                    request.complete_using(result, |id, mode| {
                        source
                            .as_ref()
                            .map_or_else(|_| gain::unavailable(mode), |q| q.gain(id, mode))
                    });
                    continue;
                }
                QueueRequest::Save(session, state, id, ended, ack) => {
                    let result = source
                        .as_mut()
                        .map_err(|e| SpotibeeError::Queue(e.to_string()))
                        .and_then(|q| {
                            q.resume_next = ended;
                            q.save_before(&state, id, ack.as_ref().map(|a| a.deadline))
                        });
                    if let Some(ack) = ack {
                        let _ = ack.reply.send(result);
                    } else if let Err(err) = result {
                        let _ = output
                            .send(PlayerCommand::SessionError(Some(session), err.to_string()));
                    }
                    continue;
                }
                QueueRequest::Played(session, start) => {
                    if starts.accept(start)
                        && let Ok(q) = &mut source
                        && let Err(e) = q.record_start(start)
                    {
                        let _ =
                            output.send(PlayerCommand::SessionError(Some(session), e.to_string()));
                    }
                    continue;
                }
                QueueRequest::Restore(index, _) => {
                    if let Ok(queue) = &mut source {
                        queue.index = index;
                    }
                    continue;
                }
                QueueRequest::Edit(session, edit, anchor) => {
                    let result = source
                        .as_mut()
                        .map_err(|e| SpotibeeError::Queue(e.to_string()))
                        .and_then(|q| {
                            q.edit_at(anchor, |q| match edit {
                                Edit::Insert(id, next) => q.insert(id, next).map(|q| (q, false)),
                                Edit::Collection(source, query, selection, next) => q
                                    .insert_collection(&source, &query, selection.as_deref(), next)
                                    .map(|q| (q, false)),
                                Edit::Shuffle(seed) => q.shuffle(seed).map(|q| (q, false)),
                                Edit::Move(id, target, after) => {
                                    q.move_item(id, target, after).map(|q| (q, false))
                                }
                                Edit::Remove(id) => q.remove(id),
                            })
                        });
                    PlayerCommand::Edited(session, result)
                }
                QueueRequest::Page(session, offset) => {
                    let result = source
                        .as_ref()
                        .map_err(|e| SpotibeeError::Queue(e.to_string()))
                        .and_then(|q| q.page(offset));
                    PlayerCommand::PageReady(session, offset, result)
                }
                QueueRequest::Resolve(step, mode, session) => {
                    let result = source
                        .as_mut()
                        .map_err(|e| SpotibeeError::Queue(e.to_string()))
                        .and_then(|queue| {
                            match step {
                                Step::Next(manual) if !queue.next(mode, manual)? => {
                                    return Ok(None);
                                }
                                Step::Previous => queue.previous()?,
                                _ => {}
                            }
                            queue.candidate().map(Some)
                        });
                    PlayerCommand::Resolved { session, result }
                }
            };
            if output.send(reply).is_err() {
                break;
            }
        }
    }

    /// Recupera somente a sessão do desktop, sem iniciar decoder ou saída.
    pub fn restore_desktop(&self, config: AppConfig) -> Result<()> {
        let output = self.cmd_tx.clone();
        self.read_queue(Box::new(move || {
            let loaded = Database::open(config.db_path()).and_then(ActiveQueue::restore);
            let (q, state) = match loaded {
                Ok(Some(saved)) => saved,
                Ok(None) => return,
                Err(e) => {
                    let _ = output.send(PlayerCommand::SessionError(None, e.to_string()));
                    return;
                }
            };
            let mut queue = match q.candidate() {
                Ok(queue) => queue,
                Err(e) => {
                    let _ = output.send(PlayerCommand::SessionError(None, e.to_string()));
                    return;
                }
            };
            queue.set_repeat_mode(state.repeat_mode);
            let (requests, input) = output.related();
            let nav = Navigation {
                session: Arc::new(()),
                requests,
                pending: 0,
                failed: 0,
                staged: false,
            };
            if output
                .send(PlayerCommand::RestoreDesktop(Box::new((
                    nav,
                    queue,
                    state,
                    q.resume_next,
                ))))
                .is_ok()
            {
                Self::serve_catalog(Ok(q), input, output);
            }
        }))
    }

    pub fn save_desktop(&self) -> Result<()> {
        self.send(PlayerCommand::SaveDesktop(None))
    }

    pub fn flush_desktop(&self) -> Result<()> {
        self.freeze_at_exit()?;
        let (tx, rx) = mpsc::channel();
        let deadline = Instant::now() + Duration::from_secs(2);
        self.send(PlayerCommand::SaveDesktop(Some(SaveAck {
            deadline,
            reply: tx,
        })))?;
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| SpotibeeError::Queue("Gravação da sessão sem confirmação".into()))?
    }

    pub fn set_shuffle(&self, enabled: bool) -> Result<()> {
        let seed = enabled.then(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as i64
        });
        self.send(PlayerCommand::Edit(Edit::Shuffle(seed)))
    }

    pub fn move_occurrence(&self, id: i64, anchor: i64, after: bool) -> Result<()> {
        self.send(PlayerCommand::Edit(Edit::Move(id, anchor, after)))
    }

    pub fn remove_occurrence(&self, id: i64) -> Result<()> {
        self.send(PlayerCommand::Edit(Edit::Remove(id)))
    }

    pub fn enqueue(&self, id: i64, next: bool) -> Result<()> {
        self.send(PlayerCommand::Edit(Edit::Insert(id, next)))
    }

    pub fn request_queue_page(&self, offset: usize) -> Result<()> {
        self.send(PlayerCommand::Page(offset))
    }

    pub fn pause(&self) -> Result<()> {
        self.send(PlayerCommand::Pause)
    }

    /// Retoma a pausa ou reabre a faixa atual se a reprodução já terminou.
    pub fn resume(&self) -> Result<()> {
        self.send(PlayerCommand::Resume(self.atomics.epoch()))
    }

    pub fn toggle_pause(&self) -> Result<()> {
        self.send(PlayerCommand::TogglePause(self.atomics.epoch()))
    }

    pub fn stop(&self) -> Result<()> {
        self.send(PlayerCommand::Stop)
    }

    pub fn seek_ms(&self, target_ms: u64) -> Result<()> {
        self.send(PlayerCommand::SeekMs(target_ms))
    }

    pub fn seek_relative_ms(&self, delta_ms: i64) -> Result<()> {
        self.send(PlayerCommand::SeekRelativeMs(delta_ms))
    }

    pub fn set_volume(&self, volume: f32) -> Result<()> {
        self.send(PlayerCommand::SetVolume(checked_volume(volume)?))
    }

    pub fn next(&self) -> Result<()> {
        self.send(PlayerCommand::Next)
    }

    pub fn previous(&self) -> Result<()> {
        self.send(PlayerCommand::Previous)
    }

    pub fn set_repeat_mode(&self, mode: RepeatMode) -> Result<()> {
        self.send(PlayerCommand::SetRepeatMode(mode))
    }

    /// Totais cumulativos do callback, lidos fora do caminho de áudio.
    pub fn output_metrics(&self) -> super::output::OutputMetrics {
        self.atomics.metrics()
    }

    /// Retorna o estado atual para renderização nos clientes.
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let guard = match self.ui_state.lock() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };

        let sample_rate = u64::from(guard.output_sample_rate.max(1));
        let played_frames = self.atomics.frames_for(guard.sequence);
        let position_ms = played_frames
            .saturating_mul(1_000)
            .checked_div(sample_rate)
            .unwrap_or(0);
        let position_ms = if guard.duration_ms > 0 {
            position_ms.min(guard.duration_ms)
        } else {
            position_ms
        };

        PlaybackSnapshot {
            status: guard.status,
            current_track: guard.current_track,
            queue_index: guard.queue_index,
            occurrence_id: guard.occurrence_id,
            queue_len: guard.queue_len,
            position_ms,
            duration_ms: guard.duration_ms,
            volume: self.atomics.volume(),
            shuffle: guard.shuffle,
            repeat_mode: guard.repeat_mode,
        }
    }

    /// Consome o próximo evento disponível sem bloquear.
    pub fn try_recv_event(&self) -> Result<Option<PlayerEvent>> {
        match self.event_rx.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(SpotibeeError::Audio(
                "thread de áudio encerrada inesperadamente".to_string(),
            )),
        }
    }

    fn send(&self, cmd: PlayerCommand) -> Result<()> {
        if matches!(
            cmd,
            PlayerCommand::Stop
                | PlayerCommand::LoadQueue { .. }
                | PlayerCommand::Next
                | PlayerCommand::Previous
                | PlayerCommand::Shutdown
                | PlayerCommand::SeekMs(_)
                | PlayerCommand::SeekRelativeMs(_)
        ) {
            self.cancel_list();
        }
        if self.cmd_tx.saturated() && !matches!(cmd, PlayerCommand::Stop | PlayerCommand::Shutdown)
        {
            return Err(SpotibeeError::Busy);
        }
        self.cmd_tx.send(cmd)
    }
}

impl Drop for PlayerController {
    fn drop(&mut self) {
        self.atomics.cancel();
        let _ = self.cmd_tx.send(PlayerCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let deadline = Instant::now() + Duration::from_millis(500);
            while !handle.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(2));
            }
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                warn!("prazo de encerramento da engine excedido");
            }
        }
    }
}

struct AudioWorker {
    cmd_rx: Rx<PlayerCommand>,
    event_tx: Tx<PlayerEvent>,
    atomics: Arc<SharedAudioAtomics>,
    ui_state: Arc<Mutex<SharedUiState>>,

    queue: PlaybackQueue,
    navigation: Option<Navigation>,
    output: Option<AudioOutput>,
    selected: Option<String>,
    recovery: Option<recovery::Recovery>,
    watchdog: recovery::Watchdog,
    opening: Arc<std::sync::atomic::AtomicBool>,
    eq_settings: crate::EqSettings,
    eq: Option<LiveEq>,
    gain_mode: crate::GainMode,
    gain: crate::audio::gain::GainStage,
    gain_query: Option<gain::Pending>,
    transition: Option<transition::Transition>,
    after_boundary: std::collections::VecDeque<PlayerCommand>,
    tail_finished: bool,
    preparation: preparation::Preparation,
    decoder: Option<AudioDecoder>,
    converter: Option<PcmConverter>,

    raw_buf: Vec<f32>,
    pcm_buf: Vec<f32>,
    pcm_offset: usize,

    status: PlaybackStatus,
    decoder_eof: bool,
    seeked_to_end: bool,
    restored_seek: Option<u64>,
    session_id: u64,
    revision: u64,
    resume_next: bool,
    execution: u64,
    start_at: Option<u64>,
    confirmed: bool,
    running: bool,
}

impl AudioWorker {
    fn new(
        cmd_rx: Rx<PlayerCommand>,
        event_tx: Tx<PlayerEvent>,
        atomics: Arc<SharedAudioAtomics>,
        ui_state: Arc<Mutex<SharedUiState>>,
    ) -> Self {
        Self {
            cmd_rx,
            event_tx,
            atomics,
            ui_state,
            queue: PlaybackQueue::default(),
            navigation: None,
            output: None,
            selected: None,
            recovery: None,
            watchdog: Default::default(),
            opening: Arc::default(),
            eq_settings: Default::default(),
            eq: None,
            gain_mode: Default::default(),
            gain: Default::default(),
            gain_query: None,
            transition: None,
            after_boundary: Default::default(),
            tail_finished: false,
            preparation: Default::default(),
            decoder: None,
            converter: None,
            raw_buf: Vec::with_capacity(8192),
            pcm_buf: Vec::with_capacity(8192),
            pcm_offset: 0,
            status: PlaybackStatus::Stopped,
            decoder_eof: false,
            seeked_to_end: false,
            restored_seek: None,
            session_id: 0,
            revision: 0,
            resume_next: false,
            execution: 0,
            start_at: None,
            confirmed: false,
            running: true,
        }
    }

    fn run(&mut self, on_processed: impl Fn()) {
        while self.running {
            if self.atomics.cancelled() {
                self.stop_playback(false);
                return;
            }
            let execution = self.execution;
            self.synchronize_transition();
            if self.execution != execution {
                on_processed();
            }
            if self.watch_output(Instant::now()) {
                on_processed();
            }
            let playing = self.status == PlaybackStatus::Playing && self.decoder.is_some();
            let mut pending = if playing {
                self.cmd_rx.try_recv().ok()
            } else if self.output.is_some() || self.recovery.is_some() {
                match self.cmd_rx.wait() {
                    Ok(first) => Some(first),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                let Ok(first) = self.cmd_rx.recv() else {
                    return;
                };
                Some(first)
            };
            for _ in 1..8 {
                let Ok(cmd) = self.cmd_rx.try_recv() else {
                    break;
                };
                if !matches!(
                    (&pending, &cmd),
                    (
                        Some(PlayerCommand::SetVolume(_)),
                        PlayerCommand::SetVolume(_)
                    ) | (Some(PlayerCommand::Eq(_)), PlayerCommand::Eq(_))
                        | (Some(PlayerCommand::SeekMs(_)), PlayerCommand::SeekMs(_))
                ) && let Some(prev) = pending.take()
                {
                    self.handle_command(prev);
                    on_processed();
                    if !self.running {
                        return;
                    }
                }
                pending = Some(cmd);
            }
            if let Some(cmd) = pending {
                self.handle_command(cmd);
                on_processed();
            }
            if self.running && self.status == PlaybackStatus::Playing && self.decoder.is_some() {
                self.pump_audio();
            }
        }
    }

    fn failure(
        &self,
        kind: FailureKind,
        message: impl Into<String>,
        recoverable: bool,
    ) -> PlayerEvent {
        PlayerEvent::Error(PlaybackFailure {
            kind,
            message: message.into(),
            recoverable,
            session: self.session_id,
            queue_index: self.queue.current_index(),
            occurrence_id: self.queue.active_id.or(self.queue.occurrence_id),
        })
    }

    fn report(&self, kind: FailureKind, message: impl Into<String>, recoverable: bool) {
        let _ = self.event_tx.send(self.failure(kind, message, recoverable));
    }

    fn handle_command(&mut self, cmd: PlayerCommand) {
        if self.atomics.cancelled() && !matches!(cmd, PlayerCommand::Shutdown) {
            self.running = false;
            return;
        }
        let Some(cmd) = self.before_command(cmd) else {
            return;
        };
        if let PlayerCommand::Resume(epoch) | PlayerCommand::TogglePause(epoch) = &cmd {
            if *epoch != self.atomics.epoch() {
                return;
            }
            if let Some(incident) = &self.recovery
                && incident.exhausted()
            {
                self.retry_output();
                return;
            }
        }
        if self.recovery.is_some()
            && matches!(
                cmd,
                PlayerCommand::Resume(_)
                    | PlayerCommand::TogglePause(_)
                    | PlayerCommand::Next
                    | PlayerCommand::Previous
                    | PlayerCommand::SeekMs(_)
                    | PlayerCommand::SeekRelativeMs(_)
            )
        {
            return;
        }
        if matches!(
            cmd,
            PlayerCommand::Edit(_)
                | PlayerCommand::LoadQueue { .. }
                | PlayerCommand::Stop
                | PlayerCommand::SetRepeatMode(_)
        ) {
            self.revision = self.revision.wrapping_add(1);
            self.preparation.cancel();
        }
        if matches!(
            cmd,
            PlayerCommand::SelectOutput(_)
                | PlayerCommand::Edited(..)
                | PlayerCommand::SeekMs(_)
                | PlayerCommand::SeekRelativeMs(_)
                | PlayerCommand::Next
                | PlayerCommand::Previous
        ) {
            self.preparation.cancel();
        }
        match cmd {
            PlayerCommand::PreparedList(list) => self.install_list(*list),
            PlayerCommand::Eq(settings) => {
                self.eq_settings = settings;
                if let Some(eq) = &mut self.eq {
                    eq.select(settings);
                }
                if let Some(step) = &mut self.transition
                    && let Some(eq) = &mut step.eq
                {
                    eq.select(settings);
                }
                let mut ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
                Arc::make_mut(&mut ui.eq).requested = settings;
            }
            PlayerCommand::Gain(mode) => self.select_gain(mode),
            PlayerCommand::Preview(reply) => self.preview(reply),
            PlayerCommand::RetryOutput => self.retry_output(),
            PlayerCommand::SessionError(session, message) => {
                let current = match session {
                    Some(id) => self
                        .navigation
                        .as_ref()
                        .is_some_and(|nav| Arc::ptr_eq(&nav.session, &id)),
                    None => self.session_id == 0,
                };
                if current {
                    self.report(FailureKind::Session, message, false);
                }
            }
            PlayerCommand::RestoreDesktop(saved) => {
                if self.session_id == 0
                    && self.navigation.is_none()
                    && self.queue.current().is_none()
                {
                    let (nav, queue, state, resume_next) = *saved;
                    self.resume_next = resume_next;
                    let seek = state.seek_ms;
                    self.navigation = Some(nav);
                    self.queue = queue;
                    self.session_id = self.session_id.wrapping_add(1);
                    self.confirmed = true;
                    self.atomics.set_volume(state.volume);
                    self.atomics.set_paused(true);
                    if self.queue.current().is_some() {
                        self.restore_seek(seek);
                        self.set_status(PlaybackStatus::Paused);
                    } else {
                        self.set_status(PlaybackStatus::Stopped);
                    }
                    let _ = self.event_tx.send(PlayerEvent::QueueChanged);
                }
            }
            PlayerCommand::Freeze(ack) => {
                let result = self.freeze();
                let _ = ack.send(result);
            }
            PlayerCommand::SaveDesktop(ack) => {
                if self.confirmed
                    && self.start_at.is_none()
                    && let Some(nav) = &self.navigation
                {
                    let state = PlaybackState {
                        current_position: self.queue.current_index(),
                        volume: self.atomics.volume(),
                        seek_ms: self.current_position_ms(),
                        repeat_mode: self.queue.repeat_mode(),
                        shuffle: self.queue.shuffled,
                    };
                    let id = if self.status == PlaybackStatus::Stopped {
                        None
                    } else {
                        self.queue.active_id
                    };
                    if nav
                        .requests
                        .send(QueueRequest::Save(
                            nav.session.clone(),
                            state,
                            id,
                            self.waiting_next(),
                            ack,
                        ))
                        .is_err()
                    {
                        self.report(FailureKind::Session, "Leitor da sessão encerrado", false);
                    }
                } else if let Some(tx) = ack {
                    let _ = tx.reply.send(Ok(()));
                }
            }
            PlayerCommand::LoadQueue {
                mut queue,
                navigation,
                initial_seek_ms,
            } => {
                self.recovery = None;
                queue.set_repeat_mode(self.queue.repeat_mode());
                self.session_id = self.session_id.wrapping_add(1);
                self.confirmed = false;
                self.restored_seek = None;
                self.navigation = navigation;
                self.queue = queue;
                if self.navigation.is_some() {
                    self.stop_playback(false);
                    self.restored_seek = (initial_seek_ms > 0).then_some(initial_seek_ms);
                    if self.navigation.as_ref().is_some_and(|nav| nav.staged) {
                        let _ = self.event_tx.send(PlayerEvent::QueueChanged);
                    } else {
                        self.navigate(Step::Current);
                    }
                } else {
                    self.open_current_track(initial_seek_ms);
                }
            }
            PlayerCommand::Resolved { session, result } => {
                let Some(nav) = &mut self.navigation else {
                    return;
                };
                if !Arc::ptr_eq(&session, &nav.session) {
                    return;
                }
                nav.pending -= 1;
                if nav.pending > 0 {
                    return;
                }
                match result {
                    Ok(Some(mut queue)) => {
                        queue.set_repeat_mode(self.queue.repeat_mode());
                        self.queue = queue;
                        let seek = self.restored_seek.take().unwrap_or(0);
                        self.open_current_track(seek);
                    }
                    Ok(None) => {
                        nav.failed = 0;
                        self.stop_playback(true)
                    }
                    Err(
                        err @ (SpotibeeError::NotFound(_)
                        | SpotibeeError::Offline(_)
                        | SpotibeeError::Io(_)),
                    ) => self.skip_failed(err),
                    Err(err) => self.change_track(Err(err)),
                }
            }
            PlayerCommand::Edit(edit) => {
                if let Some(nav) = &self.navigation {
                    let _ = nav
                        .requests
                        .send(QueueRequest::Edit(nav.session.clone(), edit, None));
                } else {
                    self.report(
                        FailureKind::Queue,
                        "Inicie uma fila para adicionar faixas.",
                        false,
                    );
                }
            }
            PlayerCommand::Edited(session, result) => {
                if self
                    .navigation
                    .as_ref()
                    .is_some_and(|nav| Arc::ptr_eq(&nav.session, &session))
                {
                    match result {
                        Ok((mut queue, removed)) => {
                            let had_successor =
                                self.queue.current_index().is_some_and(|i| i < queue.len());
                            queue.set_repeat_mode(self.queue.repeat_mode());
                            self.queue = queue;
                            self.revision = self.revision.wrapping_add(1);
                            if removed {
                                let playing = self.status == PlaybackStatus::Playing
                                    && (self.queue.repeat_mode() == RepeatMode::All
                                        || had_successor);
                                self.stop_playback(false);
                                if playing && self.queue.len() > 0 {
                                    self.navigate(Step::Current);
                                }
                            } else {
                                self.sync_ui_state();
                            }
                            let _ = self.event_tx.send(PlayerEvent::QueueChanged);
                        }
                        Err(e) => {
                            self.report(FailureKind::Queue, e.to_string(), false);
                        }
                    }
                }
            }
            PlayerCommand::Page(offset) => {
                if let Some(nav) = &self.navigation {
                    let _ = nav
                        .requests
                        .send(QueueRequest::Page(nav.session.clone(), offset));
                }
            }
            PlayerCommand::PageReady(session, offset, result) => {
                if self
                    .navigation
                    .as_ref()
                    .is_some_and(|nav| Arc::ptr_eq(&nav.session, &session))
                {
                    let _ = self.event_tx.send(match result {
                        Ok(items) => PlayerEvent::QueuePage { offset, items },
                        Err(err) => self.failure(FailureKind::Queue, err.to_string(), false),
                    });
                }
            }
            PlayerCommand::Pause => {
                if self.status == PlaybackStatus::Playing {
                    self.atomics.set_paused(true);
                    self.set_status(PlaybackStatus::Paused);
                }
            }
            PlayerCommand::Resume(_) | PlayerCommand::TogglePause(_)
                if self.restored_seek.is_some() =>
            {
                if std::mem::take(&mut self.resume_next) {
                    self.navigate(Step::Next(false));
                } else {
                    self.navigate(Step::Current);
                }
            }
            PlayerCommand::Resume(_) => {
                if self.status == PlaybackStatus::Stopped && self.queue.current().is_some() {
                    self.navigate(Step::Current);
                } else if self.status == PlaybackStatus::Paused && self.decoder.is_some() {
                    self.atomics.set_paused(false);
                    self.set_status(PlaybackStatus::Playing);
                }
            }
            PlayerCommand::TogglePause(_) => match self.status {
                PlaybackStatus::Playing => {
                    self.atomics.set_paused(true);
                    self.set_status(PlaybackStatus::Paused);
                }
                PlaybackStatus::Paused if self.decoder.is_some() => {
                    self.atomics.set_paused(false);
                    self.set_status(PlaybackStatus::Playing);
                }
                _ => {}
            },
            PlayerCommand::Stop => {
                self.session_id = self.session_id.wrapping_add(1);
                // Descarte respostas em trânsito sem perder a fonte paginada ao retomar.
                if let Some(nav) = &mut self.navigation
                    && nav.pending > 0
                    && let (Some(index), Some(track)) =
                        (self.queue.current_index(), self.queue.current())
                {
                    nav.session = Arc::new(());
                    nav.pending = 0;
                    let _ = nav
                        .requests
                        .send(QueueRequest::Restore(index, track.clone()));
                }
                self.restored_seek = None;
                self.stop_playback(false);
            }
            PlayerCommand::SeekMs(target_ms) => {
                if self.navigation.as_ref().is_some_and(|n| n.pending > 0) {
                    self.restored_seek = Some(target_ms);
                } else {
                    self.perform_seek(target_ms);
                }
            }
            PlayerCommand::SeekRelativeMs(delta)
                if self.navigation.as_ref().is_some_and(|n| n.pending > 0) =>
            {
                self.restored_seek = Some(
                    self.restored_seek
                        .unwrap_or_default()
                        .saturating_add_signed(delta),
                );
            }
            PlayerCommand::SeekRelativeMs(delta) if self.restored_seek.is_some() => {
                self.restore_seek(self.current_position_ms().saturating_add_signed(delta));
            }
            PlayerCommand::SeekRelativeMs(delta_ms) => {
                let Some(decoder) = &self.decoder else {
                    return;
                };
                // O snapshot do cliente pode anteceder o último seek. A duração
                // exata já aponta para EOF em formatos como FLAC.
                let current_ms = self.current_position_ms();
                let duration = decoder.spec().duration_ms;
                let mut target = current_ms.saturating_add_signed(delta_ms);
                if duration > 0 {
                    target = target.min(duration - 1);
                }
                // A posição real pode ser o início do último pacote. Repetir
                // o salto até o fim reiniciaria o mesmo trecho de áudio.
                if target != current_ms && !(delta_ms > 0 && self.seeked_to_end) {
                    self.perform_seek(target);
                }
            }
            PlayerCommand::SelectOutput(id) => {
                if let Err(err) = self.switch_output(id, AudioOutput::open) {
                    self.report(FailureKind::Output, err.to_string(), true);
                }
            }
            PlayerCommand::SetVolume(vol) => {
                self.atomics.set_volume(vol);
            }
            PlayerCommand::Next => {
                self.navigate(Step::Next(true));
            }
            PlayerCommand::Previous => {
                if restart_on_previous(self.current_position_ms()) {
                    self.perform_seek(0);
                } else {
                    self.navigate(Step::Previous);
                }
            }
            PlayerCommand::SetRepeatMode(mode) => {
                self.queue.set_repeat_mode(mode);
                self.sync_ui_state();
            }
            PlayerCommand::Shutdown => {
                self.stop_playback(false);
                self.running = false;
            }
        }
    }

    fn navigate(&mut self, step: Step) {
        self.revision = self.revision.wrapping_add(1);
        if !matches!(step, Step::Current) {
            self.restored_seek = None;
        }
        if let Some(nav) = &mut self.navigation {
            if nav
                .requests
                .send(QueueRequest::Resolve(
                    step,
                    self.queue.repeat_mode(),
                    nav.session.clone(),
                ))
                .is_ok()
            {
                nav.pending += 1;
            } else {
                self.change_track(Err(SpotibeeError::Queue("leitor encerrado".into())));
            }
            return;
        }
        let result = match step {
            Step::Current => Ok(true),
            Step::Next(manual) => self.queue.advance_next(manual),
            Step::Previous => self.queue.advance_previous(),
        };
        self.change_track(result);
    }

    fn change_track(&mut self, result: Result<bool>) {
        match result {
            Ok(true) => self.open_current_track(0),
            Ok(false) => self.stop_playback(true),
            Err(err) => {
                self.report(FailureKind::Queue, err.to_string(), false);
                self.stop_playback(false);
            }
        }
    }

    fn skip_failed(&mut self, err: SpotibeeError) {
        let kind = match &err {
            SpotibeeError::Offline(_) => FailureKind::Offline,
            SpotibeeError::NotFound(_) => FailureKind::Missing,
            SpotibeeError::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
                FailureKind::Missing
            }
            SpotibeeError::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                FailureKind::Permission
            }
            _ => FailureKind::Decode,
        };
        let advance = self.navigation.as_mut().is_some_and(|nav| {
            nav.failed += 1;
            self.confirmed
                && nav.failed < self.queue.len()
                && (self.queue.repeat_mode() == RepeatMode::All
                    || self
                        .queue
                        .current_index()
                        .is_some_and(|i| i + 1 < self.queue.len()))
        });
        self.report(kind, err.to_string(), advance);
        self.stop_playback(false);
        if advance {
            self.navigate(Step::Next(true));
        }
    }

    fn switch_output(
        &mut self,
        id: Option<String>,
        open: impl FnOnce(u32, Arc<SharedAudioAtomics>, Option<&str>) -> Result<AudioOutput>,
    ) -> Result<()> {
        let Some(decoder) = self.decoder.as_ref() else {
            self.selected = id;
            self.sync_ui_state();
            return Ok(());
        };
        let rate = decoder.spec().sample_rate;
        let previous = self.status;
        self.atomics.set_paused(true);
        self.set_status(PlaybackStatus::Paused);
        let ms = self.current_position_ms();
        let next = open(rate, self.atomics.clone(), id.as_deref())?;
        self.install_output(next, ms)?;
        if self.recovery.take().is_some() {
            self.atomics.invalidate_play();
        }
        self.selected = id;
        self.atomics.set_paused(previous != PlaybackStatus::Playing);
        self.set_status(previous);
        Ok(())
    }

    // Prepara o novo decoder em separado. Até a confirmação, o anterior
    // continua disponível em pausa com seu próprio ring.
    fn install_output(&mut self, output: AudioOutput, ms: u64) -> Result<()> {
        let track = self
            .queue
            .current()
            .ok_or_else(|| SpotibeeError::Queue("sem faixa atual".into()))?;
        let mut decoder = AudioDecoder::open(&track.path, track.duration_ms)?;
        if ms > 0 {
            decoder.seek_exact_ms(ms)?;
        }
        let converter =
            PcmConverter::for_output(decoder.spec(), output.sample_rate, output.channels)?;
        let frames = ms
            .saturating_mul(u64::from(output.sample_rate))
            .div_ceil(1000);
        if let Some(old) = &self.output {
            old.disable();
        }
        output.enable();
        self.output = Some(output);
        self.watchdog = Default::default();
        self.atomics.clear_flush();
        self.atomics.set_played_frames(frames);
        self.decoder = Some(decoder);
        self.converter = Some(converter);
        self.reset_eq();
        self.reset_gain_clock();
        self.raw_buf.clear();
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.tail_finished = false;
        self.decoder_eof = false;
        self.seeked_to_end = false;
        self.restored_seek = None;
        Ok(())
    }

    fn open_current_track(&mut self, initial_seek_ms: u64) {
        self.open_current_track_with(initial_seek_ms, AudioOutput::open);
    }

    fn open_current_track_with(
        &mut self,
        initial_seek_ms: u64,
        open: impl FnOnce(u32, Arc<SharedAudioAtomics>, Option<&str>) -> Result<AudioOutput>,
    ) {
        let Some(track) = self.queue.current().cloned() else {
            self.stop_playback(true);
            return;
        };

        self.preparation.cancel();
        let mut decoder = match AudioDecoder::open(&track.path, track.duration_ms) {
            Ok(d) => d,
            Err(err) => {
                warn!(path=%track.path.display(),error=%err,"falha ao abrir faixa");
                self.skip_failed(err);
                return;
            }
        };

        let spec = decoder.spec();

        let reuse_output = self.output.is_some();
        if !reuse_output {
            match open(
                spec.sample_rate,
                Arc::clone(&self.atomics),
                self.selected.as_deref(),
            ) {
                Ok(out) => {
                    out.enable();
                    self.output = Some(out);
                }
                Err(err) => {
                    warn!(error = %err, "falha ao inicializar saída cpal");
                    self.report(FailureKind::Output, err.to_string(), false);
                    self.stop_playback(false);
                    return;
                }
            }
        }

        let (out_rate, out_channels) = match self.output.as_ref() {
            Some(o) => (o.sample_rate, o.channels),
            None => return,
        };

        let converter = match PcmConverter::for_output(spec, out_rate, out_channels) {
            Ok(c) => c,
            Err(err) => return self.change_track(Err(err)),
        };

        // Anéis novos já estão vazios. O primeiro callback pode demorar
        // mais que o prazo de limpeza enquanto o dispositivo desperta.
        if reuse_output && !self.flush_ring_buffer() {
            self.pending_seek(initial_seek_ms, "limpeza da saída sem confirmação");
            return;
        }
        self.raw_buf.clear();
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.tail_finished = false;
        self.decoder_eof = false;

        let actual_ms = if initial_seek_ms > 0 {
            match decoder.seek_ms(initial_seek_ms) {
                Ok(actual) => actual,
                Err(err) => return self.pending_seek(initial_seek_ms, &err.to_string()),
            }
        } else {
            0
        };
        let initial_frames = actual_ms
            .saturating_mul(u64::from(out_rate))
            .checked_div(1_000)
            .unwrap_or(0);
        self.atomics.set_played_frames(initial_frames);
        self.start_at = Some(self.atomics.metrics().media_frames);
        self.request_gain(true);
        self.seeked_to_end = false;
        self.decoder = Some(decoder);
        self.converter = Some(converter);
        self.reset_eq();
        self.status = PlaybackStatus::Playing;
        self.atomics.set_paused(false);
        let _ = self
            .event_tx
            .send(PlayerEvent::StateChanged(PlaybackStatus::Playing));
    }

    fn restore_seek(&mut self, ms: u64) {
        let ms = self
            .queue
            .current()
            .filter(|t| t.duration_ms > 0)
            .map_or(ms, |t| ms.min(t.duration_ms - 1));
        self.restored_seek = Some(ms);
        self.atomics
            .set_played_frames(ms.saturating_mul(44100).div_ceil(1000));
    }

    fn pending_seek(&mut self, position: u64, reason: &str) {
        self.atomics.set_paused(true);
        self.decoder = None;
        self.output = None;
        self.reset_eq();
        self.atomics.clear_flush();
        self.converter = None;
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.restore_seek(position);
        self.set_status(PlaybackStatus::Paused);
        self.report(
            FailureKind::Seek,
            format!("{reason}. Play tenta novamente. Salte para zero para reiniciar."),
            true,
        );
    }

    fn perform_seek(&mut self, target_ms: u64) {
        self.resume_next = false;
        if self.restored_seek.is_some() {
            self.restore_seek(target_ms);
            return;
        }
        let confirmed = self.current_position_ms();
        let Some(decoder) = self.decoder.as_mut() else {
            return;
        };
        let out_rate = self
            .output
            .as_ref()
            .map(|o| o.sample_rate)
            .unwrap_or(44_100);

        match decoder.seek_ms(target_ms) {
            Ok(actual_ms) => {
                let duration = decoder.spec().duration_ms;
                self.seeked_to_end = duration > 0 && target_ms >= duration - 1;
                if !self.flush_ring_buffer() {
                    return self.pending_seek(confirmed, "limpeza da saída sem confirmação");
                }
                if let Some(conv) = self.converter.as_mut() {
                    conv.reset();
                }
                self.raw_buf.clear();
                self.pcm_buf.clear();
                self.pcm_offset = 0;
                self.tail_finished = false;
                self.decoder_eof = false;

                let frames = actual_ms
                    .saturating_mul(u64::from(out_rate))
                    .checked_div(1_000)
                    .unwrap_or(0);
                self.atomics.set_played_frames(frames);
                self.reset_eq();
                self.reset_gain_clock();
                debug!(target_ms, actual_ms, "seek aplicado");
            }
            Err(err) => {
                warn!(target_ms, error = %err, "seek falhou");
                self.pending_seek(confirmed, &err.to_string());
            }
        }
    }

    fn pump_audio(&mut self) {
        self.synchronize_transition();
        if self.status != PlaybackStatus::Playing || self.decoder.is_none() {
            return;
        }
        if !self.gain_ready() {
            return;
        }
        if self.event_tx.saturated() && self.decoder_eof && self.transition.is_none() {
            thread::sleep(Duration::from_millis(RING_WAIT_MS));
            return;
        }
        if self.transition.is_none() && (!self.tail_finished || self.preparation.pending()) {
            self.prepare_next();
        }
        // 1. Se há amostras PCM pendentes, empurra para o ring buffer lock-free.
        if self.pcm_offset < self.pcm_buf.len() {
            let pushed = self.push_pending_to_ring();
            if self.pcm_offset < self.pcm_buf.len() {
                if pushed == 0 {
                    thread::sleep(Duration::from_millis(RING_WAIT_MS));
                }
                return;
            }
            self.pcm_buf.clear();
            self.pcm_offset = 0;
        }

        // 2. EOF é o fim da leitura. A saída ainda pode conter PCM de A.
        if self.decoder_eof {
            self.finish_or_transition();
            return;
        }

        // 3. Decodifica o próximo pacote e converte canais/sample_rate se necessário.
        let Some(decoder) = self.decoder.as_mut() else {
            return;
        };
        self.raw_buf.clear();
        match decoder.decode_next(&mut self.raw_buf) {
            Ok(DecodeOutcome::Pending) => {}
            Ok(DecodeOutcome::Samples) => {
                let spec = decoder.spec();
                if let Some(converter) = self.converter.as_mut() {
                    if let Err(err) = converter.update_format(spec, &mut self.pcm_buf) {
                        return self.change_track(Err(err));
                    }
                    converter.process(&self.raw_buf, &mut self.pcm_buf);
                    self.pcm_offset = 0;
                    let _ = self.push_pending_to_ring();
                    if self.pcm_offset >= self.pcm_buf.len() {
                        self.pcm_buf.clear();
                        self.pcm_offset = 0;
                    }
                }
            }
            Ok(DecodeOutcome::Eof) => {
                if let Some(nav) = &mut self.navigation {
                    nav.failed = 0;
                }
                self.decoder_eof = true;
            }
            Err(err) => {
                warn!(error = %err, "erro durante decodificação contínua");
                self.skip_failed(err);
            }
        }
    }

    fn reset_eq(&mut self) {
        self.eq = None;
        self.ui_state.lock().unwrap_or_else(|e| e.into_inner()).eq = Arc::new(EqTimeline::new(
            self.eq_settings,
            self.output.as_ref().map(|o| o.sample_rate),
        ));
        if let Some(out) = &self.output {
            match LiveEq::new(
                out.sample_rate,
                out.channels,
                self.eq_settings,
                self.atomics.metrics().media_frames,
            ) {
                Ok(eq) => self.eq = Some(eq),
                Err(e) => self.report(FailureKind::Output, e.to_string(), true),
            }
        }
    }

    fn publish_eq(&mut self) {
        if let Some(eq) = &mut self.eq
            && eq.changed()
        {
            let mut ui = self.ui_state.lock().unwrap_or_else(|e| e.into_inner());
            eq.publish(
                Arc::make_mut(&mut ui.eq),
                self.atomics.metrics().media_frames,
            );
        }
    }

    fn push_pending_to_ring(&mut self) -> usize {
        let Some(output) = self.output.as_mut() else {
            return 0;
        };
        let remaining = self.pcm_buf.len().saturating_sub(self.pcm_offset);
        if remaining == 0 {
            return 0;
        }
        let free = output.producer.slots();
        if free > output.capacity * 3 / 4 {
            crate::service::verification::yield_to_audio();
        }
        let channels = usize::from(output.channels);
        let to_write = remaining.min(free) / channels * channels;
        if to_write == 0 {
            return 0;
        }

        let Ok(mut chunk) = output.producer.write_chunk(to_write) else {
            return 0;
        };
        let src = &mut self.pcm_buf[self.pcm_offset..self.pcm_offset + to_write];
        self.gain.process(src, channels);
        let failure = self.eq.as_mut().and_then(|eq| eq.process(src).err());
        let (first, second) = chunk.as_mut_slices();
        let first_len = first.len();
        first.copy_from_slice(&src[..first_len]);
        if !second.is_empty() {
            second.copy_from_slice(&src[first_len..]);
        }
        chunk.commit_all();
        self.pcm_offset += to_write;
        self.publish_eq();
        if let Some(e) = failure {
            self.report(FailureKind::Output, e.to_string(), true);
        }
        to_write
    }

    fn flush_ring_buffer(&self) -> bool {
        if self.output.is_none() {
            return true;
        }
        self.atomics.request_flush();
        // Aguarda brevemente o callback real-time drenar o buffer (evita sobras de áudio antigo).
        for _ in 0..20 {
            if self.atomics.cancelled() {
                return false;
            }
            if !self.atomics.is_flushing() {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        !self.atomics.is_flushing()
    }

    fn stop_playback(&mut self, notify_ended: bool) {
        self.gain_query = None;
        self.eq = None;
        self.gain = Default::default();
        self.start_at = None;
        self.resume_next = false;
        self.cancel_transition();
        self.after_boundary.clear();
        self.recovery = None;
        self.watchdog = Default::default();
        self.atomics.set_paused(true);
        self.output = None;
        self.atomics.set_played_frames(0);
        self.atomics.clear_flush();
        self.decoder = None;
        self.converter = None;
        self.raw_buf.clear();
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.tail_finished = false;
        self.decoder_eof = false;
        self.reset_gain_clock();
        self.reset_eq();
        self.set_status(PlaybackStatus::Stopped);

        if notify_ended {
            let _ = self.event_tx.send(PlayerEvent::PlaybackEnded);
        }
    }

    fn set_status(&mut self, status: PlaybackStatus) {
        self.status = status;
        self.sync_ui_state();
        let _ = self.event_tx.send(PlayerEvent::StateChanged(status));
    }

    fn current_position_ms(&self) -> u64 {
        let rate = self
            .output
            .as_ref()
            .map(|o| u64::from(o.sample_rate.max(1)))
            .unwrap_or(44_100);
        self.atomics
            .played_frames()
            .saturating_mul(1_000)
            .checked_div(rate)
            .unwrap_or(0)
    }

    fn sync_ui_state(&self) {
        if self.start_at.is_some() {
            return;
        }
        let mut guard = match self.ui_state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.sequence = self.atomics.sequence();
        guard.status = self.status;
        guard.current_track = self.queue.current().cloned();
        guard.queue_index = self.queue.current_index();
        guard.occurrence_id = self.queue.occurrence_id;
        guard.queue_len = self.queue.len();
        guard.duration_ms = self
            .decoder
            .as_ref()
            .map(|d| d.spec().duration_ms)
            .or_else(|| self.queue.current().map(|t| t.duration_ms))
            .unwrap_or(0);
        guard.output_sample_rate = self
            .output
            .as_ref()
            .map(|o| o.sample_rate)
            .unwrap_or(44_100);
        guard.output_status = Arc::new(OutputStatus {
            selected: self.selected.clone(),
            active: self.output.as_ref().map(|o| o.device.clone()),
            rate: self.output.as_ref().map_or(0, |o| o.sample_rate),
            channels: self.output.as_ref().map_or(0, |o| o.channels),
            sample_type: self
                .output
                .as_ref()
                .map(|o| o.sample_type.clone())
                .unwrap_or_default(),
        });
        guard.shuffle = self.queue.shuffled;
        guard.repeat_mode = self.queue.repeat_mode();
    }
}

fn restart_on_previous(position_ms: u64) -> bool {
    position_ms > 3_000
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    pub(super) fn track(id: i64, title: &str) -> TrackSummary {
        TrackSummary {
            id,
            title: title.into(),
            path: format!("{title}.wav").into(),
            artist: None,
            album: None,
            track_number: None,
            disc_number: 1,
            year: None,
            duration_ms: 5000,
            codec: "wav".into(),
            is_missing: false,
        }
    }

    #[test]
    fn transicao_revalida_caminho_mesmo_com_pagina_antecipada() {
        let mut queue = PlaybackQueue::paged(
            track(1, "A"),
            0,
            3,
            Box::new(|_, _| Ok(vec![track(1, "A"), track(2, "B"), track(3, "C")])),
        )
        .unwrap();
        queue.prefetch().unwrap();
        let mut refresh = |id| Ok(track(id, if id == 3 { "D" } else { "B" }));
        resolve_step(&mut queue, Step::Next(true), &mut refresh).unwrap();
        let selected = resolve_step(&mut queue, Step::Next(false), &mut refresh)
            .unwrap()
            .unwrap();
        assert_eq!(selected.current_index(), Some(2));
        assert_eq!(
            selected.current().unwrap().path,
            std::path::Path::new("D.wav")
        );
    }

    #[test]
    fn leitura_bloqueada_nao_impede_comandos_e_resposta_antiga_e_descartada() {
        let (ack, done) = mpsc::channel();
        let player = PlayerController::with_command_listener(1.0, move || {
            let _ = ack.send(());
        })
        .unwrap();
        let (release, wait) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        let timeout = Duration::from_secs(5);
        let mut calls = 0;
        player
            .load_paged_queue(
                track(1, "A"),
                0,
                1,
                |_, _| Ok(vec![]),
                move |_| {
                    calls += 1;
                    entered.send(calls).unwrap();
                    wait.recv_timeout(timeout).unwrap();
                    Err(SpotibeeError::Queue("resultado antigo".into()))
                },
            )
            .unwrap();
        started.recv_timeout(timeout).unwrap();
        done.recv_timeout(timeout).unwrap();
        player.stop().unwrap();
        done.recv_timeout(timeout).unwrap();
        release.send(()).unwrap();
        done.recv_timeout(timeout).unwrap();
        while let Some(event) = player.try_recv_event().unwrap() {
            assert!(!matches!(event, PlayerEvent::Error(_)));
        }
        assert_eq!(player.snapshot().status, PlaybackStatus::Stopped);
        player.resume().unwrap();
        assert_eq!(started.recv_timeout(timeout).unwrap(), 2);
        release.send(()).unwrap();
    }

    #[test]
    fn seeks_relativos_acumulam_e_respeitam_limites_em_pausa() {
        let wav = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
        crate::audio::decoder::tests::write_wav(wav.path(), 48_000, 12.);
        let atomics = Arc::new(SharedAudioAtomics::new(0.));
        let mut worker = AudioWorker::new(
            mailbox::channel().1,
            mailbox::channel().0,
            atomics.clone(),
            Arc::default(),
        );
        worker.decoder = Some(AudioDecoder::open(wav.path(), 0).unwrap());
        worker.status = PlaybackStatus::Playing;
        worker.handle_command(PlayerCommand::Pause);

        for (delta, expected) in [
            (5_000, 4_950..=5_000),
            (5_000, 9_900..=10_000),
            (15_000, 11_950..=11_999),
            (-15_000, 0..=0),
        ] {
            worker.handle_command(PlayerCommand::SeekRelativeMs(delta));
            // O Symphonia retorna a posição real do início do pacote.
            assert!(expected.contains(&worker.current_position_ms()));
            assert_eq!(worker.status, PlaybackStatus::Paused);
            assert!(atomics.is_paused());
        }

        worker.handle_command(PlayerCommand::SeekRelativeMs(15_000));
        assert!(worker.current_position_ms() > 11_950);
        // Simula o consumo de alguns frames do último pacote após retomar.
        worker.handle_command(PlayerCommand::Resume(0));
        atomics.add_played_frames(100);
        let frames = atomics.played_frames();
        worker.handle_command(PlayerCommand::SeekRelativeMs(5_000));
        assert_eq!(atomics.played_frames(), frames);
    }

    #[test]
    fn falhas_esgotam_candidatas_mesmo_em_repeticao() {
        let mut worker = AudioWorker::new(
            mailbox::channel().1,
            mailbox::channel().0,
            Arc::new(SharedAudioAtomics::new(0.)),
            Arc::default(),
        );
        let (requests, rx) = mailbox::channel();
        worker.navigation = Some(Navigation {
            requests,
            session: Arc::new(()),
            pending: 0,
            failed: 0,
            staged: false,
        });
        worker.queue = PlaybackQueue::single(track(1, "a"), 0, 2);
        worker.queue.set_repeat_mode(RepeatMode::All);
        worker.confirmed = true;
        worker.skip_failed(SpotibeeError::NotFound("a".into()));
        let QueueRequest::Resolve(Step::Next(true), _, session) = rx.try_recv().unwrap() else {
            panic!()
        };
        worker.handle_command(PlayerCommand::Resolved {
            session,
            result: Err(SpotibeeError::NotFound("b".into())),
        });
        assert!(rx.try_recv().is_err());
        assert_eq!(worker.status, PlaybackStatus::Stopped);
    }

    #[test]
    fn anterior_reinicia_somente_depois_de_tres_segundos() {
        assert!(!restart_on_previous(0));
        assert!(!restart_on_previous(3_000));
        assert!(restart_on_previous(3_001));
    }

    #[test]
    fn distingue_canal_vazio_de_thread_encerrada() {
        let mut controller = PlayerController::new(1.0).unwrap();
        assert_eq!(controller.try_recv_event().unwrap(), None);
        controller.send(PlayerCommand::Shutdown).unwrap();
        controller.worker.take().unwrap().join().unwrap();
        assert_eq!(
            controller.try_recv_event().unwrap(),
            Some(PlayerEvent::StateChanged(PlaybackStatus::Stopped))
        );
        assert!(matches!(
            controller.try_recv_event(),
            Err(SpotibeeError::Audio(_))
        ));
    }

    #[test]
    fn r06_volume_invalido_preserva_estado() {
        let p = PlayerController::new(0.4).unwrap();
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(PlayerController::new(v).is_err());
            assert!(p.set_volume(v).is_err());
            assert_eq!(p.snapshot().volume, 0.4);
        }
        assert_eq!(PlayerController::new(5.).unwrap().snapshot().volume, 2.);
        assert_eq!(PlayerController::new(-1.).unwrap().snapshot().volume, 0.);
    }

    #[test]
    fn mil_comandos_com_consumidor_lento_preservam_acoes() {
        let (ack, processed) = mpsc::channel();
        let player = PlayerController::with_command_listener(0., move || {
            thread::sleep(Duration::from_micros(50));
            let _ = ack.send(Instant::now());
        })
        .unwrap();
        let mut sent = Vec::new();
        let mut busy = 0;
        for i in 0..1000 {
            loop {
                let start = Instant::now();
                let result = match i {
                    400 | 401 => player.next(),
                    998 => player.set_volume(0.7),
                    999 => player.stop(),
                    _ => match i % 5 {
                        0 => player.set_volume(i as f32 / 1000.),
                        1 => player.seek_relative_ms(1),
                        2 => player.request_queue_page(i),
                        3 => player.pause(),
                        _ => player.set_repeat_mode(RepeatMode::Off),
                    },
                };
                if matches!(result, Err(SpotibeeError::Busy)) {
                    busy += 1;
                    thread::sleep(Duration::from_micros(60));
                    continue;
                }
                result.unwrap();
                sent.push(start);
                break;
            }
        }
        let mut latency: Vec<_> = sent
            .iter()
            .map(|t| {
                processed
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .duration_since(*t)
            })
            .collect();
        latency.sort();
        eprintln!(
            "elapsed p95 {:?}, máximo {:?}, tentativas sob pressão {busy}",
            latency[949], latency[999]
        );
        assert_eq!(player.snapshot().volume, 0.7);
        assert_eq!(player.snapshot().status, PlaybackStatus::Stopped);
        let mut ends = 0;
        while let Some(ev) = player.try_recv_event().unwrap() {
            if ev == PlayerEvent::PlaybackEnded {
                ends += 1;
            }
        }
        assert_eq!(ends, 2);
    }

    #[test]
    fn navegacao_e_paginas_seguem_ordem_mesmo_com_dois_avancos() {
        let mut worker = AudioWorker::new(
            mailbox::channel().1,
            mailbox::channel().0,
            Arc::new(SharedAudioAtomics::new(0.)),
            Arc::default(),
        );
        let (requests, mut rx) = mailbox::channel();
        worker.navigation = Some(Navigation {
            requests,
            session: Arc::new(()),
            pending: 0,
            failed: 0,
            staged: false,
        });
        worker.queue = PlaybackQueue::single(track(1, "a"), 0, 3);
        worker.handle_command(PlayerCommand::Next);
        worker.handle_command(PlayerCommand::Page(128));
        worker.handle_command(PlayerCommand::Next);
        worker.handle_command(PlayerCommand::Stop);
        assert!(matches!(
            rx.next(),
            Some(QueueRequest::Resolve(Step::Next(true), _, _))
        ));
        assert!(matches!(rx.next(), Some(QueueRequest::Page(_, 128))));
        assert!(matches!(
            rx.next(),
            Some(QueueRequest::Resolve(Step::Next(true), _, _))
        ));
        assert!(matches!(rx.next(), Some(QueueRequest::Restore(0, _))));
    }

    #[test]
    fn comandos_nao_esgotam_anel_e_limpeza_sem_resposta_pausa() {
        let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
        crate::audio::decoder::tests::write_wav(tmp.path(), 48000, 3.);
        let clock = Arc::new(SharedAudioAtomics::new(0.5));
        let (commands, input) = mailbox::channel();
        let (events, rx) = mailbox::channel();
        let mut worker = AudioWorker::new(input, events, clock.clone(), Arc::default());
        let (device, mut consumer) = AudioOutput::simulated();
        worker.output = Some(device);
        worker.decoder = Some(AudioDecoder::open(tmp.path(), 0).unwrap());
        worker.converter = Some(PcmConverter::new(48000, 48000, 2, 2).unwrap());
        worker.queue = PlaybackQueue::single(track(1, "a"), 0, 1);
        worker.status = PlaybackStatus::Playing;
        worker.pump_audio();
        for _ in 0..120 {
            commands
                .send(PlayerCommand::SetRepeatMode(RepeatMode::Off))
                .unwrap();
        }
        commands.send(PlayerCommand::SeekMs(1000)).unwrap();
        commands.send(PlayerCommand::Shutdown).unwrap();
        let consumer = std::cell::RefCell::new(&mut consumer);
        worker.run(|| {
            super::super::output::write_audio_callback(
                &mut [0f32; 128],
                &mut consumer.borrow_mut(),
                &clock,
                2,
            );
        });
        assert_eq!(clock.metrics().media_frames, 120 * 64);
        assert_eq!(clock.metrics().underruns, 0);
        assert!(
            rx.try_recv()
                .is_ok_and(|e| e == PlayerEvent::StateChanged(PlaybackStatus::Paused))
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(PlayerEvent::Error(PlaybackFailure {
                kind: FailureKind::Seek,
                recoverable: true,
                ..
            }))
        ));
    }

    #[test]
    fn posicao_de_retomada_pendente_nao_inicia_do_zero() {
        let (events, rx) = mailbox::channel();
        let mut worker = AudioWorker::new(
            mailbox::channel().1,
            events,
            Arc::new(SharedAudioAtomics::new(0.)),
            Arc::default(),
        );
        let mut t = track(5, "A");
        t.duration_ms = 180000;
        worker.queue = PlaybackQueue::single(t, 0, 1);
        worker.pending_seek(135000, "salto impossível");
        assert_eq!(worker.current_position_ms(), 135000);
        assert_eq!(worker.status, PlaybackStatus::Paused);
        assert!(!worker.confirmed);
        assert!(matches!(
            rx.try_recv(),
            Ok(PlayerEvent::StateChanged(PlaybackStatus::Paused))
        ));
        worker.handle_command(PlayerCommand::SeekMs(0));
        assert_eq!(worker.restored_seek, Some(0));
    }

    #[test]
    fn troca_de_saida_mantem_ponto_pausa_e_contagem() {
        let tmp = tempfile::NamedTempFile::with_suffix(".wav").unwrap();
        crate::audio::decoder::tests::write_wav(tmp.path(), 48000, 12.);
        for state in [
            PlaybackStatus::Playing,
            PlaybackStatus::Paused,
            PlaybackStatus::Stopped,
        ] {
            let clock = Arc::new(SharedAudioAtomics::new(0.4));
            let (events, rx) = mailbox::channel();
            let mut worker =
                AudioWorker::new(mailbox::channel().1, events, clock.clone(), Arc::default());
            let mut t = track(5, "a");
            t.path = tmp.path().to_owned();
            t.duration_ms = 12000;
            worker.queue = PlaybackQueue::single(t, 4, 9);
            worker.queue.set_repeat_mode(RepeatMode::One);
            worker.status = state;
            if state != PlaybackStatus::Stopped {
                worker.output = Some(AudioOutput::simulated().0);
                worker.decoder = Some(AudioDecoder::open(tmp.path(), 0).unwrap());
                clock.set_played_frames(480000);
            }
            worker
                .switch_output(Some("fone".into()), |_, _, id| {
                    assert_eq!(id, Some("fone"));
                    let mut d = AudioOutput::simulated().0;
                    d.sample_rate = 44100;
                    Ok(d)
                })
                .unwrap();
            assert_eq!(worker.status, state);
            assert_eq!(worker.queue.current_index(), Some(4));
            assert_eq!(worker.queue.repeat_mode(), RepeatMode::One);
            assert_eq!(clock.volume(), 0.4);
            if state != PlaybackStatus::Stopped {
                assert_eq!(clock.played_frames(), 441000);
                assert_eq!(clock.is_paused(), state == PlaybackStatus::Paused);
                assert!(
                    worker
                        .switch_output(Some("sumiu".into()), |_, _, _| Err(SpotibeeError::Offline(
                            "USB".into()
                        )))
                        .is_err()
                );
                assert!(clock.is_paused());
                assert_eq!(worker.current_position_ms(), 10000);
            }
            assert_eq!(worker.selected.as_deref(), Some("fone"));
            while let Ok(ev) = rx.try_recv() {
                assert!(!matches!(ev, PlayerEvent::TrackChanged { .. }));
            }
        }
    }
}

#[cfg(test)]
mod transition_tests;

#[cfg(test)]
mod start_tests;
