use std::fmt;
use std::path::PathBuf;

/// Papel de um artista em uma faixa (suporte multi-artista estilo MusicBee).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArtistRole {
    Artist,
    AlbumArtist,
    Composer,
    Featuring,
}

impl ArtistRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::AlbumArtist => "album_artist",
            Self::Composer => "composer",
            Self::Featuring => "featuring",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "album_artist" => Self::AlbumArtist,
            "composer" => Self::Composer,
            "featuring" => Self::Featuring,
            _ => Self::Artist,
        }
    }
}

impl fmt::Display for ArtistRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Vínculo de artista em uma faixa com papel e posição.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackArtist {
    pub artist_id: i64,
    pub name: String,
    pub role: ArtistRole,
    pub position: i32,
}

/// Propriedades técnicas extraídas do fluxo de áudio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioProperties {
    pub duration_ms: u64,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub bit_depth: Option<u16>,
    pub bitrate_kbps: Option<u32>,
    pub codec: String,
}

/// Metadados de ganho ReplayGain (reservados para aplicação DSP na Fase 3).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReplayGain {
    pub track_gain_db: Option<f64>,
    pub album_gain_db: Option<f64>,
    pub track_peak: Option<f64>,
    pub album_peak: Option<f64>,
}

/// Tag livre/customizada associada a uma faixa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraTag {
    pub key: String,
    pub value: String,
}

/// Visão compacta de uma faixa para listagens, buscas e fila.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSummary {
    pub id: i64,
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: u32,
    pub year: Option<i32>,
    pub duration_ms: u64,
    pub codec: String,
    pub is_missing: bool,
}

/// Linha do catálogo. Só a referência à capa é carregada durante a paginação.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryTrack {
    pub genre: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub sample_rate: Option<u32>,
    pub play_count: u64,
    pub last_played_local: Option<String>,
    pub rating: Option<u8>,
    pub occurrence_id: Option<i64>,
    pub added_local: Option<String>,
    pub artist_id: Option<i64>,
    pub album_id: Option<i64>,
    pub track: TrackSummary,
    pub artwork_cache_path: Option<PathBuf>,
}

/// Visão completa de uma faixa, incluindo relações N:N, capa e estatísticas.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackDetail {
    pub id: i64,
    pub root_id: i64,
    pub path: PathBuf,
    pub file_size: u64,
    pub title: String,
    pub sort_title: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_number: u32,
    pub disc_total: Option<u32>,
    pub year: Option<i32>,
    pub artists: Vec<TrackArtist>,
    pub genres: Vec<String>,
    pub extra_tags: Vec<ExtraTag>,
    pub artwork_cache_path: Option<PathBuf>,
    pub audio: AudioProperties,
    pub replay_gain: ReplayGain,
    pub play_count: u64,
    pub rating: Option<u8>,
    pub last_played_at: Option<i64>,
    pub is_missing: bool,
}
