-- Percorre o catálogo em ordem de título sem ordenar todas as faixas a cada página.
CREATE INDEX idx_tracks_available_title ON tracks(title COLLATE NOCASE, id) WHERE is_missing = 0;
