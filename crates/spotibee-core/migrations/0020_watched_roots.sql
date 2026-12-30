-- Ausência de preferência explícita significa monitoramento desligado.
CREATE TABLE watched_roots (
    root_id INTEGER PRIMARY KEY REFERENCES library_roots(id) ON DELETE CASCADE
);
