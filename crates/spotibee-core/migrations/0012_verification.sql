ALTER TABLE tracks ADD COLUMN full_hash TEXT;
ALTER TABLE tracks ADD COLUMN verify_priority INTEGER NOT NULL DEFAULT 0;
CREATE INDEX pending_verification ON tracks(verify_priority DESC,id)
    WHERE full_hash IS NULL AND is_missing=0;
CREATE INDEX verified_content ON tracks(root_id,full_hash) WHERE full_hash IS NOT NULL;
CREATE TRIGGER queue_verification AFTER INSERT ON tracks BEGIN
    UPDATE tracks SET verify_priority=1 WHERE id=NEW.id;
END;
CREATE TRIGGER invalidate_verification AFTER UPDATE OF path,file_size,mtime_ns,content_hash ON tracks
WHEN OLD.path<>NEW.path OR OLD.file_size<>NEW.file_size OR OLD.mtime_ns<>NEW.mtime_ns OR OLD.content_hash<>NEW.content_hash
BEGIN
    UPDATE tracks SET full_hash=NULL,verify_priority=1 WHERE id=NEW.id;
END;

CREATE TABLE verification (
    id INTEGER PRIMARY KEY CHECK(id=1),
    automatic INTEGER NOT NULL,
    paused INTEGER NOT NULL
);
INSERT INTO verification VALUES (1,1,0);
CREATE TABLE independent_copies (
    missing INTEGER REFERENCES tracks(id) ON DELETE CASCADE,
    present INTEGER REFERENCES tracks(id) ON DELETE CASCADE,
    PRIMARY KEY (missing,present)
);
