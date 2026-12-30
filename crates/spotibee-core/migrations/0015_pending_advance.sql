-- A faixa terminou, mas o próximo início ainda não foi entregue.
CREATE TABLE pending_advance (
    client TEXT PRIMARY KEY CHECK(client IN ('cli','desktop')),
    cursor INTEGER NOT NULL,
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE
);
CREATE TRIGGER clear_cli_boundary AFTER UPDATE ON playback_state BEGIN
    DELETE FROM pending_advance WHERE client='cli';
END;
CREATE TRIGGER clear_cli_queue_boundary AFTER DELETE ON playback_queue BEGIN
    DELETE FROM pending_advance WHERE client='cli' AND cursor=OLD.position;
END;
