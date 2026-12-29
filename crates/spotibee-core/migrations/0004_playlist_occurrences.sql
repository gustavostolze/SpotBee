-- A posição pode mudar. A ocorrência conserva a identidade mesmo após remoções.
CREATE TABLE playlist_occurrences (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    added_at    INTEGER NOT NULL,
    UNIQUE (playlist_id, position)
);

INSERT INTO playlist_occurrences (playlist_id, position, track_id, added_at)
SELECT playlist_id, position, track_id, added_at
FROM playlist_tracks ORDER BY playlist_id, position;

DROP TABLE playlist_tracks;
ALTER TABLE playlist_occurrences RENAME TO playlist_tracks;
CREATE INDEX idx_playlist_tracks_track ON playlist_tracks(track_id);
CREATE INDEX idx_playlist_tracks_added ON playlist_tracks(playlist_id, added_at, id);
