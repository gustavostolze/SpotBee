-- Spotibee — Migração 0001: Schema inicial estilo MusicBee

CREATE TABLE IF NOT EXISTS library_roots (
    id           INTEGER PRIMARY KEY,
    path         TEXT NOT NULL UNIQUE,
    added_at     INTEGER NOT NULL,
    last_scan_at INTEGER
);

-- Capas ficam em disco (cache deduplicado por hash BLAKE3), nunca como BLOB no SQLite.
CREATE TABLE IF NOT EXISTS artwork (
    id          INTEGER PRIMARY KEY,
    hash        TEXT NOT NULL UNIQUE,
    mime_type   TEXT NOT NULL,
    width       INTEGER,
    height      INTEGER,
    byte_size   INTEGER NOT NULL,
    cache_path  TEXT NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS artists (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    sort_name       TEXT,
    normalized_name TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS albums (
    id              INTEGER PRIMARY KEY,
    title           TEXT NOT NULL,
    sort_title      TEXT,
    normalized_key  TEXT NOT NULL UNIQUE,
    album_artist_id INTEGER REFERENCES artists(id) ON DELETE SET NULL,
    year            INTEGER,
    release_date    TEXT,
    disc_total      INTEGER,
    artwork_id      INTEGER REFERENCES artwork(id) ON DELETE SET NULL
);

CREATE TABLE IF NOT EXISTS genres (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    normalized_name TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS tracks (
    id                    INTEGER PRIMARY KEY,
    root_id               INTEGER NOT NULL REFERENCES library_roots(id) ON DELETE CASCADE,
    path                  TEXT NOT NULL UNIQUE,
    file_size             INTEGER NOT NULL,
    mtime_ns              INTEGER NOT NULL,
    content_hash          TEXT NOT NULL,
    scan_generation       INTEGER NOT NULL,
    is_missing            INTEGER NOT NULL DEFAULT 0,

    title                 TEXT NOT NULL,
    sort_title            TEXT,
    album_id              INTEGER REFERENCES albums(id) ON DELETE SET NULL,
    primary_artist_id     INTEGER REFERENCES artists(id) ON DELETE SET NULL,
    track_number          INTEGER,
    track_total           INTEGER,
    disc_number           INTEGER NOT NULL DEFAULT 1,
    disc_total            INTEGER,
    year                  INTEGER,
    artwork_id            INTEGER REFERENCES artwork(id) ON DELETE SET NULL,

    duration_ms           INTEGER NOT NULL,
    sample_rate           INTEGER,
    channels              INTEGER,
    bit_depth             INTEGER,
    bitrate_kbps          INTEGER,
    codec                 TEXT NOT NULL,

    replaygain_track_db   REAL,
    replaygain_album_db   REAL,
    replaygain_track_peak REAL,
    replaygain_album_peak REAL,

    play_count            INTEGER NOT NULL DEFAULT 0,
    rating                INTEGER,
    last_played_at        INTEGER,
    added_at              INTEGER NOT NULL,
    updated_at            INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS track_artists (
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    role      TEXT NOT NULL DEFAULT 'artist',
    position  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (track_id, artist_id, role)
);

CREATE TABLE IF NOT EXISTS track_genres (
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    genre_id  INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    position  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (track_id, genre_id)
);

CREATE TABLE IF NOT EXISTS track_extra_tags (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    tag_key  TEXT NOT NULL,
    tag_val  TEXT NOT NULL,
    PRIMARY KEY (track_id, tag_key, tag_val)
);

-- Índice FTS5 sincronizado por rowid = tracks.id para busca instantânea (< 5 ms).
CREATE VIRTUAL TABLE IF NOT EXISTS tracks_fts USING fts5(
    title,
    album,
    artists,
    genres,
    path,
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TABLE IF NOT EXISTS playlists (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT,
    is_smart    INTEGER NOT NULL DEFAULT 0,
    smart_query TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_tracks (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    added_at    INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, position)
);

CREATE TABLE IF NOT EXISTS playback_queue (
    position  INTEGER PRIMARY KEY,
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    added_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS playback_state (
    id               INTEGER PRIMARY KEY CHECK (id = 1),
    current_position INTEGER,
    seek_ms          INTEGER NOT NULL DEFAULT 0,
    volume           REAL NOT NULL DEFAULT 1.0,
    repeat_mode      TEXT NOT NULL DEFAULT 'off',
    shuffle          INTEGER NOT NULL DEFAULT 0,
    updated_at       INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tracks_root_gen ON tracks(root_id, scan_generation);
CREATE INDEX IF NOT EXISTS idx_tracks_hash_size ON tracks(content_hash, file_size);
CREATE INDEX IF NOT EXISTS idx_tracks_album_order ON tracks(album_id, disc_number, track_number);
CREATE INDEX IF NOT EXISTS idx_tracks_primary_artist ON tracks(primary_artist_id);
CREATE INDEX IF NOT EXISTS idx_track_artists_artist ON track_artists(artist_id);
CREATE INDEX IF NOT EXISTS idx_track_genres_genre ON track_genres(genre_id);
CREATE INDEX IF NOT EXISTS idx_playlist_tracks_track ON playlist_tracks(track_id);
