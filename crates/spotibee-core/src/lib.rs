//! Spotibee Core — núcleo multiplataforma de biblioteca e áudio, 100% agnóstico de UI.

pub mod audio;
pub mod config;
pub mod db;
pub mod error;
pub mod metadata;
pub mod model;
pub mod queue;
pub mod scanner;
pub mod service;

pub use audio::PlayerController;
pub use audio::devices::{OutputDevice, OutputFormat, OutputStatus};
pub use audio::eq::{EQ_HZ, EqCurve, EqMargin, EqSettings, EqState, Equalizer};
pub use audio::gain::{GainChoice, GainLevel, GainMode, GainReport, GainSource};
pub use audio::output::OutputMetrics;
pub use config::AppConfig;
pub use error::{Result, SpotibeeError};
pub use model::playback::{
    FailureKind, NextOccurrence, PlaybackFailure, PlaybackStart, StartCursor,
};
pub use model::smart::SmartRule;
pub use model::{
    ArtistRole, Artwork, AudioProperties, Collection, CoverEdit, Directory, Entry, ExtraTag,
    Facets, HomeShortcut, LibraryRoot, LibraryTrack, ListTracksFilter, Occurrence,
    PendingOccurrence, PlaybackSnapshot, PlaybackState, PlaybackStatus, PlayerEvent,
    PlaylistOccurrence, PlaylistSummary, QueueItem, RatingFilter, RepeatMode, ReplayGain,
    ScanProgress, ScanReport, SortKey, TrackArtist, TrackDetail, TrackOrder, TrackSummary,
};
pub use scanner::ScanOptions;
pub use service::LibraryService;
pub use service::batch::{Batch, BatchAction, Destination, Duplicates, Selection, ViewRevision};
pub use service::covers::{CoverMaintenance, CoverReport};
pub use service::preferences::AudioClient;
pub use service::presets::{EqAction, EqPreference, EqPreset, PresetKey, PresetPage};
pub use service::session::{QueueSource, SessionQueue};
pub use service::smart::{SmartEvaluation, SmartKey, SmartPlaylist};
pub use service::verification::{Reconciliation, VerificationProgress};
pub use service::watch::{RootActivity, RootObserver, RootStatus};
