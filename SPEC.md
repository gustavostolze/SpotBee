# Spotibee — Especificação Técnica (Fase 1 e Arquitetura Base)

## 1. Visão Geral

**Spotibee** é um reprodutor de músicas local, nativo, multiplataforma e ultraleve, inspirado no **MusicBee**, com foco em:

- Baixíssimo consumo de RAM e CPU (inclusive em bibliotecas com dezenas de milhares de faixas).
- Riqueza de metadados e organização de biblioteca (múltiplos artistas/gêneros, `album_artist`, múltiplos discos, capas deduplicadas, busca instantânea).
- Separação estrita entre o **Core em Rust** e as **camadas de interface**, preparando o projeto para:
  - **Fase 1 (atual):** Core + CLI com subcomandos diretos e player leve no terminal.
  - **Fase 2:** UI Desktop nativa 100% em Rust (ex.: `iced`, `slint`, `egui` ou `GPUI`) para Linux e Windows.
  - **Fase 3:** Recursos avançados (gapless playback, ReplayGain, EQ, smart playlists, file watcher).
  - **Fase 4:** Ponte nativa para Android (ex.: via `UniFFI` + serviço de mídia/AudioFocus/Oboe).

---

## 2. Estrutura do Workspace Cargo

Na Fase 1, o workspace declara apenas `spotibee-core` e `spotibee-cli`. As pastas `spotibee-desktop` e `spotibee-android` ficam reservadas na arquitetura para entrada nas Fases 2 e 4 sem alterar o core.

```text
spotibee/
├── Cargo.toml                      # Workspace root (resolver = "2", workspace.dependencies, workspace.lints)
├── AGENTS.md                       # Regras de engenharia e qualidade do repositório
├── SPEC.md                         # Esta especificação
└── crates/
    ├── spotibee-core/              # Biblioteca central (agnóstica de UI)
    │   ├── Cargo.toml
    │   ├── migrations/
    │   │   └── 0001_initial.sql    # Schema inicial versionado do SQLite
    │   └── src/
    │       ├── lib.rs              # Fachada pública (LibraryService, PlayerController, eventos)
    │       ├── error.rs            # Erros tipados do domínio e infraestrutura (thiserror)
    │       ├── config.rs           # Resolução de caminhos do SO (DB, cache de capas, config)
    │       ├── model/              # Entidades de domínio (Track, Album, Artist, Playlist, QueueItem)
    │       ├── db/                 # Conexão SQLite, PRAGMAs, migrações e repositórios
    │       ├── metadata/           # Extração de tags/duração/capas (lofty) + hash (blake3)
    │       ├── scanner/            # Scanner incremental (walkdir + mtime/size/partial-hash)
    │       ├── queue/              # Gestão da fila, histórico e modos (repeat/shuffle)
    │       └── audio/              # Pipeline PCM (symphonia + resampler + rtrb + cpal)
    │
    ├── spotibee-cli/               # Binário `spotibee` (Fase 1)
    │   ├── Cargo.toml
    │   └── src/
    │       ├── main.rs             # Bootstrap, tracing e despacho de subcomandos (clap)
    │       ├── commands/           # scan, list, search, info, play
    │       └── player_ui.rs        # Controles leves de teclado e barra de status (crossterm)
    │
    ├── spotibee-desktop/           # [Fase 2] UI nativa 100% em Rust (Linux/Windows)
    └── spotibee-android/           # [Fase 4] Bindings FFI (UniFFI) para Android
```

### Fronteira entre Core e UI

Para garantir que CLI (Fase 1), UI Desktop em Rust (Fase 2) e Android (Fase 4) compartilhem exatamente a mesma lógica sem acoplamento:

- **`LibraryService`**: operações síncronas e paginadas de biblioteca (escanear pastas com callback/canal de progresso, listar, buscar via FTS5, consultar detalhes de faixa/álbum/artista, gerenciar playlists).
- **`PlayerController`**: controla a engine via comandos (`PlayTrack`, `LoadQueue`, `Pause`, `Resume`, `Stop`, `Seek`, `SetVolume`, `Next`, `Previous`) e publica snapshots/eventos leves (`PlaybackStateChanged`, `TrackChanged`, `PositionUpdated`, `PlaybackEnded`, `Error`).
- Nenhuma camada de UI acessa SQLite, `symphonia` ou `cpal` diretamente.

---

## 3. Escolha de Crates (Fase 1)

Critérios: 100% Rust sempre que possível (zero dependências C extras de codec), baixo uso de memória, compilação rápida e ausência de runtime `async` (`tokio`) desnecessário no core.

### `spotibee-core`

| Responsabilidade | Crate | Justificativa |
| --- | --- | --- |
| Decodificação de áudio | `symphonia` (`default-features = false`, features: `mp3`, `flac`, `ogg`, `vorbis`, `wav`, `pcm`, `isomp4`, `aac`) | Decodificação 100% Rust para os codecs priorizados, entrega buffers PCM brutos e suporta `seek` preciso — base ideal para gapless, ReplayGain e EQ na Fase 3. |
| Saída de áudio | `cpal` | Abstrai ALSA/PipeWire/PulseAudio (Linux), WASAPI (Windows) e AAudio/Oboe (Android) com callback de tempo real e overhead mínimo. |
| Buffer real-time (SPSC) | `rtrb` | Ring buffer lock-free e wait-free entre a thread decodificadora e o callback do `cpal`, evitando alocações ou travamentos (`Mutex`) na thread de áudio. |
| Resampling de taxa | `rubato` *(ou conversor simples no MVP + `rubato` na sequência)* | Garante reprodução no pitch correto quando a taxa do arquivo (ex.: 44.1 kHz) difere da taxa fixa do dispositivo de saída (ex.: 48 kHz em PipeWire/WASAPI). |
| Leitura de tags e capas | `lofty` | Biblioteca unificada em Rust puro para ID3v1/v2, Vorbis Comments, MP4 atoms e RIFF INFO; suporta multi-valor, `album_artist`, `disc_number`, ReplayGain e capas embutidas. |
| Banco de dados | `rusqlite` (`features = ["bundled"]`) | Síncrono, rápido e previsível; `bundled` embute SQLite atualizado com `FTS5` garantido em Linux, Windows e Android. |
| Varredura de pastas | `walkdir` | Iterador preguiçoso (*lazy*), leve e seguro contra loops de symlink para bibliotecas grandes. |
| Hashing rápido | `blake3` | Hash rápido 100% Rust para hash parcial de arquivos (invalidação/detecção de movimentação) e deduplicação de capas em cache. |
| Caminhos do SO | `directories` | Resolve diretórios padrão XDG (Linux) e AppData (Windows) para banco, cache e configurações. |
| Erros tipados | `thiserror` | Define erros estruturados sem overhead de runtime, fáceis de mapear na CLI, UI Desktop e FFI Android. |
| Telemetria/Logs | `tracing` | Emite logs estruturados no core sem impor backend; cada binário configura seu subscriber. |

### `spotibee-cli`

| Responsabilidade | Crate | Justificativa |
| --- | --- | --- |
| Argumentos/subcomandos | `clap` (`features = ["derive"]`) | CLI declarativa, tipada e com `--help` consistente. |
| Controles de terminal | `crossterm` | Raw mode pontual durante `spotibee play` para capturar atalhos (`Space`, `←/→`, `+/-`, `n/p`, `q`) e atualizar a linha de status em Linux e Windows, sem framework TUI. |
| Erros no binário | `anyhow` | Contexto legível para o usuário final na borda do executável. |
| Saída de logs | `tracing-subscriber` | Configura verbosidade (`RUST_LOG` / `-v`) no terminal sem vazar logs para a saída padrão do player. |

---

## 4. Arquitetura da Engine de Áudio (Pipeline PCM)

```text
[Arquivo local]
      │
      ▼
┌─────────────────────────────────────────┐
│ Thread Decodificadora (std::thread)     │
│  1. symphonia (demux + decode -> f32)   │
│  2. Normalização de canais / sample rate│
│  3. [Fase 3] ReplayGain + EQ (DSP)      │
│  4. Escreve chunks PCM no ring buffer   │
└───────────────────┬─────────────────────┘
                    │  rtrb (SPSC lock-free)
                    ▼
┌─────────────────────────────────────────┐
│ Callback cpal (Thread Real-Time do SO)  │
│  - Lê amostras f32 do ring buffer       │
│  - Aplica ganho de volume (AtomicU32)   │
│  - Preenche silêncio em underrun/pause  │
│  - Atualiza contador de frames tocados  │
│  - ZERO alocação, ZERO lock, ZERO I/O   │
└─────────────────────────────────────────┘
```

- **Preparação para Gapless (Fase 3):** como a thread decodificadora alimenta continuamente o mesmo ring buffer, a troca entre faixas consecutivas com o mesmo formato PCM exigirá apenas abrir o próximo arquivo antes do buffer esvaziar, sem fechar/reabrir o stream do `cpal`.
- **Resampling:** se o dispositivo `cpal` não aceitar o `sample_rate` nativo da faixa, a thread decodificadora converte para o `sample_rate` do stream antes de gravar no ring buffer.

---

## 5. Schema Inicial do SQLite

### PRAGMAs na abertura da conexão

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA synchronous = NORMAL;
PRAGMA temp_store = MEMORY;
PRAGMA busy_timeout = 5000;
```

### Tabelas (`migrations/0001_initial.sql`)

```sql
CREATE TABLE schema_migrations (
    version     INTEGER PRIMARY KEY,
    applied_at  INTEGER NOT NULL
);

CREATE TABLE library_roots (
    id           INTEGER PRIMARY KEY,
    path         TEXT NOT NULL UNIQUE,
    added_at     INTEGER NOT NULL,
    last_scan_at INTEGER
);

-- Capas ficam em disco (cache deduplicado por hash BLAKE3), nunca como BLOB no SQLite.
CREATE TABLE artwork (
    id          INTEGER PRIMARY KEY,
    hash        TEXT NOT NULL UNIQUE,
    mime_type   TEXT NOT NULL,
    width       INTEGER,
    height      INTEGER,
    byte_size   INTEGER NOT NULL,
    cache_path  TEXT NOT NULL,
    created_at  INTEGER NOT NULL
);

CREATE TABLE artists (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    sort_name       TEXT,
    normalized_name TEXT NOT NULL UNIQUE
);

CREATE TABLE albums (
    id              INTEGER PRIMARY KEY,
    title           TEXT NOT NULL,
    sort_title      TEXT,
    normalized_key  TEXT NOT NULL UNIQUE, -- ex.: "<album_artist_norm>|<album_title_norm>"
    album_artist_id INTEGER REFERENCES artists(id) ON DELETE SET NULL,
    year            INTEGER,
    release_date    TEXT,
    disc_total      INTEGER,
    artwork_id      INTEGER REFERENCES artwork(id) ON DELETE SET NULL
);

CREATE TABLE genres (
    id              INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    normalized_name TEXT NOT NULL UNIQUE
);

CREATE TABLE tracks (
    id                    INTEGER PRIMARY KEY,
    root_id               INTEGER NOT NULL REFERENCES library_roots(id) ON DELETE CASCADE,
    path                  TEXT NOT NULL UNIQUE,
    file_size             INTEGER NOT NULL,
    mtime_ns              INTEGER NOT NULL,
    content_hash          TEXT NOT NULL,          -- BLAKE3 parcial (64 KB início + 64 KB fim + tamanho)
    scan_generation       INTEGER NOT NULL,
    is_missing            INTEGER NOT NULL DEFAULT 0,

    title                 TEXT NOT NULL,
    sort_title            TEXT,
    album_id              INTEGER REFERENCES albums(id) ON DELETE SET NULL,
    primary_artist_id     INTEGER REFERENCES artists(id) ON DELETE SET NULL,
    track_number          INTEGER,
    track_total           INTEGER,
    disc_number           INTEGER NOT NULL DEFAULT 1,
    disc_total            INTEGER,
    year                  INTEGER,
    artwork_id            INTEGER REFERENCES artwork(id) ON DELETE SET NULL,

    duration_ms           INTEGER NOT NULL,
    sample_rate           INTEGER,
    channels              INTEGER,
    bit_depth             INTEGER,
    bitrate_kbps          INTEGER,
    codec                 TEXT NOT NULL,

    -- Campos já reservados para Fase 3 (preenchidos a custo zero na leitura com lofty)
    replaygain_track_db   REAL,
    replaygain_album_db   REAL,
    replaygain_track_peak REAL,
    replaygain_album_peak REAL,

    play_count            INTEGER NOT NULL DEFAULT 0,
    rating                INTEGER,                -- 0..100 (compatível com meias estrelas)
    last_played_at        INTEGER,
    added_at              INTEGER NOT NULL,
    updated_at            INTEGER NOT NULL
);

-- Multi-artista estilo MusicBee (role: 'artist' | 'album_artist' | 'composer' | 'featuring')
CREATE TABLE track_artists (
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    role      TEXT NOT NULL DEFAULT 'artist',
    position  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (track_id, artist_id, role)
);

-- Multi-gênero estilo MusicBee
CREATE TABLE track_genres (
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    genre_id  INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    position  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (track_id, genre_id)
);

-- Tags extras/livres para filtros futuros e smart playlists (comment, mood, label, grouping, etc.)
CREATE TABLE track_extra_tags (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    tag_key  TEXT NOT NULL,
    tag_val  TEXT NOT NULL,
    PRIMARY KEY (track_id, tag_key, tag_val)
);

-- Busca instantânea em texto livre (título, álbum, artistas, gêneros, caminho)
CREATE VIRTUAL TABLE tracks_fts USING fts5(
    title,
    album,
    artists,
    genres,
    path,
    content='',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TABLE playlists (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    description TEXT,
    is_smart    INTEGER NOT NULL DEFAULT 0,
    smart_query TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE playlist_tracks (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    track_id    INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    added_at    INTEGER NOT NULL,
    PRIMARY KEY (playlist_id, position)
);

CREATE TABLE playback_queue (
    position  INTEGER PRIMARY KEY,
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    added_at  INTEGER NOT NULL
);

-- Estado persistente singleton do player
CREATE TABLE playback_state (
    id               INTEGER PRIMARY KEY CHECK (id = 1),
    current_position INTEGER,
    seek_ms          INTEGER NOT NULL DEFAULT 0,
    volume           REAL NOT NULL DEFAULT 1.0,
    repeat_mode      TEXT NOT NULL DEFAULT 'off', -- 'off' | 'all' | 'one'
    shuffle          INTEGER NOT NULL DEFAULT 0,
    updated_at       INTEGER NOT NULL
);

-- Índices para listagens e scanner incremental
CREATE INDEX idx_tracks_root_gen ON tracks(root_id, scan_generation);
CREATE INDEX idx_tracks_hash_size ON tracks(content_hash, file_size);
CREATE INDEX idx_tracks_album_order ON tracks(album_id, disc_number, track_number);
CREATE INDEX idx_tracks_primary_artist ON tracks(primary_artist_id);
CREATE INDEX idx_track_artists_artist ON track_artists(artist_id);
CREATE INDEX idx_track_genres_genre ON track_genres(genre_id);
```

### Estratégia do Scanner Incremental (`mtime` + tamanho + hash parcial)

1. **Nova geração:** cada execução de `scan` em uma `library_root` incrementa um inteiro `scan_generation`.
2. **Varredura lazy:** `walkdir` percorre os arquivos filtrando extensões suportadas (`.mp3`, `.flac`, `.ogg`, `.wav`, `.m4a`, `.aac`).
3. **Fast-path (arquivo inalterado):** consulta `(id, file_size, mtime_ns, content_hash)` por `path`. Se `file_size` e `mtime_ns` baterem, atualiza apenas `scan_generation` e `is_missing = 0` — sem abrir o arquivo nem ler tags.
4. **Invalidação por hash parcial:** se `mtime_ns` ou `file_size` mudarem, calcula `content_hash` = `BLAKE3(primeiros 64 KB || últimos 64 KB || file_size_le_bytes)`.
   - Se o `content_hash` continuar igual (ex.: apenas alteração de timestamp), atualiza só `mtime_ns` e `scan_generation`.
   - Se o `content_hash` mudou, re-lê metadados/capas com `lofty` e atualiza `tracks`, relações N:N e `tracks_fts`.
5. **Detecção de arquivo movido/renomeado:** quando um `path` é novo, calcula `content_hash` e verifica se existe uma faixa da mesma raiz ainda não vista (ou `is_missing = 1`) com mesmo `(content_hash, file_size)`. Se houver, atualiza o `path` em vez de recriar a linha — preservando `play_count`, `rating` e participação em playlists.
6. **Capas em cache:** prioriza capa embutida na faixa; se não houver, procura arquivo externo na pasta (`cover.jpg`, `folder.jpg`, `front.jpg`, `.png`, `.webp`). Calcula `BLAKE3` dos bytes da imagem, salva em `<cache_dir>/artwork/<prefixo>/<hash>.<ext>` apenas se ainda não existir e referencia na tabela `artwork`.
7. **Commits em lote:** grava em transações de 250–500 arquivos para alto throughput e pico de RAM constante.
8. **Reconciliação de ausentes:** ao término do scan da raiz, faixas com `scan_generation < current_generation` recebem `is_missing = 1` (ou são removidas quando executado com `--prune`).

---

## 6. Interface CLI da Fase 1

Subcomandos planejados para o binário `spotibee`:

- `spotibee scan <caminho> [--prune]` — registra a pasta (se nova), executa varredura incremental e exibe resumo (adicionadas, atualizadas, inalteradas, ausentes, tempo).
- `spotibee list [--artist <nome>] [--album <nome>] [--limit <n>] [--offset <n>]` — lista faixas da biblioteca em formato tabular compacto.
- `spotibee search <consulta>` — busca instantânea via `FTS5`.
- `spotibee info <track_id>` — exibe metadados completos, propriedades técnicas e caminho do arquivo/capa em cache.
- `spotibee play <track_id | consulta>` — carrega a faixa (ou resultados correspondentes na fila) a partir do SQLite e inicia a reprodução com controles de teclado leves no terminal:
  - `Space`: pausar / retomar
  - `←` / `→`: retroceder / avançar 5s
  - `+` / `-`: ajustar volume
  - `n` / `p`: próxima / anterior na fila
  - `q` / `Ctrl+C`: parar e salvar estado no SQLite

---

## 7. Plano de Implementação do MVP (Fase 1)

1. **Ambiente e pré-requisitos:** validar `rustc`/`cargo` (via `rustup`) e dependências de áudio do SO (no Linux: `pkg-config` e `libasound2-dev` para ALSA/cpal).
2. **Bootstrap do workspace:** criar `Cargo.toml` raiz, `.gitignore`, `crates/spotibee-core` e `crates/spotibee-cli`, validando compilação vazia com `cargo check`.
3. **Configuração, erros e camada SQLite:** implementar `error.rs`, `config.rs`, `migrations/0001_initial.sql`, runner de migrações e testes unitários em SQLite `:memory:`.
4. **Leitura de metadados e cache de capas:** implementar `metadata/` com `lofty` + `blake3`, fallback para arquivos sem tags (nome do arquivo/pasta) e deduplicação de capas em disco.
5. **Scanner incremental:** implementar `scanner/` com `walkdir`, fast-path por `mtime_ns` + `file_size`, hash parcial, detecção de movimentação, batching transacional e indexação `tracks_fts`; cobrir com testes em diretórios temporários.
6. **Repositórios de biblioteca e fila:** implementar listagem paginada, busca FTS5, detalhes por ID e persistência de `playback_queue`/`playback_state`.
7. **Engine de áudio PCM:** implementar decodificador `symphonia` (`f32` interleaved + `seek`), adaptação de canais/sample rate, ring buffer `rtrb`, thread decodificadora, saída `cpal` e `PlayerController`.
8. **CLI `spotibee`:** implementar os subcomandos (`scan`, `list`, `search`, `info`, `play`) e os controles interativos leves com `crossterm`.
9. **Validação fim a fim:** indexar uma pasta real com `.mp3`/`.flac` (e demais codecs suportados), validar re-scan incremental, tocar do SQLite pela CLI, medir uso de RAM e aprovar `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` e `cargo test`.
