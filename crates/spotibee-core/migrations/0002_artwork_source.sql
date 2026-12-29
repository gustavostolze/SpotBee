-- NULL identifica capas antigas cuja origem será confirmada no próximo scan.
ALTER TABLE tracks ADD COLUMN artwork_embedded INTEGER CHECK (artwork_embedded IN (0, 1));
UPDATE tracks SET artwork_embedded = 0 WHERE artwork_id IS NULL;

-- Não deixar a capa antiga do álbum reaparecer após trocar ou remover a externa.
CREATE TRIGGER refresh_album_artwork
AFTER UPDATE OF artwork_id, album_id ON tracks
WHEN OLD.album_id IS NOT NULL AND OLD.artwork_id IS NOT NULL
 AND (OLD.artwork_id IS NOT NEW.artwork_id OR OLD.album_id IS NOT NEW.album_id)
BEGIN
    UPDATE albums SET artwork_id = (
        SELECT artwork_id FROM tracks
        WHERE album_id = OLD.album_id AND artwork_id IS NOT NULL
        ORDER BY artwork_embedded DESC, id LIMIT 1
    ) WHERE id = OLD.album_id AND artwork_id = OLD.artwork_id;
END;
