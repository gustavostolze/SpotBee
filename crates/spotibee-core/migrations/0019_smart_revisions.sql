-- Uma revisão não volta a existir nem se o ID de uma playlist for reutilizado.
CREATE TABLE smart_revisions (
    revision INTEGER PRIMARY KEY AUTOINCREMENT,
    playlist_id INTEGER NOT NULL UNIQUE REFERENCES playlists(id) ON DELETE CASCADE
);
INSERT INTO smart_revisions(playlist_id) SELECT id FROM playlists
    WHERE is_smart<>0 OR smart_query IS NOT NULL;

CREATE TRIGGER smart_created AFTER INSERT ON playlists
WHEN NEW.is_smart<>0 OR NEW.smart_query IS NOT NULL BEGIN
    INSERT INTO smart_revisions(playlist_id) VALUES(NEW.id);
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_changed AFTER UPDATE OF name,description,artwork_id,is_smart,smart_query ON playlists
WHEN NEW.is_smart<>0 OR NEW.smart_query IS NOT NULL OR OLD.is_smart<>0 OR OLD.smart_query IS NOT NULL BEGIN
    DELETE FROM smart_revisions WHERE playlist_id=OLD.id;
    INSERT INTO smart_revisions(playlist_id) SELECT NEW.id
        WHERE NEW.is_smart<>0 OR NEW.smart_query IS NOT NULL;
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_removed AFTER DELETE ON playlists
WHEN OLD.is_smart<>0 OR OLD.smart_query IS NOT NULL BEGIN
    DELETE FROM home_shortcuts WHERE kind='playlist' AND entity=OLD.id;
    UPDATE catalog_revision SET revision=revision+1;
END;
