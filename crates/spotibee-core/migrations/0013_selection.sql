-- Alterações de verificação e de sessão não mudam as visões de músicas.
CREATE TABLE catalog_revision (catalog BLOB PRIMARY KEY, revision INTEGER NOT NULL);
INSERT INTO catalog_revision VALUES(randomblob(16),0);
CREATE TRIGGER tracks_added AFTER INSERT ON tracks BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER tracks_removed AFTER DELETE ON tracks BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER tracks_changed AFTER UPDATE OF title,path,root_id,album_id,primary_artist_id,
    track_number,disc_number,year,duration_ms,rating,play_count,last_played_at,added_at ON tracks BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER availability_changed AFTER UPDATE OF is_missing ON tracks WHEN OLD.is_missing<>NEW.is_missing BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER playlist_tracks_INSERT AFTER INSERT ON playlist_tracks BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER playlist_tracks_UPDATE AFTER UPDATE ON playlist_tracks BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER playlist_tracks_DELETE AFTER DELETE ON playlist_tracks BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER favorites_INSERT AFTER INSERT ON favorites BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER favorites_UPDATE AFTER UPDATE ON favorites BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER favorites_DELETE AFTER DELETE ON favorites BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER track_artists_INSERT AFTER INSERT ON track_artists BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER track_artists_UPDATE AFTER UPDATE ON track_artists BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;
CREATE TRIGGER track_artists_DELETE AFTER DELETE ON track_artists BEGIN
    UPDATE catalog_revision SET revision=revision+1;
END;

-- Limite de oito visões recentes. A seleção expirada deve ser refeita.
CREATE TABLE selection_views(id INTEGER PRIMARY KEY AUTOINCREMENT, token BLOB UNIQUE NOT NULL);
CREATE TABLE selection_rows(
    view_id INTEGER NOT NULL REFERENCES selection_views(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    source_id INTEGER,
    PRIMARY KEY(view_id,position)
) WITHOUT ROWID;
