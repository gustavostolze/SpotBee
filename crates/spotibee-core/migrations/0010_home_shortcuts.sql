CREATE TABLE home_shortcuts (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    entity INTEGER NOT NULL,
    path TEXT NOT NULL DEFAULT '',
    pinned INTEGER,
    recency INTEGER,
    UNIQUE(kind,entity,path)
);
CREATE INDEX idx_shortcut_order ON home_shortcuts(pinned,recency DESC);
INSERT INTO home_shortcuts(kind,entity,pinned) VALUES('favorites',0,0);
