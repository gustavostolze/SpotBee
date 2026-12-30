-- Raízes de bancos anteriores precisam de evidência antes da primeira associação.
CREATE TABLE root_origins (
    root_id INTEGER PRIMARY KEY REFERENCES library_roots(id) ON DELETE CASCADE,
    identity TEXT NOT NULL
);
