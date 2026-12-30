CREATE TABLE eq_presets (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    format INTEGER NOT NULL DEFAULT 1,
    revision INTEGER NOT NULL DEFAULT 1,
    name TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE,
    curve TEXT NOT NULL
);

-- A seleção é uma cópia local. O ID pode sobreviver a uma exclusão para
-- comunicar a perda da referência sem apagar a curva do outro cliente.
CREATE TABLE eq_preferences (
    client TEXT PRIMARY KEY CHECK(client IN ('cli','desktop')),
    format INTEGER NOT NULL DEFAULT 1,
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
    preset_id INTEGER,
    revision INTEGER,
    curve TEXT NOT NULL,
    CHECK ((preset_id IS NULL) = (revision IS NULL))
);
