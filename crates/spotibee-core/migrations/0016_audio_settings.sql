-- Preferências independentes da existência de uma fila salva.
CREATE TABLE audio_settings (
    client TEXT PRIMARY KEY CHECK(client IN ('cli','desktop')),
    gain_mode TEXT NOT NULL DEFAULT 'off'
);
