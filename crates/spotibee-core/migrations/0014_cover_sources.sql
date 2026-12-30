CREATE INDEX cover_sources ON tracks(artwork_id,artwork_embedded DESC,id)
    WHERE is_missing=0;
CREATE INDEX custom_covers ON playlists(artwork_id) WHERE artwork_id IS NOT NULL;
