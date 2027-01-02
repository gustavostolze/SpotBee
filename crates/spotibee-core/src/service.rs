pub(crate) mod batch;
pub mod covers;
pub(crate) mod gain;
mod home;
pub mod preferences;
pub(crate) mod presets;
pub mod session;
pub(crate) mod smart;
pub mod verification;
pub(crate) mod watch;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::config::AppConfig;
use crate::db::Database;
use crate::db::{library_repo, queue_repo};
use crate::error::{Result, SpotibeeError};
use crate::model::{
    LibraryTrack, ListTracksFilter, PlaybackState, PlaylistSummary, QueueItem, ScanProgress,
    ScanReport, TrackDetail, TrackSummary,
};
use crate::scanner::{LibraryScanner, ScanOptions};
use crate::{Collection, Directory, Entry, SortKey, TrackOrder, db::browse};

/// Fachada pública de biblioteca do `spotibee-core`.
/// Todas as UIs (CLI, Desktop, Android) devem consultar e mutar a biblioteca exclusivamente por aqui.
pub struct LibraryService {
    db: Database,
    ranking: RefCell<Option<(String, i64)>>,
    smart: RefCell<Option<(i64, crate::SmartEvaluation)>>,
    artwork_cache_dir: PathBuf,
    originals: PathBuf,
}

pub(crate) fn validate_rating(rating: Option<u8>) -> Result<()> {
    if rating.is_some_and(|value| value > 100 || value % 10 != 0) {
        return Err(SpotibeeError::InvalidInput(
            "Use uma nota de 0 a 5 em passos de meia estrela".into(),
        ));
    }
    Ok(())
}

impl LibraryService {
    /// Permite recusar um catálogo incompatível antes de criar travas ou cache.
    pub fn check_compatibility(config: &AppConfig) -> Result<()> {
        Database::check_path(config.db_path())
    }

    /// Abre a biblioteca com base na configuração fornecida, criando diretórios e aplicando migrações.
    pub fn open(config: &AppConfig) -> Result<Self> {
        if let Some(dir) = config.db_path().parent()
            && !dir.try_exists()?
        {
            std::fs::create_dir_all(dir)?;
        }
        let db = Database::open(config.db_path())?;
        config.ensure_dirs()?;
        db.conn().execute_batch("PRAGMA temp_store=FILE;")?;
        Ok(Self {
            db,
            ranking: RefCell::default(),
            smart: RefCell::default(),
            artwork_cache_dir: config.artwork_cache_dir().to_path_buf(),
            originals: config.db_path().with_file_name("playlist-originals"),
        })
    }

    /// Abre uma instância em memória (`:memory:`) para testes isolados.
    pub fn open_in_memory(artwork_cache_dir: PathBuf) -> Result<Self> {
        let db = Database::open_in_memory()?;
        Ok(Self {
            db,
            ranking: RefCell::default(),
            smart: RefCell::default(),
            originals: artwork_cache_dir.join("playlist-originals"),
            artwork_cache_dir,
        })
    }

    /// O ID antigo é apenas informativo. Para recuperar, o cliente seleciona
    /// explicitamente a faixa correta e a enfileira como uma nova ocorrência.
    pub fn pending_desktop(&self, offset: usize) -> Result<Vec<crate::PendingOccurrence>> {
        let mut stmt = self.db.conn().prepare(
            "SELECT id,position,track_id,old_seek_ms IS NOT NULL FROM pending_desktop
             ORDER BY position LIMIT 128 OFFSET ?1",
        )?;
        Ok(stmt
            .query_map([offset], |r| {
                Ok(crate::PendingOccurrence {
                    id: r.get(0)?,
                    position: r.get(1)?,
                    old_track_id: r.get(2)?,
                    was_current: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn confirm_root(&self, path: &Path) -> Result<()> {
        crate::scanner::origin::confirm_root(&self.db, path)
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
        self.ranking.get_mut().take();
        LibraryScanner::new(&mut self.db, &self.artwork_cache_dir).scan(path, options, on_progress)
    }

    /// Atualiza uma raiz por vez. Uma raiz desconectada não interrompe as demais.
    /// O relatório agregado usa root_id zero e nunca solicita exclusões.
    pub fn refresh_roots(&mut self, progress: impl FnMut(ScanProgress)) -> Result<ScanReport> {
        self.refresh_observed(None, None, || false, progress)
    }

    pub fn refresh_observed(
        &mut self,
        observer: Option<&crate::RootObserver>,
        only: Option<i64>,
        cancel: impl Fn() -> bool,
        mut progress: impl FnMut(ScanProgress),
    ) -> Result<ScanReport> {
        use rusqlite::OptionalExtension;
        let started = std::time::Instant::now();
        let mut total = ScanReport::default();
        let last: i64 =
            self.db
                .conn()
                .query_row("SELECT coalesce(max(id),0) FROM library_roots", [], |r| {
                    r.get(0)
                })?;
        let mut cursor = 0i64;
        while let Some((id, path)) = self
            .db
            .conn()
            .query_row(
                "SELECT id,path FROM library_roots WHERE id>?1 AND id<=?2 ORDER BY id LIMIT 1",
                [cursor, last],
                |r| Ok((r.get::<_, i64>(0)?, PathBuf::from(r.get::<_, String>(1)?))),
            )
            .optional()?
        {
            cursor = id;
            if cancel() {
                return Err(SpotibeeError::Offline("atualização cancelada".into()));
            }
            if only.is_some_and(|key| key != id) {
                continue;
            }
            let signal = observer.and_then(|o| o.signal(id));
            let epoch = signal.map(|s| s.version());
            let proceed = || !cancel() && signal.map(|s| s.version()) == epoch;
            self.ranking.get_mut().take();
            if let Some(s) = signal {
                s.begin();
            }
            let mut scanner =
                LibraryScanner::new(&mut self.db, &self.artwork_cache_dir).automatic(&proceed);
            let result = scanner.scan(&path, ScanOptions::default(), |mut p| {
                p.scanned_files += total.scanned_files;
                progress(p);
            });
            let busy = matches!(result, Err(SpotibeeError::ScanInProgress(_)));
            let offline = result.is_err()
                && !busy
                && (!path.is_dir()
                    || (proceed() && matches!(result, Err(SpotibeeError::Offline(_)))));
            let report = result.unwrap_or_else(|err| {
                tracing::warn!(root_id=id,error=%err,"Raiz não atualizada");
                let mut partial = scanner.committed;
                partial.root_id = id;
                partial.failed += 1;
                partial.first_error = Some(format!("{} · {err}", path.display()));
                partial
            });
            if let Some(s) = signal {
                if busy {
                    s.busy()
                } else {
                    s.finish(std::time::Instant::now(), report.failed == 0);
                }
                s.publish(&report, self.view_revision().ok(), offline);
            }
            total.scanned_files += report.scanned_files;
            total.added += report.added;
            total.moved += report.moved;
            total.updated += report.updated;
            total.unchanged += report.unchanged;
            total.failed += report.failed;
            total.missing += report.missing;
            if total.first_error.is_none() {
                total.first_error = report.first_error;
            }
        }
        total.elapsed = started.elapsed();
        Ok(total)
    }

    /// Lista faixas da biblioteca com filtros opcionais e paginação.
    pub fn list_tracks(&self, filter: &ListTracksFilter) -> Result<Vec<TrackSummary>> {
        library_repo::list_tracks(self.db.conn(), filter)
    }

    /// Busca instantânea via índice `FTS5`.
    pub fn search_tracks(&self, query: &str, limit: u32) -> Result<Vec<TrackSummary>> {
        library_repo::search_tracks(self.db.conn(), query, limit)
    }

    /// Conta as faixas disponíveis na mesma visão de `track_page`.
    pub fn count_tracks(&self, query: &str) -> Result<usize> {
        library_repo::count_tracks(self.db.conn(), query)
    }

    /// Catálogo por título quando a busca está vazia, ou resultados FTS5 por relevância.
    pub fn track_page(
        &self,
        query: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<LibraryTrack>> {
        let conn = self.db.conn();
        if offset > 0 && self.prepare_search(query)? {
            return library_repo::ranked_page(conn, limit, offset);
        }
        library_repo::track_page(conn, query, limit, offset)
    }

    /// Permite preparar as páginas seguintes após entregar a primeira ao consumidor.
    pub fn prepare_search(&self, query: &str) -> Result<bool> {
        let fts = library_repo::build_fts_query(query);
        if fts.is_empty() {
            return Ok(false);
        }
        let conn = self.db.conn();
        let version = conn.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))?;
        let mut ranking = self.ranking.borrow_mut();
        if !ranking
            .as_ref()
            .is_some_and(|(key, v)| key == &fts && *v == version)
        {
            ranking.take();
            library_repo::rank_tracks(conn, &fts)?;
            *ranking = Some((fts, version));
        }
        Ok(true)
    }

    pub fn directory_page(
        &self,
        kind: &Directory,
        filter: &str,
        limit: usize,
        offset: usize,
    ) -> Result<(usize, Vec<Entry>)> {
        browse::directory(self.db.conn(), kind, filter, limit, offset)
    }

    pub fn filter_options(&self, formats: bool, offset: usize) -> Result<Vec<String>> {
        let sql = if formats {
            "SELECT DISTINCT upper(codec) FROM tracks WHERE is_missing=0 ORDER BY 1 LIMIT 64 OFFSET ?1"
        } else {
            "SELECT name FROM genres WHERE EXISTS (SELECT 1 FROM track_genres tg JOIN tracks t
             ON tg.track_id=t.id WHERE tg.genre_id=genres.id AND t.is_missing=0)
             ORDER BY name COLLATE NOCASE,id LIMIT 64 OFFSET ?1"
        };
        let mut stmt = self.db.conn().prepare_cached(sql)?;
        Ok(stmt
            .query_map([offset], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn collection_page(
        &self,
        source: &Collection,
        filter: &str,
        limit: usize,
        offset: usize,
    ) -> Result<(usize, Vec<LibraryTrack>)> {
        if let Collection::Playlist(id) = source.base()
            && smart::dynamic(self.db.conn(), *id)?
        {
            return self.with_smart(*id, |conn, view| {
                browse::smart_page(
                    conn,
                    view.total,
                    source.facets(),
                    filter,
                    source.order(),
                    limit.min(512),
                    offset,
                )
            });
        }
        browse::page(self.db.conn(), source, filter, limit, offset)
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

    pub fn playlist_covers(&self, id: i64) -> Result<Vec<PathBuf>> {
        self.cover_paths(id, false)
    }

    /// Prévia da capa automática sem alterar a capa escolhida ou a playlist.
    pub fn automatic_playlist_covers(&self, id: i64) -> Result<Vec<PathBuf>> {
        self.cover_paths(id, true)
    }

    fn cover_paths(&self, id: i64, automatic: bool) -> Result<Vec<PathBuf>> {
        if smart::dynamic(self.db.conn(), id)? {
            return self.smart_covers(id);
        }
        let mut stmt = self.db.conn().prepare_cached(
            "SELECT aw.cache_path FROM playlists p JOIN artwork aw ON aw.id=p.artwork_id WHERE p.id=?1 AND NOT ?2
            UNION ALL SELECT cache_path FROM (
                SELECT aw.cache_path FROM playlists p JOIN playlist_tracks pt ON pt.playlist_id=p.id
                JOIN tracks t ON t.id=pt.track_id LEFT JOIN albums al ON al.id=t.album_id
                JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
                WHERE p.id=?1 AND (?2 OR p.artwork_id IS NULL) GROUP BY aw.id ORDER BY min(pt.position) LIMIT 4
            )",
        )?;
        let rows = stmt.query_map(rusqlite::params![id, automatic], |r| {
            r.get::<_, String>(0).map(PathBuf::from)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Publica o arquivo antes da transação. A referência e a inclusão inicial
    /// ficam visíveis juntas, mesmo se outro cliente abrir a biblioteca.
    pub fn create_manual_playlist(
        &self,
        name: &str,
        description: &str,
        cover: &crate::CoverEdit,
        track: Option<i64>,
    ) -> Result<i64> {
        if name.trim().is_empty() {
            return Err(SpotibeeError::InvalidInput(
                "Informe o nome da playlist".into(),
            ));
        }
        let image = if let crate::CoverEdit::Replace(bytes) = cover {
            Some(crate::metadata::artwork::playlist_cover(
                bytes,
                &self.artwork_cache_dir,
                &self.originals,
            )?)
        } else {
            None
        };
        let tx = self.db.conn().unchecked_transaction()?;
        let description = description.trim();
        let id = library_repo::create_playlist(
            &tx,
            name,
            (!description.is_empty()).then_some(description),
        )?;
        if let Some(image) = image {
            let key = library_repo::upsert_artwork(&tx, &image, crate::db::unix_timestamp_secs())?;
            tx.execute(
                "UPDATE playlists SET artwork_id=?2 WHERE id=?1",
                rusqlite::params![id, key],
            )?;
        }
        if let Some(track) = track {
            library_repo::append_track(&tx, id, track)?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn edit_playlist(
        &self,
        id: i64,
        name: &str,
        description: &str,
        cover: &crate::CoverEdit,
    ) -> Result<()> {
        if name.trim().is_empty() {
            return Err(SpotibeeError::InvalidInput(
                "Informe o nome da playlist".into(),
            ));
        }
        let replacement = match cover {
            crate::CoverEdit::Replace(bytes) => Some(crate::metadata::artwork::playlist_cover(
                bytes,
                &self.artwork_cache_dir,
                &self.originals,
            )?),
            _ => None,
        };
        let now = crate::db::unix_timestamp_secs();
        let tx = self.db.conn().unchecked_transaction()?;
        smart::manual(&tx, id)?;
        let artwork = replacement
            .as_ref()
            .map(|art| library_repo::upsert_artwork(&tx, art, now))
            .transpose()?;
        if tx.execute(
            "UPDATE playlists SET name=?2,description=nullif(?3,''),updated_at=?4,
            artwork_id=CASE WHEN ?5 THEN artwork_id ELSE ?6 END WHERE id=?1",
            rusqlite::params![
                id,
                name.trim(),
                description.trim(),
                now,
                matches!(cover, crate::CoverEdit::Keep),
                artwork
            ],
        )? != 1
        {
            return Err(SpotibeeError::NotFound("playlist".into()));
        }
        tx.commit()?;
        Ok(())
    }

    /// Move pelo ID da inclusão, inclusive quando a visão está filtrada.
    pub fn move_playlist_occurrence(
        &self,
        playlist: i64,
        id: i64,
        anchor: i64,
        after: bool,
    ) -> Result<()> {
        use rusqlite::params;
        let tx = self.db.conn().unchecked_transaction()?;
        smart::manual(&tx, playlist)?;
        let position = |key: i64| {
            tx.query_row(
                "SELECT position FROM playlist_tracks WHERE playlist_id=?1 AND id=?2",
                params![playlist, key],
                |r| r.get::<_, i64>(0),
            )
        };
        let from = position(id)?;
        let target = position(anchor)?;
        let to = target + i64::from(after) - i64::from(from < target);
        if id == anchor || from == to {
            return Ok(());
        }
        // Reservar o intervalo no espaço negativo evita colisões com UNIQUE.
        tx.execute(
            "UPDATE playlist_tracks SET position=-position-1
            WHERE playlist_id=?1 AND position BETWEEN ?2 AND ?3",
            params![playlist, from.min(to), from.max(to)],
        )?;
        tx.execute(
            "UPDATE playlist_tracks SET position=CASE WHEN id=?2 THEN ?3 ELSE -position-1+?4 END
            WHERE playlist_id=?1 AND position<0",
            params![playlist, id, to, (from - to).signum()],
        )?;
        tx.execute(
            "UPDATE playlists SET updated_at=?1 WHERE id=?2",
            params![crate::db::unix_timestamp_secs(), playlist],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_playlist_occurrence(&self, playlist: i64, id: i64) -> Result<()> {
        let tx = self.db.conn().unchecked_transaction()?;
        smart::manual(&tx, playlist)?;
        if tx.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id=?1 AND id=?2",
            rusqlite::params![playlist, id],
        )? != 1
        {
            return Err(SpotibeeError::NotFound("ocorrência da playlist".into()));
        }
        tx.execute(
            "UPDATE playlists SET updated_at=?1 WHERE id=?2",
            rusqlite::params![crate::db::unix_timestamp_secs(), playlist],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn playlist_from_folder(
        &self,
        name: &str,
        folder: &Collection,
        filter: &str,
    ) -> Result<i64> {
        let Collection::Folder(root, path, recursive) = folder else {
            return Err(SpotibeeError::InvalidInput("Pasta inválida".into()));
        };
        let tx = self.db.conn().unchecked_transaction()?;
        let id = library_repo::create_playlist(&tx, name, None)?;
        tx.execute(
            "INSERT INTO playlist_tracks(playlist_id,position,track_id,added_at)
            SELECT ?1,row_number() OVER(ORDER BY title COLLATE NOCASE,id)-1,id,?2 FROM tracks
            WHERE is_missing=0 AND root_id=?3 AND instr(replace(path,char(92),'/'),?4)=1
            AND (?5 OR instr(substr(replace(path,char(92),'/'),length(?4)+1),'/')=0)
            AND instr(lower(title),lower(?6))>0",
            rusqlite::params![
                id,
                crate::db::unix_timestamp_secs(),
                root,
                path,
                recursive,
                filter
            ],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub fn create_with_track(&self, name: &str, track: i64) -> Result<i64> {
        library_repo::create_with_track(self.db.conn(), name, track)
    }

    /// Retorna false quando uma repetição precisa de confirmação.
    pub fn append_checked(&self, id: i64, track: i64, allow_duplicate: bool) -> Result<bool> {
        library_repo::append_checked(self.db.conn(), id, track, allow_duplicate)
    }

    pub fn is_favorite(&self, id: i64) -> Result<bool> {
        Ok(self.db.conn().query_row(
            "SELECT EXISTS(SELECT 1 FROM favorites WHERE track_id=?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Uma meia estrela vale 10. Zero é uma nota válida e None remove a avaliação.
    pub fn set_rating(&self, id: i64, rating: Option<u8>) -> Result<()> {
        validate_rating(rating)?;
        if self.db.conn().execute(
            "UPDATE tracks SET rating=?2, updated_at=?3 WHERE id=?1",
            rusqlite::params![id, rating, crate::db::unix_timestamp_secs()],
        )? == 0
        {
            return Err(SpotibeeError::NotFound("faixa".into()));
        }
        Ok(())
    }

    pub fn set_favorite(&self, id: i64, enabled: bool) -> Result<()> {
        if enabled {
            self.db.conn().execute("INSERT INTO favorites(track_id,added_at) VALUES(?1,?2) ON CONFLICT(track_id) DO NOTHING",rusqlite::params![id,crate::db::unix_timestamp_secs()])?;
        } else {
            self.db
                .conn()
                .execute("DELETE FROM favorites WHERE track_id=?1", [id])?;
        }
        Ok(())
    }

    /// Um ID ausente representa Favoritas. Sem preferência, vale a ordem da coleção.
    pub fn playlist_order(&self, id: Option<i64>) -> Result<Option<TrackOrder>> {
        use rusqlite::OptionalExtension;
        let saved = self
            .db
            .conn()
            .query_row(
                "SELECT sort_key, descending FROM playlist_views WHERE playlist_id IS ?1",
                [id],
                |row| Ok((row.get::<_, u8>(0)?, row.get::<_, bool>(1)?)),
            )
            .optional()?;
        Ok(saved.and_then(|(code, descending)| {
            SortKey::PLAYLIST
                .into_iter()
                .find(|key| *key as u8 == code)
                .map(|key| TrackOrder { key, descending })
        }))
    }

    pub fn save_playlist_order(&self, id: Option<i64>, order: Option<TrackOrder>) -> Result<()> {
        if let Some(order) = order {
            if !SortKey::PLAYLIST.contains(&order.key) {
                return Err(SpotibeeError::InvalidInput(
                    "Ordenação inválida para playlist".into(),
                ));
            }
            self.db.conn().execute(
                "INSERT INTO playlist_views(playlist_id,sort_key,descending) VALUES(?1,?2,?3)
                 ON CONFLICT DO UPDATE SET sort_key=excluded.sort_key, descending=excluded.descending",
                rusqlite::params![id, order.key as u8, order.descending],
            )?;
        } else {
            self.db
                .conn()
                .execute("DELETE FROM playlist_views WHERE playlist_id IS ?1", [id])?;
        }
        Ok(())
    }

    pub fn playlist_by_id(&self, id: i64) -> Result<Option<PlaylistSummary>> {
        let mut summary = library_repo::playlist_by_id(self.db.conn(), id)?;
        if let Some(item) = &mut summary
            && smart::dynamic(self.db.conn(), id)?
        {
            item.is_smart = true;
            item.track_count = self.with_smart(id, |_, view| Ok(view.total as u64))?;
        }
        Ok(summary)
    }

    pub fn playlist_occurrences(
        &self,
        id: i64,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<crate::PlaylistOccurrence>> {
        smart::manual(self.db.conn(), id)?;
        library_repo::occurrences(self.db.conn(), id, limit, offset)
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
        if smart::dynamic(self.db.conn(), id)? {
            return Ok(self
                .collection_page(
                    &Collection::Playlist(id),
                    "",
                    limit as usize,
                    offset as usize,
                )?
                .1
                .into_iter()
                .map(|row| row.track)
                .collect());
        }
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

impl LibraryService {
    /// Picos da faixa para visualização. Executar em trabalhador independente da saída.
    pub fn waveform(
        track: &crate::TrackSummary,
        cancelled: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<[f32; 395]>> {
        use crate::audio::{AudioDecoder, DecodeOutcome};
        let mut decoder = AudioDecoder::open(&track.path, track.duration_ms)?;
        let spec = decoder.spec();
        let total =
            u128::from(spec.duration_ms) * u128::from(spec.sample_rate) * u128::from(spec.channels)
                / 1000;
        if total == 0 {
            return Ok(None);
        }
        let mut peaks = [0f32; 395];
        let mut at = 0u128;
        let mut samples = Vec::new();
        while !cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            samples.clear();
            match decoder.decode_next(&mut samples)? {
                DecodeOutcome::Pending => continue,
                DecodeOutcome::Eof => return Ok(Some(peaks)),
                DecodeOutcome::Samples => {}
            }
            for sample in &samples {
                let bin = ((at * 395 / total).min(394)) as usize;
                peaks[bin] = peaks[bin].max(sample.abs().min(1.));
                at += 1;
            }
            std::thread::yield_now();
        }
        Ok(None)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn onda_respeita_cancelamento_e_amostras() {
        let file = tempfile::NamedTempFile::new().unwrap();
        crate::audio::decoder::tests::write_wav(file.path(), 48000, 1.);
        let track = crate::TrackSummary {
            id: 1,
            path: file.path().to_owned(),
            title: String::new(),
            artist: None,
            album: None,
            track_number: None,
            disc_number: 1,
            year: None,
            duration_ms: 1000,
            codec: "wav".into(),
            is_missing: false,
        };
        let cancel = std::sync::atomic::AtomicBool::new(true);
        assert!(LibraryService::waveform(&track, &cancel).unwrap().is_none());
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        let peaks = LibraryService::waveform(&track, &cancel).unwrap().unwrap();
        assert!(peaks.iter().all(|p| *p > 0. && *p <= 1.));
    }

    #[test]
    fn arraste_preserva_datas_lacunas_e_faz_rollback() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        let id = lib.create_playlist("Grande", None).unwrap();
        let conn = lib.db.conn();
        conn.execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(1,1,'a',1,1,'x',1,'C',1,'wav',0,0);
            WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<100000)
            INSERT INTO playlist_tracks(id,playlist_id,track_id,position,added_at) SELECT i,1,1,i*2,i FROM n;
            CREATE TRIGGER falha BEFORE UPDATE ON playlist_tracks WHEN new.position=4 BEGIN SELECT RAISE(ABORT,'teste'); END;").unwrap();
        assert!(lib.move_playlist_occurrence(id, 1, 2, true).is_err());
        assert_eq!(lib.playlist_occurrences(id, 1, 0).unwrap()[0].position, 2);
        conn.execute_batch("DROP TRIGGER falha").unwrap();
        let start = std::time::Instant::now();
        lib.move_playlist_occurrence(id, 1, 100000, true).unwrap();
        eprintln!("mover 100 mil {:?}", start.elapsed());
        let last = lib.playlist_occurrences(id, 1, 99999).unwrap();
        assert_eq!((last[0].id, last[0].added_at), (1, 1));
        lib.move_playlist_occurrence(id, 1, 2, false).unwrap();
        assert_eq!(lib.playlist_occurrences(id, 1, 0).unwrap()[0].id, 1);
        assert!(lib.move_playlist_occurrence(id + 1, 1, 2, false).is_err());
    }

    #[test]
    fn preferencias_por_playlist_e_favoritas_nao_reescrevem_ocorrencias() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at,rating)
            VALUES(1,1,'a',1,1,'x',1,'C',1,'wav',0,0,NULL),(2,1,'b',1,1,'x',1,'B',1,'wav',0,0,0),
                  (3,1,'c',1,1,'x',1,'A',1,'wav',0,0,70)").unwrap();
        let id = lib.create_playlist("Lista", None).unwrap();
        let other = lib.create_playlist("Outra", None).unwrap();
        for track in [1, 3, 2, 3, 1] {
            lib.append_checked(id, track, true).unwrap();
        }
        let original = lib.playlist_occurrences(id, 10, 0).unwrap();
        let list = Collection::Playlist(id);
        let order = TrackOrder {
            key: SortKey::Rating,
            descending: true,
        };
        lib.save_playlist_order(Some(id), Some(order)).unwrap();
        lib.save_playlist_order(None, Some(order)).unwrap();
        lib.save_playlist_order(
            None,
            Some(TrackOrder {
                descending: false,
                ..order
            }),
        )
        .unwrap();
        assert_eq!(lib.playlist_order(Some(other)).unwrap(), None);
        assert!(!lib.playlist_order(None).unwrap().unwrap().descending);
        assert_eq!(lib.playlist_order(Some(id)).unwrap(), Some(order));
        assert!(
            lib.save_playlist_order(
                Some(id),
                Some(TrackOrder {
                    key: SortKey::Relevance,
                    ..order
                })
            )
            .is_err()
        );
        for (descending, expected) in [(true, [1, 3, 2, 0, 4]), (false, [2, 1, 3, 0, 4])] {
            let source = list.ordered(Some(TrackOrder {
                descending,
                ..order
            }));
            let mut ids = Vec::new();
            for offset in [0, 2, 4] {
                let (count, rows) = lib.collection_page(&source, "", 2, offset).unwrap();
                assert_eq!(count, 5);
                ids.extend(rows.iter().map(|item| item.occurrence_id.unwrap()));
            }
            assert_eq!(ids, expected.map(|i: usize| original[i].id));
        }
        for key in SortKey::PLAYLIST {
            for descending in [true, false] {
                let source = list.ordered(Some(TrackOrder { key, descending }));
                assert_eq!(lib.collection_page(&source, "", 3, 1).unwrap().1.len(), 3);
            }
        }
        lib.save_playlist_order(Some(id), None).unwrap();
        assert_eq!(lib.playlist_order(Some(id)).unwrap(), None);
        assert_eq!(lib.playlist_occurrences(id, 10, 0).unwrap(), original);
    }

    #[test]
    fn avaliacao_preserva_legado_e_distingue_zero_de_ausencia() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at,rating)
            VALUES(7,1,'a',1,1,'x',1,'A',1,'wav',0,0,73)").unwrap();
        let id = lib.create_with_track("Lista", 7).unwrap();
        lib.append_checked(id, 7, true).unwrap();
        lib.set_favorite(7, true).unwrap();
        for value in [1, 73, 99, 110, 255] {
            assert!(lib.set_rating(7, Some(value)).is_err());
        }
        assert_eq!(lib.get_track_detail(7).unwrap().unwrap().rating, Some(73));
        assert!(lib.set_rating(8, None).is_err());
        for rating in (0..=100).step_by(10).map(Some).chain([None]) {
            lib.set_rating(7, rating).unwrap();
            assert_eq!(lib.get_track_detail(7).unwrap().unwrap().rating, rating);
            let (_, rows) = lib
                .collection_page(&Collection::Playlist(id), "", 10, 0)
                .unwrap();
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|r| r.rating == rating));
            assert!(lib.is_favorite(7).unwrap());
        }
    }

    #[test]
    fn mosaico_segue_primeira_ocorrencia_de_quatro_capas_distintas() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        lib.db.conn().execute_batch(
            "INSERT INTO library_roots VALUES(1,'/m',0,NULL);
             WITH ids(i) AS (VALUES(1),(2),(3),(4),(5))
             INSERT INTO artwork(id,hash,mime_type,byte_size,cache_path,created_at)
             SELECT i,i,'image/png',1,'capa'||i,0 FROM ids;
             INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at,artwork_id)
             SELECT id,1,cache_path,1,1,hash,1,'A',1,'wav',0,0,id FROM artwork",
        ).unwrap();
        let id = lib.create_playlist("Coleção", None).unwrap();
        for faixa in [4, 4, 1, 3, 5, 2] {
            lib.append_checked(id, faixa, true).unwrap();
        }
        assert_eq!(
            lib.playlist_covers(id).unwrap(),
            ["capa4", "capa1", "capa3", "capa5"].map(PathBuf::from)
        );
        lib.db
            .conn()
            .execute("UPDATE playlists SET artwork_id=2 WHERE id=?1", [id])
            .unwrap();
        assert_eq!(
            lib.automatic_playlist_covers(id).unwrap(),
            ["capa4", "capa1", "capa3", "capa5"].map(PathBuf::from)
        );
        assert_eq!(lib.playlist_covers(id).unwrap(), [PathBuf::from("capa2")]);
    }

    #[test]
    fn editar_e_restaurar_nao_apaga_capa_compartilhada() {
        use crate::CoverEdit;
        let dir = tempfile::tempdir().unwrap();
        let lib = LibraryService::open_in_memory(dir.path().to_owned()).unwrap();
        let a = lib.create_playlist("A", None).unwrap();
        let b = lib.create_playlist("B", None).unwrap();
        assert!(
            lib.edit_playlist(a, "Outro", "", &CoverEdit::Replace(vec![0; 3]))
                .is_err()
        );
        assert_eq!(lib.playlist_by_id(a).unwrap().unwrap().name, "A");
        let image = CoverEdit::Replace(crate::metadata::artwork::test_png(4));
        lib.edit_playlist(a, "Uma", "texto", &image).unwrap();
        lib.edit_playlist(b, "Duas", "", &image).unwrap();
        let paths = lib.playlist_covers(b).unwrap();
        assert_eq!(paths, lib.playlist_covers(a).unwrap());
        assert!(
            lib.edit_playlist(a, "Duas", "", &CoverEdit::Automatic)
                .is_err()
        );
        assert_eq!(
            lib.playlist_by_id(a)
                .unwrap()
                .unwrap()
                .description
                .as_deref(),
            Some("texto")
        );
        lib.edit_playlist(a, "Outra", "", &CoverEdit::Automatic)
            .unwrap();
        assert!(lib.playlist_covers(a).unwrap().is_empty());
        assert!(paths[0].is_file());
        assert_eq!(paths, lib.playlist_covers(b).unwrap());
    }

    #[test]
    fn cria_da_pasta_e_remove_so_uma_inclusao() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(7,1,'/m/sub/a',1,1,'x',1,'A',1,'wav',0,0)").unwrap();
        let id = lib
            .playlist_from_folder("Viagem", &Collection::Folder(1, "/m/".into(), true), "")
            .unwrap();
        lib.append_checked(id, 7, true).unwrap();
        let (n, rows) = lib
            .collection_page(&Collection::Playlist(id), "", 10, 0)
            .unwrap();
        assert_eq!(n, 2);
        assert!(rows[0].added_local.is_some());
        let occurrence = rows[0].occurrence_id.unwrap();
        assert!(lib.remove_playlist_occurrence(id + 1, occurrence).is_err());
        lib.remove_playlist_occurrence(id, occurrence).unwrap();
        let remaining = lib.playlist_occurrences(id, 10, 0).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(Some(remaining[0].id), rows[1].occurrence_id);
    }

    #[test]
    fn criacao_atomica_duplicatas_e_favoritas() {
        let lib = LibraryService::open_in_memory(PathBuf::new()).unwrap();
        assert!(
            lib.create_manual_playlist("Lista", "Ação", &crate::CoverEdit::Automatic, Some(7))
                .is_err()
        );
        assert!(lib.create_with_track("Lista", 7).is_err());
        assert!(lib.list_playlists().unwrap().is_empty());
        lib.db.conn().execute_batch("INSERT INTO library_roots VALUES(1,'/m',0,NULL);
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,title,duration_ms,codec,added_at,updated_at)
            VALUES(7,1,'a',1,1,'x',1,'A',1,'wav',0,0)").unwrap();
        let id = lib.create_with_track("Lista", 7).unwrap();
        assert!(!lib.append_checked(id, 7, false).unwrap());
        assert!(lib.append_checked(id, 7, true).unwrap());
        for _ in 0..2 {
            lib.set_favorite(7, true).unwrap();
        }
        assert!(lib.is_favorite(7).unwrap());
        lib.set_favorite(7, false).unwrap();
        assert!(!lib.is_favorite(7).unwrap());
        assert_eq!(lib.playlist_by_id(id).unwrap().unwrap().track_count, 2);
        assert_eq!(lib.get_track_detail(7).unwrap().unwrap().rating, None);
    }
}
