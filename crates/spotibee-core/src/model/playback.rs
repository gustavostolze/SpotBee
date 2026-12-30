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

/// Eventos assíncronos publicados pelo `PlayerController` para qualquer consumidor de UI.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    StateChanged(PlaybackStatus),
    TrackChanged {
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
    Error(String),
}

/// Referência da sessão anterior à v11, sem prova de identidade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOccurrence {
    pub id: i64,
    pub position: usize,
    pub old_track_id: i64,
    pub was_current: bool,
}
