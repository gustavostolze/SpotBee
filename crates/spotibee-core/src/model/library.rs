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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Collection {
    #[default]
    Tracks,
    Artist(i64),
    Album(i64),
    Playlist(i64),
    Favorites,
    Folder(i64, String, bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Directory {
    Artists,
    Albums,
    Playlists,
    Roots,
    Folders(i64, String),
    Discography(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub cover: Option<PathBuf>,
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
