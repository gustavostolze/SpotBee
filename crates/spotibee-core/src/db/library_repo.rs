use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::db::{normalize_key, unix_timestamp_secs};
use crate::error::{Result, SpotibeeError};
use crate::model::{
    ArtistRole, AudioProperties, ExtraTag, LibraryRoot, LibraryTrack, ListTracksFilter,
    PlaylistSummary, ReplayGain, TrackArtist, TrackDetail, TrackSummary,
};

/// Metadados mínimos de um arquivo já indexado para fast-path do scanner incremental.
#[derive(Debug, Clone)]
pub struct ExistingTrackRow {
    pub id: i64,
    pub root_id: i64,
    pub artwork_embedded: Option<bool>,
    pub artwork_hash: Option<String>,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub content_hash: String,
}

/// Dados de capa já persistidos em cache de disco para cadastro deduplicado no SQLite.
#[derive(Debug, Clone)]
pub struct ArtworkRecordInput {
    pub hash: String,
    pub mime_type: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub byte_size: u64,
    pub cache_path: PathBuf,
}

/// Artista associado a uma faixa extraído pelo módulo de metadados.
#[derive(Debug, Clone)]
pub struct ArtistEntryInput {
    pub name: String,
    pub role: ArtistRole,
}

/// Payload estruturado de uma faixa lida pelo scanner para inserção ou atualização.
#[derive(Debug, Clone)]
pub struct ScannedTrackInput {
    pub path: PathBuf,
    pub file_size: i64,
    pub mtime_ns: i64,
    pub content_hash: String,
    pub title: String,
    pub sort_title: Option<String>,
    pub album: Option<String>,
    pub sort_album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_number: u32,
    pub disc_total: Option<u32>,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub artists: Vec<ArtistEntryInput>,
    pub genres: Vec<String>,
    pub extra_tags: Vec<ExtraTag>,
    pub artwork: Option<ArtworkRecordInput>,
    pub artwork_embedded: bool,
    pub audio: AudioProperties,
    pub replay_gain: ReplayGain,
}

pub fn register_or_get_root(conn: &Connection, path: &Path) -> Result<LibraryRoot> {
    let path_str = path_to_str(path)?;
    let now = unix_timestamp_secs();

    conn.execute(
        "INSERT INTO library_roots (path, added_at) VALUES (?1, ?2)
         ON CONFLICT(path) DO NOTHING",
        params![path_str, now],
    )?;

    let root = conn.query_row(
        "SELECT id, path, added_at, last_scan_at FROM library_roots WHERE path = ?1",
        params![path_str],
        |row| {
            Ok(LibraryRoot {
                id: row.get(0)?,
                path: PathBuf::from(row.get::<_, String>(1)?),
                added_at: row.get(2)?,
                last_scan_at: row.get(3)?,
            })
        },
    )?;

    Ok(root)
}

pub fn update_root_last_scan(conn: &Connection, root_id: i64) -> Result<()> {
    conn.execute(
        "UPDATE library_roots SET last_scan_at = ?1 WHERE id = ?2",
        params![unix_timestamp_secs(), root_id],
    )?;
    Ok(())
}

pub fn next_scan_generation(conn: &Connection, root_id: i64) -> Result<i64> {
    let next: i64 = conn.query_row(
        "SELECT COALESCE(MAX(scan_generation), 0) + 1 FROM tracks WHERE root_id = ?1",
        params![root_id],
        |row| row.get(0),
    )?;
    Ok(next)
}

pub fn find_existing_track_meta(
    conn: &Connection,
    path: &Path,
) -> Result<Option<ExistingTrackRow>> {
    let path_str = path_to_str(path)?;
    let row = conn
        .query_row(
            "SELECT t.id, t.file_size, t.mtime_ns, t.content_hash, t.root_id, t.artwork_embedded, a.hash
             FROM tracks t LEFT JOIN artwork a ON a.id = t.artwork_id WHERE t.path = ?1",
            params![path_str],
            |row| {
                Ok(ExistingTrackRow {
                    id: row.get(0)?,
                    file_size: row.get(1)?,
                    mtime_ns: row.get(2)?,
                    content_hash: row.get(3)?,
                    root_id: row.get(4)?,
                    artwork_embedded: row.get(5)?,
                    artwork_hash: row.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

pub fn find_moved_track_candidates(
    conn: &Connection,
    root_id: i64,
    content_hash: &str,
    file_size: i64,
    current_generation: i64,
) -> Result<Vec<(i64, PathBuf)>> {
    let mut stmt = conn.prepare(
        "SELECT id, path FROM tracks
         WHERE root_id = ?1
           AND content_hash = ?2
           AND file_size = ?3
           AND scan_generation < ?4
         ORDER BY is_missing DESC, id ASC",
    )?;
    let rows = stmt
        .query_map(
            params![root_id, content_hash, file_size, current_generation],
            |row| Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?))),
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn touch_track_generation(
    conn: &Connection,
    track_id: i64,
    generation: i64,
    updated_mtime_ns: Option<i64>,
) -> Result<()> {
    if let Some(mtime_ns) = updated_mtime_ns {
        conn.execute(
            "UPDATE tracks
             SET scan_generation = ?1, mtime_ns = ?2, is_missing = 0, updated_at = ?3
             WHERE id = ?4",
            params![generation, mtime_ns, unix_timestamp_secs(), track_id],
        )?;
    } else {
        conn.execute(
            "UPDATE tracks
             SET scan_generation = ?1, is_missing = 0
             WHERE id = ?2",
            params![generation, track_id],
        )?;
    }
    Ok(())
}

pub fn update_external_artwork(
    conn: &Connection,
    track_id: i64,
    artwork: Option<&ArtworkRecordInput>,
) -> Result<()> {
    let now = unix_timestamp_secs();
    let artwork_id = artwork
        .map(|art| upsert_artwork(conn, art, now))
        .transpose()?;
    conn.execute(
        "UPDATE tracks SET artwork_id = ?1, updated_at = ?2 WHERE id = ?3",
        params![artwork_id, now, track_id],
    )?;
    if let Some(id) = artwork_id {
        conn.execute(
            "UPDATE albums SET artwork_id = ?1
             WHERE id = (SELECT album_id FROM tracks WHERE id = ?2) AND artwork_id IS NULL",
            params![id, track_id],
        )?;
    }
    Ok(())
}

pub fn upsert_scanned_track(
    conn: &Connection,
    root_id: i64,
    generation: i64,
    existing_id: Option<i64>,
    input: &ScannedTrackInput,
) -> Result<i64> {
    let now = unix_timestamp_secs();
    let path_str = path_to_str(&input.path)?;

    let artwork_id = match &input.artwork {
        Some(art) => Some(upsert_artwork(conn, art, now)?),
        None => None,
    };

    let album_artist_id = match &input.album_artist {
        Some(name) if !name.trim().is_empty() => Some(upsert_artist(conn, name, None)?),
        _ => None,
    };

    let mut artist_rows: Vec<(i64, ArtistRole, i32)> = Vec::with_capacity(input.artists.len() + 1);
    let mut primary_artist_id: Option<i64> = None;

    for (idx, entry) in input.artists.iter().enumerate() {
        if entry.name.trim().is_empty() {
            continue;
        }
        let artist_id = upsert_artist(conn, &entry.name, None)?;
        if primary_artist_id.is_none() && entry.role == ArtistRole::Artist {
            primary_artist_id = Some(artist_id);
        }
        let pos = i32::try_from(idx).unwrap_or(i32::MAX);
        artist_rows.push((artist_id, entry.role, pos));
    }

    if let Some(aa_id) = album_artist_id {
        if primary_artist_id.is_none() {
            primary_artist_id = Some(aa_id);
        }
        let has_aa = artist_rows
            .iter()
            .any(|(id, role, _)| *id == aa_id && *role == ArtistRole::AlbumArtist);
        if !has_aa {
            artist_rows.push((aa_id, ArtistRole::AlbumArtist, 0));
        }
    }

    let album_id = match &input.album {
        Some(title) if !title.trim().is_empty() => Some(upsert_album(
            conn,
            title,
            input.sort_album.as_deref(),
            album_artist_id.or(primary_artist_id),
            input.year,
            input.release_date.as_deref(),
            input.disc_total,
            artwork_id,
        )?),
        _ => None,
    };

    let duration_ms = i64::try_from(input.audio.duration_ms).unwrap_or(i64::MAX);

    let track_id = if let Some(id) = existing_id {
        conn.execute(
            "UPDATE tracks SET
                root_id = ?1,
                path = ?2,
                file_size = ?3,
                mtime_ns = ?4,
                content_hash = ?5,
                scan_generation = ?6,
                is_missing = 0,
                title = ?7,
                sort_title = ?8,
                album_id = ?9,
                primary_artist_id = ?10,
                track_number = ?11,
                track_total = ?12,
                disc_number = ?13,
                disc_total = ?14,
                year = ?15,
                artwork_id = ?16,
                duration_ms = ?17,
                sample_rate = ?18,
                channels = ?19,
                bit_depth = ?20,
                bitrate_kbps = ?21,
                codec = ?22,
                replaygain_track_db = ?23,
                replaygain_album_db = ?24,
                replaygain_track_peak = ?25,
                replaygain_album_peak = ?26,
                artwork_embedded = ?29,
                updated_at = ?27
             WHERE id = ?28",
            params![
                root_id,
                path_str,
                input.file_size,
                input.mtime_ns,
                &input.content_hash,
                generation,
                &input.title,
                input.sort_title.as_deref(),
                album_id,
                primary_artist_id,
                input.track_number,
                input.track_total,
                input.disc_number,
                input.disc_total,
                input.year,
                artwork_id,
                duration_ms,
                input.audio.sample_rate,
                input.audio.channels,
                input.audio.bit_depth,
                input.audio.bitrate_kbps,
                &input.audio.codec,
                input.replay_gain.track_gain_db,
                input.replay_gain.album_gain_db,
                input.replay_gain.track_peak,
                input.replay_gain.album_peak,
                now,
                id,
                input.artwork_embedded,
            ],
        )?;
        id
    } else {
        conn.execute(
            "INSERT INTO tracks (
                id, root_id, path, file_size, mtime_ns, content_hash, scan_generation, is_missing,
                title, sort_title, album_id, primary_artist_id,
                track_number, track_total, disc_number, disc_total, year, artwork_id,
                duration_ms, sample_rate, channels, bit_depth, bitrate_kbps, codec,
                replaygain_track_db, replaygain_album_db, replaygain_track_peak, replaygain_album_peak,
                added_at, updated_at, artwork_embedded
             ) VALUES (
                (SELECT last_id+1 FROM track_sequence), ?1, ?2, ?3, ?4, ?5, ?6, 0,
                ?7, ?8, ?9, ?10,
                ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26,
                ?27, ?28, ?29
             )",
            params![
                root_id,
                path_str,
                input.file_size,
                input.mtime_ns,
                &input.content_hash,
                generation,
                &input.title,
                input.sort_title.as_deref(),
                album_id,
                primary_artist_id,
                input.track_number,
                input.track_total,
                input.disc_number,
                input.disc_total,
                input.year,
                artwork_id,
                duration_ms,
                input.audio.sample_rate,
                input.audio.channels,
                input.audio.bit_depth,
                input.audio.bitrate_kbps,
                &input.audio.codec,
                input.replay_gain.track_gain_db,
                input.replay_gain.album_gain_db,
                input.replay_gain.track_peak,
                input.replay_gain.album_peak,
                now,
                now,
                input.artwork_embedded,
            ],
        )?;
        conn.last_insert_rowid()
    };

    // Atualiza relações N:N (artistas, gêneros e tags extras).
    conn.execute(
        "DELETE FROM track_artists WHERE track_id = ?1",
        params![track_id],
    )?;
    for (artist_id, role, position) in artist_rows {
        conn.execute(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role, position)
             VALUES (?1, ?2, ?3, ?4)",
            params![track_id, artist_id, role.as_str(), position],
        )?;
    }

    conn.execute(
        "DELETE FROM track_genres WHERE track_id = ?1",
        params![track_id],
    )?;
    for (idx, genre) in input.genres.iter().enumerate() {
        if genre.trim().is_empty() {
            continue;
        }
        let genre_id = upsert_genre(conn, genre)?;
        let pos = i32::try_from(idx).unwrap_or(i32::MAX);
        conn.execute(
            "INSERT OR IGNORE INTO track_genres (track_id, genre_id, position)
             VALUES (?1, ?2, ?3)",
            params![track_id, genre_id, pos],
        )?;
    }

    conn.execute(
        "DELETE FROM track_extra_tags WHERE track_id = ?1",
        params![track_id],
    )?;
    for tag in &input.extra_tags {
        if tag.key.trim().is_empty() || tag.value.trim().is_empty() {
            continue;
        }
        conn.execute(
            "INSERT OR IGNORE INTO track_extra_tags (track_id, tag_key, tag_val)
             VALUES (?1, ?2, ?3)",
            params![track_id, tag.key.trim(), tag.value.trim()],
        )?;
    }

    let artists_joined = input
        .artists
        .iter()
        .map(|a| a.name.as_str())
        .chain(input.album_artist.as_deref())
        .collect::<Vec<_>>()
        .join(" ");
    let genres_joined = input.genres.join(" ");

    sync_track_fts(
        conn,
        track_id,
        &input.title,
        input.album.as_deref().unwrap_or(""),
        &artists_joined,
        &genres_joined,
        path_str,
    )?;

    Ok(track_id)
}

/// Reconcilia faixas da raiz não vistas na geração atual: marca `is_missing = 1` ou remove com `prune = true`.
pub fn reconcile_missing(
    conn: &Connection,
    root_id: i64,
    generation: i64,
    prune: bool,
) -> Result<(u64, u64)> {
    if prune {
        conn.execute(
            "DELETE FROM tracks_fts WHERE rowid IN (
                SELECT id FROM tracks WHERE root_id = ?1 AND scan_generation < ?2
            )",
            params![root_id, generation],
        )?;
        let removed = conn.execute(
            "DELETE FROM tracks WHERE root_id = ?1 AND scan_generation < ?2",
            params![root_id, generation],
        )?;
        let pruned = u64::try_from(removed).unwrap_or(0);
        Ok((0, pruned))
    } else {
        let updated = conn.execute(
            "UPDATE tracks
             SET is_missing = 1, updated_at = ?1
             WHERE root_id = ?2 AND scan_generation < ?3 AND is_missing = 0",
            params![unix_timestamp_secs(), root_id, generation],
        )?;
        let missing = u64::try_from(updated).unwrap_or(0);
        Ok((missing, 0))
    }
}

pub fn list_tracks(conn: &Connection, filter: &ListTracksFilter) -> Result<Vec<TrackSummary>> {
    let limit = if filter.limit == 0 { 50 } else { filter.limit };
    let artist_like = filter
        .artist
        .as_deref()
        .map(|s| format!("%{}%", normalize_key(s)));
    let album_like = filter
        .album
        .as_deref()
        .map(|s| format!("%{}%", normalize_key(s)));
    let genre_like = filter
        .genre
        .as_deref()
        .map(|s| format!("%{}%", normalize_key(s)));

    let mut stmt = conn.prepare(
        "SELECT
            t.id, t.path, t.title, ar.name, al.title,
            t.track_number, t.disc_number, t.year, t.duration_ms, t.codec, t.is_missing
         FROM tracks t
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         LEFT JOIN albums al ON al.id = t.album_id
         WHERE (?1 = 1 OR t.is_missing = 0)
           AND (?2 IS NULL OR EXISTS (
                SELECT 1 FROM track_artists ta
                JOIN artists a2 ON a2.id = ta.artist_id
                WHERE ta.track_id = t.id AND a2.normalized_name LIKE ?2
           ))
           AND (?3 IS NULL OR LOWER(COALESCE(al.title, '')) LIKE ?3)
           AND (?4 IS NULL OR EXISTS (
                SELECT 1 FROM track_genres tg
                JOIN genres g ON g.id = tg.genre_id
                WHERE tg.track_id = t.id AND g.normalized_name LIKE ?4
           ))
         ORDER BY
            COALESCE(ar.sort_name, ar.name, '') COLLATE NOCASE ASC,
            COALESCE(al.sort_title, al.title, '') COLLATE NOCASE ASC,
            t.disc_number ASC,
            COALESCE(t.track_number, 999999) ASC,
            t.title COLLATE NOCASE ASC
         LIMIT ?5 OFFSET ?6",
    )?;

    let include_missing = i64::from(filter.include_missing);
    let rows = stmt
        .query_map(
            params![
                include_missing,
                artist_like.as_deref(),
                album_like.as_deref(),
                genre_like.as_deref(),
                i64::from(limit),
                i64::from(filter.offset),
            ],
            map_track_summary,
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    Ok(rows)
}

pub fn search_tracks(conn: &Connection, query: &str, limit: u32) -> Result<Vec<TrackSummary>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    let limit = i64::from(if limit == 0 { 50 } else { limit });
    let fts_query = build_fts_query(trimmed);

    if !fts_query.is_empty() {
        let mut stmt = conn.prepare(
            "SELECT
                t.id, t.path, t.title, ar.name, al.title,
                t.track_number, t.disc_number, t.year, t.duration_ms, t.codec, t.is_missing
             FROM tracks_fts f
             JOIN tracks t ON t.id = f.rowid
             LEFT JOIN artists ar ON ar.id = t.primary_artist_id
             LEFT JOIN albums al ON al.id = t.album_id
             WHERE tracks_fts MATCH ?1 AND t.is_missing = 0
             ORDER BY bm25(tracks_fts) ASC, t.title COLLATE NOCASE ASC, t.id
             LIMIT ?2",
        )?;

        let rows = stmt.query_map(params![fts_query, limit], map_track_summary)?;
        return Ok(rows.collect::<rusqlite::Result<_>>()?);
    }

    // Pontuação literal compartilha o predicado do catálogo.
    Ok(track_page(conn, trimmed, limit as usize, 0)?
        .into_iter()
        .map(|item| item.track)
        .collect())
}

// Projeção comum às páginas de faixas. O índice de track_genres começa por track_id.
macro_rules! library_columns {
    () => {
        "t.id,t.path,t.title,ar.name,al.title,t.track_number,t.disc_number,t.year,
        t.duration_ms,t.codec,t.is_missing,aw.cache_path,t.primary_artist_id,t.album_id,t.rating,
        (SELECT group_concat(g.name, ', ' ORDER BY g.name) FROM track_genres tg
         JOIN genres g ON g.id=tg.genre_id WHERE tg.track_id=t.id),
        t.bitrate_kbps,t.sample_rate,t.play_count,
        strftime('%d/%m/%Y %H:%M', t.last_played_at, 'unixepoch', 'localtime')"
    };
}
pub(crate) use library_columns;

// Os mesmos predicados determinam o tamanho da rolagem e as linhas de cada página.
// Somente literais SQL são combinados, todos os valores vêm de parâmetros.
macro_rules! catalog_query {
    ($from:literal, $order:literal, $rank:literal, $value:expr) => {
        (
            concat!("SELECT COUNT(*) ", $from),
            concat!(
                "SELECT ",
                library_columns!(),
                "
                 FROM (SELECT t.id, t.title, ",
                $rank,
                " AS rank ",
                $from,
                " ORDER BY ",
                $order,
                ", t.id LIMIT ?2 OFFSET ?3) page
                 JOIN tracks t ON t.id = page.id
                 LEFT JOIN artists ar ON ar.id = t.primary_artist_id
                 LEFT JOIN albums al ON al.id = t.album_id
                 LEFT JOIN artwork aw ON aw.id = COALESCE(t.artwork_id, al.artwork_id)
                 ORDER BY page.rank, page.title COLLATE NOCASE, page.id"
            ),
            concat!(
                "INSERT INTO active(position,track_id)
                SELECT row_number() OVER ()-1, id FROM (SELECT t.id, ",
                $rank,
                " AS rank ",
                $from,
                " ORDER BY ",
                $order,
                ", t.id)"
            ),
            $value,
        )
    };
}

pub(crate) fn catalog_sql(query: &str) -> (&'static str, &'static str, &'static str, String) {
    let query = query.trim();
    if query.is_empty() {
        return catalog_query!(
            "FROM tracks t WHERE t.is_missing = 0 AND ?1 = ''",
            "t.title COLLATE NOCASE",
            "0",
            String::new()
        );
    }

    let fts = build_fts_query(query);
    if !fts.is_empty() {
        return catalog_query!(
            "FROM tracks_fts f JOIN tracks t ON t.id = f.rowid
             WHERE tracks_fts MATCH ?1 AND t.is_missing = 0",
            "rank, t.title COLLATE NOCASE",
            "bm25(tracks_fts)",
            fts
        );
    }

    // Busca composta apenas por pontuação.
    catalog_query!(
        "FROM tracks t
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         LEFT JOIN albums al ON al.id = t.album_id
         WHERE t.is_missing = 0 AND (instr(t.title, ?1) > 0 OR instr(ar.name, ?1) > 0
              OR instr(al.title, ?1) > 0 OR instr(t.path, ?1) > 0)",
        "t.title COLLATE NOCASE",
        "0",
        query.to_owned()
    )
}

pub fn count_tracks(conn: &Connection, query: &str) -> Result<usize> {
    let (count, _, _, value) = catalog_sql(query);
    Ok(conn.query_row(count, [value], |row| row.get(0))?)
}

pub fn track_page(
    conn: &Connection,
    query: &str,
    limit: usize,
    offset: usize,
) -> Result<Vec<LibraryTrack>> {
    let (_, page, _, value) = catalog_sql(query);
    let mut stmt = conn.prepare_cached(page)?;
    let rows = stmt.query_map(params![value, limit, offset], map_library_track)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn map_library_track(row: &Row<'_>) -> rusqlite::Result<LibraryTrack> {
    Ok(LibraryTrack {
        genre: row.get(15)?,
        bitrate_kbps: row.get(16)?,
        sample_rate: row.get(17)?,
        play_count: row.get(18)?,
        last_played_local: row.get(19)?,
        rating: row
            .get::<_, Option<i64>>(14)?
            .and_then(|v| u8::try_from(v).ok()),
        occurrence_id: None,
        added_local: None,
        artist_id: row.get(12)?,
        album_id: row.get(13)?,
        track: map_track_summary(row)?,
        artwork_cache_path: row.get::<_, Option<String>>(11)?.map(PathBuf::from),
    })
}

/// Índice transitório de uma busca por conexão. Apenas IDs, em ordem de
/// relevância. A tabela temporária pode transbordar para disco.
pub(crate) fn rank_tracks(conn: &Connection, fts: &str) -> Result<()> {
    conn.execute_batch(
        "PRAGMA temp_store = FILE;
         CREATE TEMP TABLE IF NOT EXISTS ranked_tracks(track_id INTEGER NOT NULL);",
    )?;
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM temp.ranked_tracks", [])?;
    tx.execute(
        "INSERT INTO temp.ranked_tracks(track_id)
         SELECT t.id FROM tracks_fts f JOIN tracks t ON t.id = f.rowid
         WHERE tracks_fts MATCH ?1 AND t.is_missing = 0
         ORDER BY bm25(tracks_fts), t.title COLLATE NOCASE, t.id",
        [fts],
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn ranked_page(
    conn: &Connection,
    limit: usize,
    offset: usize,
) -> Result<Vec<LibraryTrack>> {
    let mut stmt = conn.prepare_cached(concat!(
        "SELECT ",
        library_columns!(),
        "
         FROM temp.ranked_tracks r JOIN tracks t ON t.id = r.track_id
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         LEFT JOIN albums al ON al.id = t.album_id
         LEFT JOIN artwork aw ON aw.id = COALESCE(t.artwork_id, al.artwork_id)
         WHERE r.rowid > ?1 ORDER BY r.rowid LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![offset, limit], map_library_track)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get_track_summary(conn: &Connection, track_id: i64) -> Result<Option<TrackSummary>> {
    let row = conn
        .query_row(
            "SELECT
                t.id, t.path, t.title, ar.name, al.title,
                t.track_number, t.disc_number, t.year, t.duration_ms, t.codec, t.is_missing
             FROM tracks t
             LEFT JOIN artists ar ON ar.id = t.primary_artist_id
             LEFT JOIN albums al ON al.id = t.album_id
             WHERE t.id = ?1",
            params![track_id],
            map_track_summary,
        )
        .optional()?;
    Ok(row)
}

pub fn get_track_detail(conn: &Connection, track_id: i64) -> Result<Option<TrackDetail>> {
    let base = conn
        .query_row(
            "SELECT
                t.id, t.root_id, t.path, t.file_size, t.title, t.sort_title,
                al.title, aa.name,
                t.track_number, t.track_total, t.disc_number, t.disc_total, t.year,
                COALESCE(aw_t.cache_path, aw_a.cache_path),
                t.duration_ms, t.sample_rate, t.channels, t.bit_depth, t.bitrate_kbps, t.codec,
                t.replaygain_track_db, t.replaygain_album_db, t.replaygain_track_peak, t.replaygain_album_peak,
                t.play_count, t.rating, t.last_played_at, t.is_missing
             FROM tracks t
             LEFT JOIN albums al ON al.id = t.album_id
             LEFT JOIN artists aa ON aa.id = al.album_artist_id
             LEFT JOIN artwork aw_t ON aw_t.id = t.artwork_id
             LEFT JOIN artwork aw_a ON aw_a.id = al.artwork_id
             WHERE t.id = ?1",
            params![track_id],
            |row| {
                Ok(TrackDetail {
                    id: row.get(0)?,
                    root_id: row.get(1)?,
                    path: PathBuf::from(row.get::<_, String>(2)?),
                    file_size: u64::try_from(row.get::<_, i64>(3)?.max(0)).unwrap_or(0),
                    title: row.get(4)?,
                    sort_title: row.get(5)?,
                    album: row.get(6)?,
                    album_artist: row.get(7)?,
                    track_number: row.get(8)?,
                    track_total: row.get(9)?,
                    disc_number: row.get::<_, u32>(10)?,
                    disc_total: row.get(11)?,
                    year: row.get(12)?,
                    artists: Vec::new(),
                    genres: Vec::new(),
                    extra_tags: Vec::new(),
                    artwork_cache_path: row.get::<_, Option<String>>(13)?.map(PathBuf::from),
                    audio: AudioProperties {
                        duration_ms: u64::try_from(row.get::<_, i64>(14)?.max(0)).unwrap_or(0),
                        sample_rate: row.get(15)?,
                        channels: row.get(16)?,
                        bit_depth: row.get(17)?,
                        bitrate_kbps: row.get(18)?,
                        codec: row.get(19)?,
                    },
                    replay_gain: ReplayGain {
                        track_gain_db: row.get(20)?,
                        album_gain_db: row.get(21)?,
                        track_peak: row.get(22)?,
                        album_peak: row.get(23)?,
                    },
                    play_count: u64::try_from(row.get::<_, i64>(24)?.max(0)).unwrap_or(0),
                    rating: row
                        .get::<_, Option<i64>>(25)?
                        .and_then(|v| u8::try_from(v).ok()),
                    last_played_at: row.get(26)?,
                    is_missing: row.get::<_, i64>(27)? != 0,
                })
            },
        )
        .optional()?;

    let Some(mut detail) = base else {
        return Ok(None);
    };

    let mut artist_stmt = conn.prepare(
        "SELECT ta.artist_id, a.name, ta.role, ta.position
         FROM track_artists ta
         JOIN artists a ON a.id = ta.artist_id
         WHERE ta.track_id = ?1
         ORDER BY ta.role ASC, ta.position ASC",
    )?;
    detail.artists = artist_stmt
        .query_map(params![track_id], |row| {
            let role_str: String = row.get(2)?;
            Ok(TrackArtist {
                artist_id: row.get(0)?,
                name: row.get(1)?,
                role: ArtistRole::parse(&role_str),
                position: row.get(3)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut genre_stmt = conn.prepare(
        "SELECT g.name
         FROM track_genres tg
         JOIN genres g ON g.id = tg.genre_id
         WHERE tg.track_id = ?1
         ORDER BY tg.position ASC",
    )?;
    detail.genres = genre_stmt
        .query_map(params![track_id], |row| row.get(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut extra_stmt = conn.prepare(
        "SELECT tag_key, tag_val
         FROM track_extra_tags
         WHERE track_id = ?1
         ORDER BY tag_key ASC, tag_val ASC",
    )?;
    detail.extra_tags = extra_stmt
        .query_map(params![track_id], |row| {
            Ok(ExtraTag {
                key: row.get(0)?,
                value: row.get(1)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    Ok(Some(detail))
}

pub fn increment_play_count(conn: &Connection, track_id: i64) -> Result<()> {
    let now = unix_timestamp_secs();
    conn.execute(
        "UPDATE tracks
         SET play_count = play_count + 1, last_played_at = ?1, updated_at = ?1
         WHERE id = ?2",
        params![now, track_id],
    )?;
    Ok(())
}

pub fn create_playlist(conn: &Connection, name: &str, description: Option<&str>) -> Result<i64> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(SpotibeeError::InvalidInput(
            "nome da playlist não pode ser vazio".to_string(),
        ));
    }

    let now = unix_timestamp_secs();
    conn.execute(
        "INSERT INTO playlists (name, description, is_smart, created_at, updated_at)
         VALUES (?1, ?2, 0, ?3, ?3)",
        params![trimmed, description, now],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn list_playlists(conn: &Connection) -> Result<Vec<PlaylistSummary>> {
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, p.description, p.is_smart, COUNT(pt.track_id)
         FROM playlists p
         LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
         GROUP BY p.id
         ORDER BY p.name COLLATE NOCASE ASC",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(PlaylistSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                description: row.get(2)?,
                is_smart: row.get::<_, i64>(3)? != 0,
                track_count: u64::try_from(row.get::<_, i64>(4)?.max(0)).unwrap_or(0),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn find_playlist_id_by_name(conn: &Connection, name: &str) -> Result<Option<i64>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id,name FROM playlists WHERE name=?1 COLLATE NOCASE
        ORDER BY (name=?1 COLLATE BINARY) DESC,id LIMIT 2",
    )?;
    let mut rows = stmt.query([name.trim()])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let id = row.get(0)?;
    if row.get::<_, String>(1)? != name.trim() && rows.next()?.is_some() {
        return Err(SpotibeeError::InvalidInput(
            "Nome ambíguo. Informe a grafia exata da playlist.".into(),
        ));
    }
    Ok(Some(id))
}

pub fn playlist_by_id(conn: &Connection, id: i64) -> Result<Option<PlaylistSummary>> {
    Ok(conn.query_row("SELECT name,description,is_smart,(SELECT count(*) FROM playlist_tracks WHERE playlist_id=?1)
        FROM playlists WHERE id=?1",[id],|r|Ok(PlaylistSummary{id,name:r.get(0)?,description:r.get(1)?,is_smart:r.get(2)?,track_count:r.get(3)?})).optional()?)
}

pub fn occurrences(
    conn: &Connection,
    id: i64,
    limit: usize,
    offset: usize,
) -> Result<Vec<crate::PlaylistOccurrence>> {
    let mut stmt = conn.prepare_cached(concat!(
        "SELECT ",
        library_columns!(),
        ",pt.id,pt.position,pt.added_at
        FROM playlist_tracks pt JOIN tracks t ON t.id=pt.track_id
        LEFT JOIN artists ar ON ar.id=t.primary_artist_id LEFT JOIN albums al ON al.id=t.album_id
        LEFT JOIN artwork aw ON aw.id=coalesce(t.artwork_id,al.artwork_id)
        WHERE pt.playlist_id=?1 ORDER BY pt.position LIMIT ?2 OFFSET ?3"
    ))?;
    let rows = stmt.query_map(params![id, limit, offset], |r| {
        Ok(crate::PlaylistOccurrence {
            id: r.get(20)?,
            position: r.get(21)?,
            added_at: r.get(22)?,
            item: map_library_track(r)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn add_track_to_playlist(conn: &Connection, playlist_id: i64, track_id: i64) -> Result<usize> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let position = append_track(&tx, playlist_id, track_id)?;
    tx.commit()?;
    Ok(position)
}

pub(crate) fn create_with_track(conn: &Connection, name: &str, track_id: i64) -> Result<i64> {
    let tx = conn.unchecked_transaction()?;
    let id = create_playlist(&tx, name, None)?;
    append_track(&tx, id, track_id)?;
    tx.commit()?;
    Ok(id)
}

pub(crate) fn append_checked(
    conn: &Connection,
    id: i64,
    track: i64,
    allow_duplicate: bool,
) -> Result<bool> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if !allow_duplicate
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlist_tracks WHERE playlist_id=?1 AND track_id=?2)",
            params![id, track],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(false);
    }
    append_track(&tx, id, track)?;
    tx.commit()?;
    Ok(true)
}

fn append_track(tx: &Connection, playlist_id: i64, track_id: i64) -> Result<usize> {
    let now = unix_timestamp_secs();
    let next_pos: i64 = tx
        .query_row(
            "INSERT INTO playlist_tracks (playlist_id, position, track_id, added_at)
             SELECT ?1, (
                 SELECT COALESCE(MAX(position) + 1, 0)
                 FROM playlist_tracks WHERE playlist_id = ?1
             ), id, ?3
             FROM tracks WHERE id = ?2 RETURNING position",
            params![playlist_id, track_id, now],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| SpotibeeError::NotFound(format!("faixa id={track_id} não encontrada")))?;
    tx.execute(
        "UPDATE playlists SET updated_at = ?1 WHERE id = ?2",
        params![now, playlist_id],
    )?;
    Ok(usize::try_from(next_pos).unwrap_or(0))
}

pub fn get_playlist_tracks(conn: &Connection, playlist_id: i64) -> Result<Vec<TrackSummary>> {
    get_playlist_page(conn, playlist_id, u32::MAX, 0)
}

pub fn get_playlist_page(
    conn: &Connection,
    playlist_id: i64,
    limit: u32,
    offset: u32,
) -> Result<Vec<TrackSummary>> {
    let mut stmt = conn.prepare(
        "SELECT
            t.id, t.path, t.title, ar.name, al.title,
            t.track_number, t.disc_number, t.year, t.duration_ms, t.codec, t.is_missing
         FROM playlist_tracks pt
         JOIN tracks t ON t.id = pt.track_id
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         LEFT JOIN albums al ON al.id = t.album_id
         WHERE pt.playlist_id = ?1
         ORDER BY pt.position ASC LIMIT ?2 OFFSET ?3",
    )?;
    let rows = stmt
        .query_map(params![playlist_id, limit, offset], map_track_summary)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn upsert_artwork(conn: &Connection, art: &ArtworkRecordInput, now: i64) -> Result<i64> {
    let cache_path_str = path_to_str(&art.cache_path)?;
    let byte_size = i64::try_from(art.byte_size).unwrap_or(i64::MAX);

    conn.execute(
        "INSERT INTO artwork (hash, mime_type, width, height, byte_size, cache_path, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(hash) DO NOTHING",
        params![
            &art.hash,
            &art.mime_type,
            art.width,
            art.height,
            byte_size,
            cache_path_str,
            now
        ],
    )?;

    let id: i64 = conn.query_row(
        "SELECT id FROM artwork WHERE hash = ?1",
        params![&art.hash],
        |row| row.get(0),
    )?;
    Ok(id)
}

fn upsert_artist(conn: &Connection, name: &str, sort_name: Option<&str>) -> Result<i64> {
    let trimmed = name.trim();
    let normalized = normalize_key(trimmed);

    conn.execute(
        "INSERT INTO artists (name, sort_name, normalized_name)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(normalized_name) DO NOTHING",
        params![trimmed, sort_name, &normalized],
    )?;

    let id: i64 = conn.query_row(
        "SELECT id FROM artists WHERE normalized_name = ?1",
        params![&normalized],
        |row| row.get(0),
    )?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
fn upsert_album(
    conn: &Connection,
    title: &str,
    sort_title: Option<&str>,
    album_artist_id: Option<i64>,
    year: Option<i32>,
    release_date: Option<&str>,
    disc_total: Option<u32>,
    artwork_id: Option<i64>,
) -> Result<i64> {
    let trimmed = title.trim();
    let title_norm = normalize_key(trimmed);
    let artist_part = album_artist_id
        .map(|id| id.to_string())
        .unwrap_or_else(|| "none".to_string());
    let normalized_key = format!("{artist_part}|{title_norm}");

    conn.execute(
        "INSERT INTO albums (
            title, sort_title, normalized_key, album_artist_id, year, release_date, disc_total, artwork_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(normalized_key) DO UPDATE SET
            year = COALESCE(albums.year, excluded.year),
            release_date = COALESCE(albums.release_date, excluded.release_date),
            disc_total = COALESCE(albums.disc_total, excluded.disc_total),
            artwork_id = COALESCE(albums.artwork_id, excluded.artwork_id)",
        params![
            trimmed,
            sort_title,
            &normalized_key,
            album_artist_id,
            year,
            release_date,
            disc_total,
            artwork_id
        ],
    )?;

    let id: i64 = conn.query_row(
        "SELECT id FROM albums WHERE normalized_key = ?1",
        params![&normalized_key],
        |row| row.get(0),
    )?;
    Ok(id)
}

fn upsert_genre(conn: &Connection, name: &str) -> Result<i64> {
    let trimmed = name.trim();
    let normalized = normalize_key(trimmed);

    conn.execute(
        "INSERT INTO genres (name, normalized_name)
         VALUES (?1, ?2)
         ON CONFLICT(normalized_name) DO NOTHING",
        params![trimmed, &normalized],
    )?;

    let id: i64 = conn.query_row(
        "SELECT id FROM genres WHERE normalized_name = ?1",
        params![&normalized],
        |row| row.get(0),
    )?;
    Ok(id)
}

fn sync_track_fts(
    conn: &Connection,
    track_id: i64,
    title: &str,
    album: &str,
    artists: &str,
    genres: &str,
    path: &str,
) -> Result<()> {
    conn.execute("DELETE FROM tracks_fts WHERE rowid = ?1", params![track_id])?;
    conn.execute(
        "INSERT INTO tracks_fts (rowid, title, album, artists, genres, path)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![track_id, title, album, artists, genres, path],
    )?;
    Ok(())
}

pub(crate) fn map_track_summary(row: &Row<'_>) -> rusqlite::Result<TrackSummary> {
    Ok(TrackSummary {
        id: row.get(0)?,
        path: PathBuf::from(row.get::<_, String>(1)?),
        title: row.get(2)?,
        artist: row.get(3)?,
        album: row.get(4)?,
        track_number: row.get(5)?,
        disc_number: row.get(6)?,
        year: row.get(7)?,
        duration_ms: u64::try_from(row.get::<_, i64>(8)?.max(0)).unwrap_or(0),
        codec: row.get(9)?,
        is_missing: row.get::<_, i64>(10)? != 0,
    })
}

pub(crate) fn build_fts_query(raw: &str) -> String {
    raw.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| format!("\"{token}\"*"))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn path_to_str(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| {
        SpotibeeError::InvalidInput(format!("caminho não UTF-8: '{}'", path.display()))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::db::Database;

    fn sample_track(path: &str, title: &str, hash: &str) -> ScannedTrackInput {
        ScannedTrackInput {
            path: PathBuf::from(path),
            file_size: 1024,
            mtime_ns: 1_700_000_000_000_000_000,
            content_hash: hash.to_string(),
            title: title.to_string(),
            sort_title: None,
            album: Some("Dark Side of the Moon".to_string()),
            sort_album: None,
            album_artist: Some("Pink Floyd".to_string()),
            track_number: Some(4),
            track_total: Some(10),
            disc_number: 1,
            disc_total: Some(1),
            year: Some(1973),
            release_date: Some("1973-03-01".to_string()),
            artists: vec![
                ArtistEntryInput {
                    name: "Pink Floyd".to_string(),
                    role: ArtistRole::Artist,
                },
                ArtistEntryInput {
                    name: "Roger Waters".to_string(),
                    role: ArtistRole::Composer,
                },
            ],
            genres: vec!["Progressive Rock".to_string(), "Psychedelic".to_string()],
            extra_tags: vec![ExtraTag {
                key: "mood".to_string(),
                value: "atmospheric".to_string(),
            }],
            artwork: None,
            artwork_embedded: false,
            audio: AudioProperties {
                duration_ms: 413_000,
                sample_rate: Some(44_100),
                channels: Some(2),
                bit_depth: Some(16),
                bitrate_kbps: Some(920),
                codec: "flac".to_string(),
            },
            replay_gain: ReplayGain {
                track_gain_db: Some(-6.5),
                album_gain_db: Some(-6.2),
                track_peak: Some(0.98),
                album_peak: Some(0.99),
            },
        }
    }

    #[test]
    fn paginas_estaveis_com_empates_busca_e_ausentes() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.conn();
        let root = register_or_get_root(conn, Path::new("/music")).unwrap();
        let mut ids = Vec::new();
        for i in 0..6 {
            let track = sample_track(&format!("/music/{i}.flac"), "Água!", &i.to_string());
            let generation = if i == 0 { 1 } else { 2 };
            ids.push(upsert_scanned_track(conn, root.id, generation, None, &track).unwrap());
        }
        reconcile_missing(conn, root.id, 2, false).unwrap();

        for query in ["", "  ", "agua", "águ", "pink agua", "!"] {
            assert_eq!(count_tracks(conn, query).unwrap(), 5);
            let mut found = Vec::new();
            for offset in [0, 2, 4, 6] {
                let page = track_page(conn, query, 2, offset).unwrap();
                assert!(page.len() <= 2);
                found.extend(page.into_iter().map(|item| item.track.id));
            }
            assert_eq!(found, ids[1..]);
        }
        assert_eq!(count_tracks(conn, "inexistente").unwrap(), 0);
        assert!(track_page(conn, "", 0, 0).unwrap().is_empty());
        assert!(search_tracks(conn, " ", 10).unwrap().is_empty());
    }

    #[test]
    fn curingas_sao_literais_para_catalogo_e_cli() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.conn();
        let root = register_or_get_root(conn, Path::new("/music")).unwrap();
        for (i, title) in ["100%", "x_y", "normal"].iter().enumerate() {
            let item = sample_track(&format!("/music/{i}.wav"), title, &i.to_string());
            upsert_scanned_track(conn, root.id, 1, None, &item).unwrap();
        }
        for (query, title) in [("%", "100%"), ("_", "x_y")] {
            assert_eq!(count_tracks(conn, query).unwrap(), 1);
            assert_eq!(search_tracks(conn, query, 20).unwrap()[0].title, title);
            assert_eq!(
                track_page(conn, query, 20, 0).unwrap()[0].track.title,
                title
            );
        }
    }

    #[test]
    fn pontuacao_separa_termos_sem_unir_palavras() {
        let db = Database::open_in_memory().unwrap();
        let root = register_or_get_root(db.conn(), Path::new("/music")).unwrap();
        let track = sample_track("/music/01.flac", "Álpha-Beta / D'água", "hash");
        let id = upsert_scanned_track(db.conn(), root.id, 1, None, &track).unwrap();
        for query in [
            "alpha-beta",
            "alpha beta",
            "álpha/beta",
            "D'água",
            "alpha_beta",
        ] {
            assert_eq!(search_tracks(db.conn(), query, 10).unwrap()[0].id, id);
        }
    }

    #[test]
    fn falha_ao_atualizar_playlist_reverte_insercao() {
        let db = Database::open_in_memory().unwrap();
        let conn = db.conn();
        let root = register_or_get_root(conn, Path::new("/music")).unwrap();
        let track = sample_track("/music/a.flac", "A", "hash");
        let id = upsert_scanned_track(conn, root.id, 1, None, &track).unwrap();
        let playlist = create_playlist(conn, "Teste", None).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER falha BEFORE UPDATE ON playlists
            BEGIN SELECT RAISE(ABORT, 'falha simulada'); END;",
        )
        .unwrap();
        assert!(add_track_to_playlist(conn, playlist, id).is_err());
        assert!(get_playlist_tracks(conn, playlist).unwrap().is_empty());
    }

    #[test]
    fn falha_ao_salvar_estado_reverte_troca_de_fila() {
        use crate::db::queue_repo;
        use crate::model::PlaybackState;

        let mut db = Database::open_in_memory().unwrap();
        let conn = db.conn_mut();
        let root = register_or_get_root(conn, Path::new("/music")).unwrap();
        let track = sample_track("/music/a.flac", "A", "hash");
        let id = upsert_scanned_track(conn, root.id, 1, None, &track).unwrap();
        let state = PlaybackState {
            current_position: Some(0),
            seek_ms: 123,
            ..Default::default()
        };
        queue_repo::save_session(conn, &[id], &state).unwrap();
        conn.execute_batch(
            "CREATE TRIGGER falha BEFORE UPDATE ON playback_state
            BEGIN SELECT RAISE(ABORT, 'falha simulada'); END;",
        )
        .unwrap();
        assert!(queue_repo::save_session(conn, &[id, id], &PlaybackState::default()).is_err());
        assert_eq!(queue_repo::load_queue(conn).unwrap().len(), 1);
        assert_eq!(queue_repo::load_playback_state(conn).unwrap(), state);
    }

    #[test]
    fn upsert_busca_fts_detalhes_e_playlists_sem_duplicar_faixa() {
        let db = Database::open_in_memory().unwrap();
        let root = register_or_get_root(db.conn(), Path::new("/music")).unwrap();

        let track_id = upsert_scanned_track(
            db.conn(),
            root.id,
            1,
            None,
            &sample_track("/music/time.flac", "Time", "hash-time"),
        )
        .unwrap();

        let found = search_tracks(db.conn(), "pink prog", 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, track_id);

        let detail = get_track_detail(db.conn(), track_id).unwrap().unwrap();
        assert_eq!(detail.genres.len(), 2);
        assert!(detail.artists.len() >= 2);
        assert_eq!(detail.extra_tags.len(), 1);
        assert_eq!(detail.replay_gain.track_gain_db, Some(-6.5));

        // Mesma música em duas playlists sem duplicar o registro em tracks.
        let p1 = create_playlist(db.conn(), "Clássicos", None).unwrap();
        let p2 = create_playlist(db.conn(), "Foco", Some("Para codar")).unwrap();
        add_track_to_playlist(db.conn(), p1, track_id).unwrap();
        add_track_to_playlist(db.conn(), p2, track_id).unwrap();

        assert_eq!(get_playlist_tracks(db.conn(), p1).unwrap().len(), 1);
        assert_eq!(get_playlist_tracks(db.conn(), p2).unwrap().len(), 1);

        let track_count: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(track_count, 1);

        // Relocação preserva track_id e vínculo nas playlists.
        let moved = sample_track("/music/floyd/time.flac", "Time", "hash-time");
        upsert_scanned_track(db.conn(), root.id, 2, Some(track_id), &moved).unwrap();
        let p1_tracks = get_playlist_tracks(db.conn(), p1).unwrap();
        assert_eq!(p1_tracks[0].path, PathBuf::from("/music/floyd/time.flac"));
    }
}
