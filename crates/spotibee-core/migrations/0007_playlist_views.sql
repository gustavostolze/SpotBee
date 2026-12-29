-- A visão não altera posições ou datas. Uma única linha sem playlist representa Favoritas.
CREATE TABLE playlist_views (
    playlist_id INTEGER UNIQUE REFERENCES playlists(id) ON DELETE CASCADE,
    sort_key    INTEGER NOT NULL CHECK (sort_key BETWEEN 1 AND 10),
    descending  INTEGER NOT NULL CHECK (descending IN (0, 1))
);
CREATE UNIQUE INDEX idx_favorites_view ON playlist_views((1)) WHERE playlist_id IS NULL;
