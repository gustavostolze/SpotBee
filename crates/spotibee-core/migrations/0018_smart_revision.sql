-- Predicados de playlist também dependem das relações e tags.
CREATE TRIGGER smart_track_extra_tags_INSERT AFTER INSERT ON track_extra_tags BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_track_extra_tags_UPDATE AFTER UPDATE ON track_extra_tags BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_track_extra_tags_DELETE AFTER DELETE ON track_extra_tags BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_track_genres_INSERT AFTER INSERT ON track_genres BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_track_genres_UPDATE AFTER UPDATE ON track_genres BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_track_genres_DELETE AFTER DELETE ON track_genres BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_artists_UPDATE AFTER UPDATE ON artists BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_albums_UPDATE AFTER UPDATE ON albums BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER smart_genres_UPDATE AFTER UPDATE ON genres BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
