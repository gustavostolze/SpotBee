-- Independente da fila e do singleton usados pela CLI.
CREATE TABLE desktop_session (
    id INTEGER PRIMARY KEY CHECK(id=1),
    current_id INTEGER NOT NULL,
    seek_ms INTEGER NOT NULL CHECK(seek_ms>=0),
    volume REAL NOT NULL CHECK(volume BETWEEN 0 AND 1),
    repeat_mode TEXT NOT NULL,
    seed INTEGER,
    history INTEGER NOT NULL
);

-- IDs estáveis, inclusive ao encontrar depois uma faixa ausente.
CREATE TABLE desktop_queue (
    id INTEGER PRIMARY KEY,
    position INTEGER UNIQUE NOT NULL,
    manual INTEGER NOT NULL,
    track_id INTEGER NOT NULL,
    source_id INTEGER,
    original INTEGER
);

CREATE TABLE desktop_history (
    seq INTEGER PRIMARY KEY,
    occurrence INTEGER NOT NULL
);
