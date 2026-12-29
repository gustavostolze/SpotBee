use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tracing::{debug, info, warn};

use crate::audio::decoder::{AudioDecoder, DecodeOutcome};
use crate::audio::output::{AudioOutput, SharedAudioAtomics};
use crate::audio::resampler::PcmConverter;
use crate::error::{Result, SpotibeeError};
use crate::model::{PlaybackSnapshot, PlaybackStatus, PlayerEvent, RepeatMode, TrackSummary};
use crate::queue::QueueManager;

const IDLE_POLL_MS: u64 = 25;
const RING_WAIT_MS: u64 = 5;

/// Comandos aceitos pela thread de reprodução do `PlayerController`.
#[derive(Debug)]
enum PlayerCommand {
    LoadQueue {
        tracks: Vec<TrackSummary>,
        start_index: usize,
        initial_seek_ms: u64,
    },
    Pause,
    Resume,
    TogglePause,
    Stop,
    SeekMs(u64),
    SeekRelativeMs(i64),
    SetVolume(f32),
    Next,
    Previous,
    SetRepeatMode(RepeatMode),
    Shutdown,
}

/// Metadados de snapshot compartilhados apenas entre a thread decodificadora e a UI/CLI (NUNCA o callback `cpal`).
#[derive(Debug, Clone)]
struct SharedUiState {
    status: PlaybackStatus,
    current_track: Option<TrackSummary>,
    queue_index: Option<usize>,
    queue_len: usize,
    duration_ms: u64,
    output_sample_rate: u32,
    repeat_mode: RepeatMode,
}

impl Default for SharedUiState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Stopped,
            current_track: None,
            queue_index: None,
            queue_len: 0,
            duration_ms: 0,
            output_sample_rate: 44_100,
            repeat_mode: RepeatMode::Off,
        }
    }
}

/// Controlador público da engine de áudio (agnóstico de UI).
pub struct PlayerController {
    cmd_tx: Sender<PlayerCommand>,
    event_rx: Receiver<PlayerEvent>,
    atomics: Arc<SharedAudioAtomics>,
    ui_state: Arc<Mutex<SharedUiState>>,
    worker: Option<JoinHandle<()>>,
}

impl PlayerController {
    /// Inicializa o controlador e sua thread dedicada de decodificação/coordenação.
    /// O dispositivo de saída `cpal` só é aberto quando a reprodução efetivamente começa.
    pub fn new(initial_volume: f32) -> Result<Self> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let atomics = Arc::new(SharedAudioAtomics::new(initial_volume));
        let ui_state = Arc::new(Mutex::new(SharedUiState::default()));

        let worker_atomics = Arc::clone(&atomics);
        let worker_state = Arc::clone(&ui_state);

        let worker = thread::Builder::new()
            .name("spotibee-audio".to_string())
            .spawn(move || {
                let mut engine = AudioWorker::new(cmd_rx, event_tx, worker_atomics, worker_state);
                engine.run();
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
        })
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
            tracks,
            start_index,
            initial_seek_ms,
        })
    }

    pub fn pause(&self) -> Result<()> {
        self.send(PlayerCommand::Pause)
    }

    pub fn resume(&self) -> Result<()> {
        self.send(PlayerCommand::Resume)
    }

    pub fn toggle_pause(&self) -> Result<()> {
        self.send(PlayerCommand::TogglePause)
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
        self.atomics.set_volume(volume);
        self.send(PlayerCommand::SetVolume(volume))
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

    /// Retorna um snapshot instantâneo do estado atual para renderização na CLI ou UI.
    pub fn snapshot(&self) -> PlaybackSnapshot {
        let guard = match self.ui_state.lock() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };

        let sample_rate = u64::from(guard.output_sample_rate.max(1));
        let played_frames = self.atomics.played_frames();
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
            queue_len: guard.queue_len,
            position_ms,
            duration_ms: guard.duration_ms,
            volume: self.atomics.volume(),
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
        self.cmd_tx.send(cmd).map_err(|_| {
            SpotibeeError::Audio("thread da engine de áudio não está ativa".to_string())
        })
    }
}

impl Drop for PlayerController {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(PlayerCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

struct AudioWorker {
    cmd_rx: Receiver<PlayerCommand>,
    event_tx: Sender<PlayerEvent>,
    atomics: Arc<SharedAudioAtomics>,
    ui_state: Arc<Mutex<SharedUiState>>,

    queue: QueueManager,
    output: Option<AudioOutput>,
    decoder: Option<AudioDecoder>,
    converter: Option<PcmConverter>,

    raw_buf: Vec<f32>,
    pcm_buf: Vec<f32>,
    pcm_offset: usize,

    status: PlaybackStatus,
    decoder_eof: bool,
    running: bool,
}

impl AudioWorker {
    fn new(
        cmd_rx: Receiver<PlayerCommand>,
        event_tx: Sender<PlayerEvent>,
        atomics: Arc<SharedAudioAtomics>,
        ui_state: Arc<Mutex<SharedUiState>>,
    ) -> Self {
        Self {
            cmd_rx,
            event_tx,
            atomics,
            ui_state,
            queue: QueueManager::new(),
            output: None,
            decoder: None,
            converter: None,
            raw_buf: Vec::with_capacity(8192),
            pcm_buf: Vec::with_capacity(8192),
            pcm_offset: 0,
            status: PlaybackStatus::Stopped,
            decoder_eof: false,
            running: true,
        }
    }

    fn run(&mut self) {
        while self.running {
            // Processa todos os comandos enfileirados sem bloquear quando estiver tocando.
            if self.status == PlaybackStatus::Playing && self.decoder.is_some() {
                while let Ok(cmd) = self.cmd_rx.try_recv() {
                    self.handle_command(cmd);
                    if !self.running {
                        return;
                    }
                }
                self.pump_audio();
            } else {
                match self
                    .cmd_rx
                    .recv_timeout(Duration::from_millis(IDLE_POLL_MS))
                {
                    Ok(cmd) => self.handle_command(cmd),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        self.running = false;
                    }
                }
            }
        }
    }

    fn handle_command(&mut self, cmd: PlayerCommand) {
        match cmd {
            PlayerCommand::LoadQueue {
                tracks,
                start_index,
                initial_seek_ms,
            } => {
                self.queue.load(tracks, start_index);
                self.open_current_track(initial_seek_ms);
            }
            PlayerCommand::Pause => {
                if self.status == PlaybackStatus::Playing {
                    self.atomics.set_paused(true);
                    self.set_status(PlaybackStatus::Paused);
                }
            }
            PlayerCommand::Resume => {
                if self.status == PlaybackStatus::Paused && self.decoder.is_some() {
                    self.atomics.set_paused(false);
                    self.set_status(PlaybackStatus::Playing);
                }
            }
            PlayerCommand::TogglePause => match self.status {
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
                self.stop_playback(false);
            }
            PlayerCommand::SeekMs(target_ms) => {
                self.perform_seek(target_ms);
            }
            PlayerCommand::SeekRelativeMs(delta_ms) => {
                let current_ms = self.current_position_ms();
                let target = if delta_ms >= 0 {
                    current_ms.saturating_add(delta_ms as u64)
                } else {
                    current_ms.saturating_sub(delta_ms.unsigned_abs())
                };
                self.perform_seek(target);
            }
            PlayerCommand::SetVolume(vol) => {
                self.atomics.set_volume(vol);
            }
            PlayerCommand::Next => {
                if self.queue.advance_next(true).is_some() {
                    self.open_current_track(0);
                } else {
                    self.stop_playback(true);
                }
            }
            PlayerCommand::Previous => {
                if self.current_position_ms() > 3_000 {
                    self.perform_seek(0);
                } else if self.queue.advance_previous().is_some() {
                    self.open_current_track(0);
                }
            }
            PlayerCommand::SetRepeatMode(mode) => {
                self.queue.set_repeat_mode(mode);
                self.sync_ui_state();
            }
            PlayerCommand::Shutdown => {
                self.stop_playback(false);
                self.output = None;
                self.running = false;
            }
        }
    }

    fn open_current_track(&mut self, initial_seek_ms: u64) {
        let Some(track) = self.queue.current().cloned() else {
            self.stop_playback(true);
            return;
        };

        let mut decoder = match AudioDecoder::open(&track.path, track.duration_ms) {
            Ok(d) => d,
            Err(err) => {
                warn!(path = %track.path.display(), error = %err, "falha ao abrir faixa");
                let _ = self.event_tx.send(PlayerEvent::Error(err.to_string()));
                self.stop_playback(false);
                return;
            }
        };

        let spec = decoder.spec();

        // Garante dispositivo de saída aberto (reaproveita stream já ativo quando possível).
        if self.output.is_none() {
            match AudioOutput::open(spec.sample_rate, Arc::clone(&self.atomics)) {
                Ok(out) => self.output = Some(out),
                Err(err) => {
                    warn!(error = %err, "falha ao inicializar saída cpal");
                    let _ = self.event_tx.send(PlayerEvent::Error(err.to_string()));
                    self.stop_playback(false);
                    return;
                }
            }
        }

        let (out_rate, out_channels) = match self.output.as_ref() {
            Some(o) => (o.sample_rate, o.channels),
            None => return,
        };

        let mut converter =
            PcmConverter::new(spec.sample_rate, out_rate, spec.channels, out_channels);
        converter.reset();

        self.flush_ring_buffer();
        self.raw_buf.clear();
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.decoder_eof = false;

        let actual_ms = if initial_seek_ms > 0 {
            decoder.seek_ms(initial_seek_ms).unwrap_or(0)
        } else {
            0
        };
        let initial_frames = actual_ms
            .saturating_mul(u64::from(out_rate))
            .checked_div(1_000)
            .unwrap_or(0);
        self.atomics.set_played_frames(initial_frames);
        self.atomics.set_paused(false);

        self.decoder = Some(decoder);
        self.converter = Some(converter);
        self.status = PlaybackStatus::Playing;
        self.sync_ui_state();

        let queue_index = self.queue.current_index().unwrap_or(0);
        let queue_len = self.queue.len();
        info!(
            track_id = track.id,
            title = %track.title,
            src_rate = spec.sample_rate,
            out_rate,
            "iniciando reprodução"
        );
        let _ = self.event_tx.send(PlayerEvent::TrackChanged {
            track,
            queue_index,
            queue_len,
        });
        let _ = self
            .event_tx
            .send(PlayerEvent::StateChanged(PlaybackStatus::Playing));
    }

    fn perform_seek(&mut self, target_ms: u64) {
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
                self.flush_ring_buffer();
                if let Some(conv) = self.converter.as_mut() {
                    conv.reset();
                }
                self.raw_buf.clear();
                self.pcm_buf.clear();
                self.pcm_offset = 0;
                self.decoder_eof = false;

                let frames = actual_ms
                    .saturating_mul(u64::from(out_rate))
                    .checked_div(1_000)
                    .unwrap_or(0);
                self.atomics.set_played_frames(frames);
                debug!(target_ms, actual_ms, "seek aplicado");
            }
            Err(err) => {
                warn!(target_ms, error = %err, "seek falhou");
                let _ = self.event_tx.send(PlayerEvent::Error(err.to_string()));
            }
        }
    }

    fn pump_audio(&mut self) {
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

        // 2. Se o decoder chegou ao fim, aguarda o ring buffer esvaziar e avança a fila.
        if self.decoder_eof {
            let ring_empty = self
                .output
                .as_ref()
                .map(|o| o.producer.slots() >= o.capacity.saturating_sub(64))
                .unwrap_or(true);

            if ring_empty {
                if self.queue.advance_next(false).is_some() {
                    self.open_current_track(0);
                } else {
                    self.stop_playback(true);
                }
            } else {
                thread::sleep(Duration::from_millis(RING_WAIT_MS));
            }
            return;
        }

        // 3. Decodifica o próximo pacote e converte canais/sample_rate se necessário.
        let Some(decoder) = self.decoder.as_mut() else {
            return;
        };
        self.raw_buf.clear();
        match decoder.decode_next(&mut self.raw_buf) {
            Ok(DecodeOutcome::Samples) => {
                let spec = decoder.spec();
                if let (Some(output), Some(converter)) =
                    (self.output.as_ref(), self.converter.as_mut())
                {
                    converter.reconfigure(
                        spec.sample_rate,
                        output.sample_rate,
                        spec.channels,
                        output.channels,
                    );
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
                self.decoder_eof = true;
            }
            Err(err) => {
                warn!(error = %err, "erro durante decodificação contínua");
                let _ = self.event_tx.send(PlayerEvent::Error(err.to_string()));
                self.decoder_eof = true;
            }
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
        let to_write = remaining.min(free);
        if to_write == 0 {
            return 0;
        }

        if let Ok(mut chunk) = output.producer.write_chunk(to_write) {
            let src = &self.pcm_buf[self.pcm_offset..self.pcm_offset + to_write];
            let (first, second) = chunk.as_mut_slices();
            let first_len = first.len();
            first.copy_from_slice(&src[..first_len]);
            if !second.is_empty() {
                second.copy_from_slice(&src[first_len..]);
            }
            chunk.commit_all();
            self.pcm_offset += to_write;
            return to_write;
        }

        0
    }

    fn flush_ring_buffer(&self) {
        if self.output.is_none() {
            return;
        }
        self.atomics.request_flush();
        // Aguarda brevemente o callback real-time drenar o buffer (evita sobras de áudio antigo).
        for _ in 0..20 {
            if !self.atomics.is_flushing() {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        self.atomics.clear_flush();
    }

    fn stop_playback(&mut self, notify_ended: bool) {
        self.flush_ring_buffer();
        self.atomics.set_paused(true);
        self.atomics.set_played_frames(0);
        self.decoder = None;
        self.converter = None;
        self.raw_buf.clear();
        self.pcm_buf.clear();
        self.pcm_offset = 0;
        self.decoder_eof = false;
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
        let mut guard = match self.ui_state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.status = self.status;
        guard.current_track = self.queue.current().cloned();
        guard.queue_index = self.queue.current_index();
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
        guard.repeat_mode = self.queue.repeat_mode();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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
}
