-- A marca inclui órfãos conhecidos e nunca diminui, mesmo sem faixas.
CREATE TABLE track_sequence (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    last_id INTEGER NOT NULL
);
INSERT INTO track_sequence SELECT 1, max(coalesce((SELECT max(id) FROM tracks),0),
    coalesce((SELECT max(track_id) FROM desktop_queue),0));

CREATE TRIGGER reserve_track_id AFTER INSERT ON tracks BEGIN
    SELECT CASE WHEN NEW.id <= (SELECT last_id FROM track_sequence)
        THEN raise(ABORT, 'identidade de faixa reservada') END;
    UPDATE track_sequence SET last_id=NEW.id;
END;
CREATE TRIGGER immutable_track_id BEFORE UPDATE OF id ON tracks
WHEN OLD.id != NEW.id BEGIN
    SELECT raise(ABORT, 'identidade de faixa imutável');
END;

-- Somente a ocorrência AUTOINCREMENT, protegida pela FK desde a v4,
-- atesta que o número salvo ainda pertence à mesma faixa.
CREATE TABLE pending_desktop AS
    SELECT q.*, s.seek_ms AS old_seek_ms FROM desktop_queue q
    LEFT JOIN desktop_session s ON s.current_id=q.id
    WHERE NOT EXISTS (SELECT 1 FROM playlist_tracks p JOIN tracks t ON t.id=p.track_id
                      WHERE p.id=q.source_id AND p.track_id=q.track_id);
CREATE UNIQUE INDEX pending_id ON pending_desktop(id);
CREATE UNIQUE INDEX pending_position ON pending_desktop(position);
CREATE TABLE pending_history AS SELECT * FROM desktop_history
    WHERE occurrence IN (SELECT id FROM pending_desktop);
DELETE FROM desktop_history WHERE occurrence IN (SELECT id FROM pending_desktop);
DELETE FROM desktop_queue WHERE id IN (SELECT id FROM pending_desktop);

ALTER TABLE desktop_session RENAME TO previous_session;
CREATE TABLE desktop_session (
    id INTEGER PRIMARY KEY CHECK(id=1),
    current_id INTEGER,
    seek_ms INTEGER NOT NULL CHECK(seek_ms>=0),
    volume REAL NOT NULL CHECK(volume BETWEEN 0 AND 1),
    repeat_mode TEXT NOT NULL,
    seed INTEGER,
    history INTEGER NOT NULL
);
INSERT INTO desktop_session SELECT * FROM previous_session;
DROP TABLE previous_session;
