CREATE INDEX idx_home_recent ON tracks(last_played_at DESC,id)
    WHERE is_missing=0 AND last_played_at IS NOT NULL;
CREATE INDEX idx_home_rating ON tracks(rating DESC,id)
    WHERE is_missing=0 AND rating IS NOT NULL;
CREATE INDEX idx_home_plays ON tracks(play_count DESC,id)
    WHERE is_missing=0 AND play_count>0;
