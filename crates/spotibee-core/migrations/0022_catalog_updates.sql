-- A troca de capa externa pode manter todos os campos de ordenação intactos.
CREATE TRIGGER external_artwork_changed AFTER UPDATE OF artwork_id ON tracks
WHEN NEW.artwork_id IS NOT OLD.artwork_id BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER root_added AFTER INSERT ON library_roots BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER root_removed AFTER DELETE ON library_roots BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER ordinary_playlist_created AFTER INSERT ON playlists
WHEN NEW.is_smart=0 AND NEW.smart_query IS NULL BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER ordinary_playlist_removed AFTER DELETE ON playlists
WHEN OLD.is_smart=0 AND OLD.smart_query IS NULL BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER ordinary_playlist_changed AFTER UPDATE OF name,description,artwork_id ON playlists
WHEN NEW.is_smart=0 AND NEW.smart_query IS NULL AND
     (NEW.name IS NOT OLD.name OR NEW.description IS NOT OLD.description OR NEW.artwork_id IS NOT OLD.artwork_id) BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
