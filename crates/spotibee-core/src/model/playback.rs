use std::fmt;

use crate::model::TrackSummary;

/// Modo de repetição da fila de reprodução.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "all" => Self::All,
            "one" => Self::One,
            _ => Self::Off,
        }
    }
}

impl fmt::Display for RepeatMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Item da fila persistida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueItem {
    pub position: usize,
    pub track: TrackSummary,
}

/// Ocorrência da sessão ativa. O ID independe da posição e do ID da música.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub manual: bool,
    pub id: i64,
    pub position: usize,
    pub track: TrackSummary,
}

/// Uma previsão é válida somente para sua origem e revisão de fila.
#[derive(Debug, Clone, PartialEq)]
pub struct NextOccurrence {
    pub gain: crate::GainChoice,
    pub session: u64,
    pub revision: u64,
    pub origin: Option<i64>,
    pub from_index: usize,
    pub repeat_mode: RepeatMode,
    pub cycle_seed: Option<i64>,
    pub active_id: Option<i64>,
    pub occurrence_id: Option<i64>,
    pub index: usize,
    pub total: usize,
    pub track: TrackSummary,
}

/// Estado persistente do player no SQLite.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackState {
    pub current_position: Option<usize>,
    pub seek_ms: u64,
    pub volume: f32,
    pub repeat_mode: RepeatMode,
    pub shuffle: bool,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            current_position: None,
            seek_ms: 0,
            volume: 1.0,
            repeat_mode: RepeatMode::Off,
            shuffle: false,
        }
    }
}

pub(crate) fn checked_volume(volume: f32) -> crate::Result<f32> {
    if !volume.is_finite() {
        return Err(crate::SpotibeeError::InvalidInput(
            "volume precisa ser finito".into(),
        ));
    }
    Ok(volume.clamp(0., 2.))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Missing,
    Permission,
    Offline,
    Decode,
    Seek,
    Output,
    OutputLost,
    OutputRestored,
    OutputUnavailable,
    Session,
    Queue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackFailure {
    pub kind: FailureKind,
    pub session: u64,
    pub occurrence_id: Option<i64>,
    pub queue_index: Option<usize>,
    pub recoverable: bool,
    pub message: String,
}

/// Estado instantâneo de reprodução da engine de áudio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackStatus {
    Stopped,
    Playing,
    Paused,
}

/// Snapshot leve lido pela CLI ou UI para renderização de status.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackSnapshot {
    pub shuffle: bool,
    pub occurrence_id: Option<i64>,
    pub status: PlaybackStatus,
    pub current_track: Option<TrackSummary>,
    pub queue_index: Option<usize>,
    pub queue_len: usize,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    pub repeat_mode: RepeatMode,
}

/// Identidade de uma execução no controlador. Uma repetição recebe novo número.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackStart {
    pub session: u64,
    pub execution: u64,
    pub occurrence: Option<i64>,
    pub index: usize,
}

/// Consumo ordenado de inícios de um único controlador, com memória constante.
#[derive(Default)]
pub struct StartCursor(u64);

impl StartCursor {
    pub fn accept(&mut self, start: PlaybackStart) -> bool {
        if start.execution <= self.0 {
            return false;
        }
        self.0 = start.execution;
        true
    }
}

/// Eventos assíncronos publicados pelo `PlayerController` para qualquer consumidor de UI.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    StateChanged(PlaybackStatus),
    TrackChanged {
        start: PlaybackStart,
        track: TrackSummary,
        queue_index: usize,
        queue_len: usize,
    },
    QueueChanged,
    QueuePage {
        offset: usize,
        items: Vec<Occurrence>,
    },
    PlaybackEnded,
    Error(PlaybackFailure),
}

/// Referência da sessão anterior à v11, sem prova de identidade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOccurrence {
    pub id: i64,
    pub position: usize,
    pub old_track_id: i64,
    pub was_current: bool,
}
