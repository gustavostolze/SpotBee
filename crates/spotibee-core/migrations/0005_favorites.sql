CREATE TABLE favorites (
    track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
    added_at INTEGER NOT NULL
);
CREATE INDEX idx_favorites_added ON favorites(added_at, track_id);
CREATE INDEX idx_playlist_membership ON playlist_tracks(playlist_id, track_id);
