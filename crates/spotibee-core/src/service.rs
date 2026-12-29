use std::path::{Path, PathBuf};

use crate::config::AppConfig;
use crate::db::Database;
use crate::db::{library_repo, queue_repo};
use crate::error::{Result, SpotibeeError};
use crate::model::{
    ListTracksFilter, PlaybackState, PlaylistSummary, QueueItem, ScanProgress, ScanReport,
    TrackDetail, TrackSummary,
};
use crate::scanner::{LibraryScanner, ScanOptions};

/// Fachada pública de biblioteca do `spotibee-core`.
/// Todas as UIs (CLI, Desktop, Android) devem consultar e mutar a biblioteca exclusivamente por aqui.
pub struct LibraryService {
    db: Database,
    artwork_cache_dir: PathBuf,
}

impl LibraryService {
    /// Abre a biblioteca com base na configuração fornecida, criando diretórios e aplicando migrações.
    pub fn open(config: &AppConfig) -> Result<Self> {
        config.ensure_dirs()?;
        let db = Database::open(config.db_path())?;
        Ok(Self {
            db,
            artwork_cache_dir: config.artwork_cache_dir().to_path_buf(),
        })
    }

    /// Abre uma instância em memória (`:memory:`) para testes isolados.
    pub fn open_in_memory(artwork_cache_dir: PathBuf) -> Result<Self> {
        let db = Database::open_in_memory()?;
        Ok(Self {
            db,
            artwork_cache_dir,
        })
    }

    /// Executa a varredura incremental de uma pasta local.
    pub fn scan_directory<F>(
        &mut self,
        path: &Path,
        options: ScanOptions,
        on_progress: F,
    ) -> Result<ScanReport>
    where
        F: FnMut(ScanProgress),
    {
        LibraryScanner::new(&mut self.db, &self.artwork_cache_dir).scan(path, options, on_progress)
    }

    /// Lista faixas da biblioteca com filtros opcionais e paginação.
    pub fn list_tracks(&self, filter: &ListTracksFilter) -> Result<Vec<TrackSummary>> {
        library_repo::list_tracks(self.db.conn(), filter)
    }

    /// Busca instantânea via índice `FTS5`.
    pub fn search_tracks(&self, query: &str, limit: u32) -> Result<Vec<TrackSummary>> {
        library_repo::search_tracks(self.db.conn(), query, limit)
    }

    /// Obtém resumo de uma faixa pelo ID.
    pub fn get_track_summary(&self, track_id: i64) -> Result<Option<TrackSummary>> {
        library_repo::get_track_summary(self.db.conn(), track_id)
    }

    /// Obtém todos os metadados, artistas, gêneros, capa e propriedades técnicas de uma faixa.
    pub fn get_track_detail(&self, track_id: i64) -> Result<Option<TrackDetail>> {
        library_repo::get_track_detail(self.db.conn(), track_id)
    }

    /// Incrementa `play_count` e atualiza `last_played_at` da faixa reproduzida.
    pub fn record_track_played(&self, track_id: i64) -> Result<()> {
        library_repo::increment_play_count(self.db.conn(), track_id)
    }

    /// Cria uma nova playlist manual.
    pub fn create_playlist(&self, name: &str, description: Option<&str>) -> Result<i64> {
        library_repo::create_playlist(self.db.conn(), name, description)
    }

    /// Lista todas as playlists e a quantidade de faixas em cada uma.
    pub fn list_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        library_repo::list_playlists(self.db.conn())
    }

    /// Adiciona uma referência a `track_id` em uma playlist (sem duplicar o arquivo no disco).
    pub fn add_track_to_playlist(&self, playlist_name: &str, track_id: i64) -> Result<usize> {
        let playlist_id = library_repo::find_playlist_id_by_name(self.db.conn(), playlist_name)?
            .ok_or_else(|| {
                SpotibeeError::NotFound(format!("playlist '{playlist_name}' não encontrada"))
            })?;
        library_repo::add_track_to_playlist(self.db.conn(), playlist_id, track_id)
    }

    /// Retorna as faixas de uma playlist na ordem cadastrada.
    pub fn get_playlist_tracks(&self, playlist_name: &str) -> Result<Vec<TrackSummary>> {
        self.get_playlist_page(playlist_name, u32::MAX, 0)
    }

    /// Consulta uma página sem materializar os demais itens da playlist.
    pub fn get_playlist_page(
        &self,
        name: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<TrackSummary>> {
        let id = library_repo::find_playlist_id_by_name(self.db.conn(), name)?
            .ok_or_else(|| SpotibeeError::NotFound(format!("playlist '{name}' não encontrada")))?;
        library_repo::get_playlist_page(self.db.conn(), id, limit, offset)
    }

    /// Substitui a fila persistida no SQLite.
    pub fn replace_queue(&mut self, track_ids: &[i64]) -> Result<()> {
        queue_repo::replace_queue(self.db.conn_mut(), track_ids)
    }

    /// Salva atomicamente a fila e o estado de uma reprodução iniciada.
    pub fn save_playback_session(
        &mut self,
        track_ids: &[i64],
        state: &PlaybackState,
    ) -> Result<()> {
        queue_repo::save_session(self.db.conn_mut(), track_ids, state)
    }

    /// Carrega a fila persistida no SQLite.
    pub fn load_queue(&self) -> Result<Vec<QueueItem>> {
        queue_repo::load_queue(self.db.conn())
    }

    /// Retorna as posições originais, inclusive quando existem lacunas após um prune.
    pub fn load_queue_page(&self, limit: u32, offset: u32) -> Result<Vec<QueueItem>> {
        queue_repo::load_queue_page(self.db.conn(), limit, offset)
    }

    /// Persiste o estado atual do player (`playback_state`).
    pub fn save_playback_state(&self, state: &PlaybackState) -> Result<()> {
        queue_repo::save_playback_state(self.db.conn(), state)
    }

    /// Carrega o último estado salvo do player.
    pub fn load_playback_state(&self) -> Result<PlaybackState> {
        queue_repo::load_playback_state(self.db.conn())
    }
}
