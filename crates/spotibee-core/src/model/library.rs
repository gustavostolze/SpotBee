use std::path::PathBuf;
use std::time::Duration;

/// Pasta raiz registrada para indexação na biblioteca.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryRoot {
    pub id: i64,
    pub path: PathBuf,
    pub added_at: i64,
    pub last_scan_at: Option<i64>,
}

/// Registro de capa deduplicada em disco por hash BLAKE3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artwork {
    pub id: i64,
    pub hash: String,
    pub mime_type: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub byte_size: u64,
    pub cache_path: PathBuf,
}

/// Resumo de playlist cadastrada na biblioteca.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistSummary {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub is_smart: bool,
    pub track_count: u64,
}

/// Filtros e paginação para listagem de faixas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListTracksFilter {
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub include_missing: bool,
    pub limit: u32,
    pub offset: u32,
}

impl ListTracksFilter {
    pub fn with_limit(limit: u32, offset: u32) -> Self {
        Self {
            limit,
            offset,
            ..Self::default()
        }
    }
}

/// Progresso incremental emitido durante a varredura de uma pasta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanProgress {
    pub scanned_files: u64,
    pub current_path: PathBuf,
}

/// Relatório final consolidado de uma execução do scanner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub root_id: i64,
    pub scanned_files: u64,
    pub added: u64,
    pub updated: u64,
    pub moved: u64,
    pub unchanged: u64,
    pub missing: u64,
    pub pruned: u64,
    pub failed: u64,
    /// Uma amostra para diagnóstico, mesmo que haja milhares de falhas.
    pub first_error: Option<String>,
    pub elapsed: Duration,
}

/// Dimensões combinadas antes da paginação. A nota usa a escala 0–100 do catálogo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facets {
    pub genres: Vec<String>,
    pub formats: Vec<String>,
    pub from_year: Option<i32>,
    pub to_year: Option<i32>,
    pub rating: RatingFilter,
    pub favorites: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RatingFilter {
    #[default]
    Any,
    Unrated,
    Exact(u8),
    AtLeast(u8),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Collection {
    #[default]
    Tracks,
    LocalTracks,
    Artist(i64),
    Album(i64),
    Playlist(i64),
    Favorites,
    Folder(i64, String, bool),
    RecentlyPlayed,
    TopTracks,
    Rated,
    Ordered(Box<Collection>, TrackOrder),
    Filtered(Box<Collection>, Box<Facets>),
}

impl Collection {
    pub fn base(&self) -> &Self {
        match self {
            Self::Ordered(source, _) | Self::Filtered(source, _) => source.base(),
            source => source,
        }
    }

    pub fn facets(&self) -> Option<&Facets> {
        match self {
            Self::Filtered(_, facets) => Some(facets),
            Self::Ordered(source, _) => source.facets(),
            _ => None,
        }
    }

    pub fn filtered(self, facets: Facets) -> Self {
        let source = match self {
            Self::Filtered(source, _) => *source,
            other => other,
        };
        if facets == Facets::default() {
            source
        } else {
            Self::Filtered(Box::new(source), Box::new(facets))
        }
    }

    pub fn ordered(&self, order: Option<TrackOrder>) -> Self {
        if let Self::Filtered(source, facets) = self {
            return Self::Filtered(Box::new(source.ordered(order)), facets.clone());
        }
        match order {
            Some(order) => Self::Ordered(Box::new(self.base().clone()), order),
            None => self.base().clone(),
        }
    }

    pub fn order(&self) -> Option<TrackOrder> {
        match self {
            Self::Ordered(_, order) => Some(*order),
            Self::Filtered(source, _) => source.order(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackOrder {
    pub key: SortKey,
    pub descending: bool,
}

/// Identificadores persistidos pela migração 0007. A relevância só existe na busca.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SortKey {
    Title = 1,
    Artist = 2,
    Album = 3,
    Duration = 4,
    Rating = 5,
    Year = 6,
    Plays = 7,
    LastPlayed = 8,
    Disc = 9,
    Added = 10,
    Relevance = 11,
}

impl SortKey {
    pub const PLAYLIST: [Self; 10] = [
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Duration,
        Self::Rating,
        Self::Year,
        Self::Plays,
        Self::LastPlayed,
        Self::Disc,
        Self::Added,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Directory {
    Artists,
    Albums,
    Playlists,
    Roots,
    Folders(i64, String),
    RecentAlbums,
    RecentPlaylists,
    TopArtists,
    Discography(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub cover: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct HomeShortcut {
    pub id: i64,
    pub name: String,
    pub source: Collection,
    pub pinned: bool,
}

/// A data pertence à inclusão e não à faixa do catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistOccurrence {
    pub id: i64,
    pub position: usize,
    pub added_at: i64,
    pub item: super::LibraryTrack,
}

#[derive(Default, Debug)]
pub enum CoverEdit {
    #[default]
    Keep,
    Automatic,
    /// Imagem já validada pelo cliente antes de solicitar a edição.
    Replace(Vec<u8>),
}
