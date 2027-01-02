# Spotibee — Especificação Técnica (Core, CLI e Desktop)

## 1. Visão Geral

**Spotibee** é um reprodutor de músicas local, nativo, multiplataforma e ultraleve, inspirado no **MusicBee**, com foco em:

- Baixíssimo consumo de RAM e CPU (inclusive em bibliotecas com dezenas de milhares de faixas).
- Riqueza de metadados e organização de biblioteca (múltiplos artistas/gêneros, `album_artist`, múltiplos discos, capas deduplicadas, busca instantânea).
- Separação estrita entre o **Core em Rust** e as **camadas de interface**, preparando o projeto para:
  - **Fase 1 (concluída):** Core + CLI com subcomandos diretos e player leve no terminal.
  - **Fase 2 (2.1 estabilizada):** UI Desktop nativa 100% em Rust com `egui` e `eframe` para Linux e Windows.
  - **Fase 3:** Recursos avançados (gapless playback, ReplayGain, EQ, smart playlists, file watcher).
  - **Fase 4:** Ponte nativa para Android (ex.: via `UniFFI` + serviço de mídia/AudioFocus/Oboe).

---

## 2. Estrutura do Workspace Cargo

Em `92adced`, o workspace inclui core e CLI (Rust 1.89) e desktop (Rust 1.95, egui/eframe 0.38.1 com glow). Android é futuro. A árvore abaixo resume a arquitetura de origem. As seções 3 a 7 registram a base da Fase 1. Consultar as migrações versionadas e o [ROADMAP](ROADMAP.md) para o estado implementado, e as seções 8 e 9 para o plano aprovado.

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

- **`LibraryService`** expõe scanner, catálogo paginado, busca FTS5, detalhes de faixa, playlists e persistência. As páginas por artista e álbum são extensões planejadas.
- **`PlayerController`** recebe comandos e publica `StateChanged`, `TrackChanged`, `PlaybackEnded` e `Error`. A posição vem de `snapshot()`. O desktop a consulta a cada 200 ms enquanto toca.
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
| Resampling de taxa | FIR polifásico interno (3.1.2) | Garante reprodução no pitch correto quando a taxa do arquivo (ex.: 44.1 kHz) difere da taxa fixa do dispositivo de saída (ex.: 48 kHz em PipeWire/WASAPI). |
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

---

## 8. Decisões do desktop

Planejamento aprovado em 29/12/2026 para as [etapas 2.2 a 2.10](ROADMAP.md#plano-aprovado-após-a-21). Os comportamentos abaixo descrevem o produto desejado. Em `92adced`, por exemplo, um clique ainda toca, a janela requer 980 pontos de largura e o desktop não restaura sua própria sessão.

### Reprodução e fila

- **D01 · Seek.** Espaço alterna Play/Pause. ← e → deslocam 5 s, ou 15 s com Shift. A roda usa os mesmos intervalos. Torná-los configuráveis fica para depois.
- **D02 · Troca de faixa.** Ctrl + ←/→ aciona Anterior/Próxima. Até 3 s inclusive, Anterior volta se houver histórico. Depois de 3 s, reinicia a atual.
- **D03 · Roda e foco.** Seek só sobre progresso e tempos. Volume em passos de 5% só sobre ícone e barra de volume. Listas e painéis mantêm a rolagem. Texto, diálogos, menus e controles focados têm prioridade.
- **D04 · Linhas.** Clique simples seleciona. Duplo clique válido na mesma ocorrência ou Enter na seleção reproduz. Links de artista e álbum navegam com realce ao passar o ponteiro. Na coluna antes da capa, o número dá lugar ao indicador de reprodução ou pausa na ocorrência atual. Ao passar sobre a linha, mostrar Play ou Pause conforme o estado. A seleção tem fundo próprio e a faixa atual usa âmbar.
- **D05 · Contexto.** Tocar um resultado inicia a sequência completa da busca na ordem exibida, a partir da ocorrência escolhida. Limpar a busca, navegar ou reordenar a tela preserva a fila. O mesmo princípio vale para coleções.
- **D06 · Tocar a seguir.** Consumir inserções em ordem de inclusão (FIFO), antes de retomar o contexto. Adicionar ao fim coloca a música depois da sequência restante. Nenhuma das ações interrompe a atual.
- **D07 · Repetição.** Alternar desligada, contexto e faixa. Mostrar ícone neutro, âmbar com ponto ou âmbar com 1, com descrição acessível. Desligada encerra ao fim. Contexto reinicia a origem sem reinserir adições manuais consumidas. Faixa repete no avanço automático e permite Próxima manual.
- **D08 · Shuffle.** Preservar atual, histórico e prioridade manual. Embaralhar as ocorrências pendentes uma vez por ciclo, independentemente da repetição. Anterior percorre o histórico real. Desligar recupera a ordem das pendentes sem alterar a playlist.

### Layout e continuidade

- **D09 · Vertical.** Em 768 × 1336, manter ícones à esquerda, painel direito inicialmente recolhido, expansão sobre o conteúdo e barra inferior adaptada. Reposicionar o painel acima do transporte será uma opção futura.
- **D10 · Painéis.** Abrir ou recolher pelos botões sempre acessíveis. Sem fixação, fechar com clique externo, Esc, botão do painel ou abertura da outra lateral. Usar o transporte não fecha o painel. Fixar mantém aberto e reserva espaço próprio quando couber.
- **D11 · Preferências.** Memorizar larguras, expansão, fixação, modo do painel, colunas e densidade por categoria ampla, intermediária e estreita. Restaurar ao mudar de largura, inclusive entre monitores. Oferecer Restaurar layout padrão.
- **D12 · Retomada.** Abrir na Home com a sessão interrompida em pausa, restaurando ocorrência, posição, fila, histórico, volume, shuffle e repetição. Play ou Espaço retoma. Início automático configurável fica para depois.
- **D13 · Clientes.** CLI e desktop compartilham catálogo, playlists, avaliações e estatísticas, mantendo sessões independentes. Transferência explícita, inclusive para Android, fica para depois.

### Coleções e navegação

- **D14 · Favoritas.** Coleção especial com identidade própria, lateral e Home, independente da nota. Incluir ou retirar pelo ⊕ ou menu. Uma entrada por música, com data de inclusão para ordenar.
- **D15 · Duplicatas.** Em playlists comuns, confirmar antes de repetir. Em lote, oferecer somente novas, todas ou cancelar. Preservar posição e data de cada ocorrência. Política configurável fica para depois.
- **D16 · Ordenação.** Memorizar a última visão de cada playlist sem sobrescrever a ordem personalizada. Arrastar só na ordem personalizada. Cabeçalhos indicam e invertem o sentido. O seletor inclui critérios de colunas ocultas. Vale D05 para a fila.
- **D17 · Pastas.** Árvore na lateral e caminho navegável no topo. Incluir subpastas por padrão e lembrar a escolha. Consultar o índice local. Oferecer reprodução, Tocar a seguir, inclusão na fila, criação de playlist e fixação na Home.
- **D18 · Atalhos da Home.** Oito inicialmente, com Favoritas fixada e removível dos atalhos. Permitir fixar, desafixar e arrastar playlists, pastas, artistas e álbuns. Completar com coleções reproduzidas recentemente sem duplicatas. Preservar ordem ao adaptar a grade. Quantidade configurável no futuro.
- **D19 · Home.** Começar com filtros Tudo, Playlists, Álbuns, Artistas e Pastas e a grade de atalhos. Depois, apresentar nesta ordem Continue de onde parou, Ouvidos recentemente, Suas playlists, Álbuns adicionados recentemente, Mais reproduzidas, Artistas mais ouvidos e Mais bem avaliadas. Ocultar seções vazias. Cards abrem a coleção e oferecem Play no hover. Mostrar tudo abre uma página dedicada. Personalização das seções fica para depois.
- **D20 · Estatísticas.** Manter a contagem ao iniciar a faixa. Futuramente, considerar escuta qualificada quando o tempo efetivamente ouvido atingir 30 s ou metade da duração da faixa, o que ocorrer primeiro, sem contar saltos. Histórico cronológico detalhado também é futuro.

### Personalização e sistema

- **D21 · Densidade.** Padrão confortável com linhas de 48–56 pontos. Modo compacto com 32–38 pontos e miniaturas menores. Memorizar por categoria de largura.
- **D22 · Busca.** Ctrl + K pesquisa músicas, artistas, álbuns e playlists na biblioteca. Ctrl + F filtra apenas a coleção aberta, preservando o contexto de navegação.
- **D23 · Colunas.** Mostrar, ocultar, reordenar, redimensionar e restaurar padrões por tela e largura. Disponibilizar progressivamente ano, gênero, formato, bitrate, frequência de amostragem, contagem e última reprodução.
- **D24 · Seleção múltipla.** Clique substitui a seleção, Ctrl alterna itens, Shift seleciona intervalo, Ctrl + A abrange a visão inteira. Esc limpa quando não houver ação prioritária. Botão direito dentro do grupo preserva a seleção. Em lote, criar ou alimentar playlists, enfileirar, avaliar ou remover ocorrências da playlist.
- **D25 · Atualização.** Abrir o catálogo existente imediatamente. Atualizar em segundo plano ao iniciar e com F5, preservando navegação e áudio. Scan incompleto protege a raiz. Nunca executar prune automático. Monitoramento contínuo permanece na Fase 3.
- **D26 · Janela.** Minimizar normalmente. Por padrão, fechar tocando recolhe para a bandeja e mantém o áudio. Fechar pausado ou parado e Sair salvam a sessão e encerram. Reabrir ativa a janela existente. Permitir configurar e garantir saída acessível sem bandeja.
- **D27 · Identidade.** Grafite e âmbar, tipografia legível, ícones lineares, cantos discretos e capas em destaque. Transições de 140–200 ms com redução de movimento, sem animação decorativa contínua. Temas e cores configuráveis ficam para depois.

## 9. Contratos técnicos do desktop

### Interface e navegação · 2.2, 2.4 e 2.9

Despachar cada evento uma vez, com a janela ativa. Respeitar edição de texto, menus, modais, botões, sliders e navegação da lista antes de aplicar atalhos do player. ↑/↓ navegam na lista. Agrupar deltas de touchpad, limitar o seek à faixa e manter a pausa. Usar o reconhecimento de duplo clique do egui e conferir a ocorrência. Separar as áreas da linha, dos links, do Play e das estrelas para impedir ações em cascata.

Manter Home, Músicas, Artistas, Álbuns, Playlists e Pastas acessíveis pela lateral. Voltar e avançar por botões ou Alt + ←/→ restaura página, entidade, consulta, filtro, ordem, seleção e âncora de rolagem com deslocamento. Guardar referências, descartando páginas e texturas antigas. Separar o histórico de navegação do histórico do player.

**Parâmetros iniciais a validar em pontos lógicos.** Há três perfis persistidos. As subdivisões abaixo ajustam o desenho à largura útil sem gravar recolhimentos automáticos sobre escolhas manuais.

| Perfil | Largura proposta | Composição |
|---|---|---|
| Amplo | ≥ 1280 | Duas laterais e tabela completa conforme espaço. |
| Intermediário | 900–1279 | A partir de 1080, esquerda completa se couber. Abaixo, ícones. Recolher a direita antes de comprometer o centro. |
| Estreito | 480–899 | Ícones e sobreposição em 768. Abaixo de 680, gaveta se necessário. Agrupar título e artista, manter duração e distribuir transporte em duas ou três linhas. |

Separar preferências locais do desktop do catálogo compartilhado. Validar a largura mínima com escala de 150% no monitor vertical. Redimensionar acompanhando o ponteiro e solicitar repaints só durante transições, interação, atualização de dados ou progresso ativo.

O desktop guarda os três perfis no arquivo local `desktop.json`, ao lado do catálogo. O seletor de ordenação abre **Colunas e densidade** para a tela e a largura atuais. As linhas usam 50 pontos no perfil confortável e 36 no compacto. F10 ou o botão direito em Biblioteca abre as opções de restauração e redução de movimento. Shift + F10 abre as ações da seleção. Com foco nas barras de volume ou progresso, as setas ajustam o próprio controle. Os controles desenhados pelo desktop expõem nomes ao AccessKit do eframe.

### Fila e sessões · 2.3 e 2.7

O core controla a sequência pelo `PlayerController`. A interface solicita comandos e páginas da fila ativa. A 2.1 captura consulta e índice e carrega até 128 resumos por página. A 2.7.1 ordena as pendentes em SQLite com uma semente por ciclo, preserva as posições manuais e registra no histórico somente ocorrências iniciadas. A feature `functions` do rusqlite permite calcular a chave de cada ocorrência sem carregar os IDs na interface. A fila salva pela CLI não representa a fila ativa do desktop.

- Separar a origem ordenada, suas ocorrências estáveis, o cursor, as inserções manuais e o histórico real. Revalidar caminhos por ID antes de abrir. Um novo scan ou uma edição da origem não deve trocar a próxima música por uma vizinha. Descartar respostas de sessões antigas.
- Avaliar uma sequência de IDs e posições em SQLite, preparada fora da UI, com páginas limitadas de metadados. Medir início da primeira faixa, custo de preparação, escrita e memória antes de fechar a estrutura física. Para shuffle, avaliar semente por sessão e ordem de ocorrências em disco. Evitar repetir a mesma música na fronteira de ciclos quando houver alternativa.
- Exemplo de D06 com B tocando em A → B → C. Pedir X e depois Y a seguir e Z ao fim resulta em B → X → Y → C → Z. Em repetição de contexto, o ciclo seguinte começa em A. Voltar e avançar percorre o histórico sem novo sorteio.
- Revalidar ausências antes de marcar `is_missing`. Distinguir arquivo ausente, erro de acesso, raiz desconectada, falha de decoder e falha de saída. Limitar tentativas às ocorrências candidatas, inclusive com repetição.
- Botão de fila imediatamente à esquerda do volume. Alternar entre informações e fila, destacando atual, próximas manuais e contexto. Em sobreposição, devolver a área central ao fechar. O menu compartilhado da linha e do título inferior age sobre a ocorrência clicada ou grupo selecionado. Acrescentar ações de playlist, artista, álbum, pasta e avaliação conforme as etapas.
- Preservar `playback_queue` e o estado singleton legado da CLI. A migração 0008 separa a sessão, as ocorrências e o histórico do desktop. Gravar o avanço a cada 10 s durante a reprodução e copiar a fila apenas quando mudar. Confirmar a troca de sessão somente após abertura bem-sucedida e salvar fila e estado de forma consistente. Gravar em transições, periodicamente e ao sair, sem acompanhar cada repaint. Restaurar a posição salva sem emitir nova reprodução até o comando do usuário.

### Biblioteca, playlists e avaliações · 2.4 a 2.6

Estender `LibraryService` por operações tipadas, preservando funções por nome da CLI. Expor páginas, contagens e detalhes por ID de artista, álbum e playlist, álbuns e faixas de um artista, faixas por álbum, raízes e subpastas. Retornar IDs navegáveis, referências de capa e dados necessários à visão sem consultar detalhes por linha. Distinguir artista principal, artista do álbum e créditos. Apresentar discografia e participações, agrupar álbum por disco e faixa.

| Dado | Contrato planejado |
|---|---|
| Playlist | Criar vazia no + lateral ou criar com faixa em uma transação. Menu contextual e ⊕ à direita do título inferior compartilham seletor com pesquisa. Listar na lateral e editar nome e descrição por ID. |
| Ocorrência | A migração 0004 dá identidade estável a cada inclusão e mantém a posição única por playlist. A fachada expõe `playlist_tracks.added_at` existente em segundos Unix, com data e hora locais somente na playlist. Mover preserva identidade e data. |
| Capa | A migração 0006 adiciona referência opcional a `artwork`. Deduplicar por BLAKE3 em disco. Sem imagem própria, usar até quatro capas distintas da ordem personalizada, mosaico 2 × 2 quando possível, capa representativa ou ícone. Invalidar sob demanda. |
| Avaliação | Reutilizar `tracks.rating` e `Option<u8>`. Validar novas notas inteiras de 0 a 100 em passos de 10. Assim, 2,5 → 50, 3,5 → 70 e 4,5 → 90. Zero é nota explícita. Remover grava `NULL`. Editar na coluna opcional, painel e menu. Preservar valores legados. |
| Favoritas | Persistir vínculo único por faixa e data, separado de rating e das duplicatas das playlists comuns. |
| Seleção | Representar a visão selecionada com exceções e processar lotes transacionais sem carregar todas as faixas na UI. |

A migração 0007 guarda o critério e o sentido em `playlist_views`, com uma preferência independente para Favoritas. Voltar à ordem personalizada remove a preferência da playlist e preserva as posições, datas e identidades das ocorrências. O seletor à esquerda de Título inclui colunas ocultas. A tabela e a captura da fila usam os mesmos critérios de ordenação.

Ordenar no SQLite antes de paginar, com critérios permitidos e consultas parametrizadas. Desempatar por ID da faixa ou ocorrência e deixar notas ausentes por último em ambas as direções. Oferecer ordem personalizada, inclusão recente ou antiga, título, artista, álbum, duração e avaliação. Conforme o contexto, incluir ano, contagem, última reprodução, disco/faixa, inclusão na biblioteca ou relevância FTS5. No arraste, indicar destino, rolar nas bordas, aceitar Esc e atualizar o intervalo afetado em transação. Fora da ordem personalizada, oferecer retorno explícito a ela.

### Home e desempenho · 2.8 a 2.10

Consultar por seção, com limite e paginação em Mostrar tudo. Usar `last_played_at` para últimas faixas distintas, `play_count` para faixas e agregação por artista, `playlists.updated_at` para playlists, inclusão das faixas para álbuns recentes e `rating` para avaliadas. Persistir fixados e recência de coleções separadamente das estatísticas por faixa. Só mostrar continuidade com sessão interrompida válida. Na biblioteca vazia, destacar Importar pasta.

A partir da referência visual, usar filtros compactos, grade de até quatro atalhos por linha e fileiras horizontais com capa, título e informação secundária. Adaptar quantidades à área central. Carregar apenas o trecho visível e pequena margem. A 2.1 mantém 256 linhas, 96 miniaturas de 72 px e duas capas de 512 px. A 2.8.1 limita o cache intermediário a 32 imagens de 192 px e usa miniaturas além desse orçamento por quadro. São 4,5 MiB adicionais de pixels RGBA, além de cópias e recursos do driver.

Manter threads e canais padrão, virtualização e descarte de resultados obsoletos. Executar SQLite, scanner, leitura e redução de imagens fora da interface e da decodificação. O callback CPAL continua restrito ao ring buffer e atômicos, sem alocação, locks ou I/O. Toda mudança de schema exige nova migração numerada após 0003 e testes com dados existentes. Validar índices com planos de consulta e custo de escrita. Bandeja, MPRIS e SMTC pertencem ao desktop e usam os mesmos comandos do player.

## 10. Fase 3

### 3.0.1 · Identidade após exclusão

A migração 0011 mantém uma marca crescente por banco, incluindo números órfãos conhecidos. O scanner escolhe o próximo ID no próprio INSERT e o SQLite rejeita reutilização. Não há renumeração de faixas nem reconstrução do FTS. A fila da CLI continua protegida por chave estrangeira. Na sessão antiga do desktop, apenas a ocorrência de playlist ainda ligada à faixa comprova o vínculo. As demais ficam em pending_desktop e pending_history. LibraryService::pending_desktop lista até 128 referências por vez para uma nova escolha explícita sem transferir tempo nem histórico.

Ao reabrir, a fila compacta lacunas de exclusão definitiva e mantém as ausências temporárias. Se a atual foi excluída ou ficou pendente, a próxima disponível na ordem salva fica em pausa a 0:00. Sem sucessora, a fila fica parada sem atual, inclusive após salvar e reabrir. O desktop só registra reprodução ao iniciar.

### 3.0.2 · Mudanças de caminho

A partir da 0012, o hash parcial serve para triagem. Uma mudança de tamanho ou mtime invalida a referência e exige releitura dos metadados. A assinatura BLAKE3 cobre todos os bytes e o tamanho. Até 64 KiB, a própria triagem já cobre o arquivo. Para os demais, o desktop inicia após a varredura uma leitura gradual em blocos de 64 KiB com espera de 1 ms, prioridade para novos e alterados e suspensão por 250 ms quando resta menos de 25% do buffer de áudio. Um arquivo por vez, progresso persistido, interrupção entre blocos e nova tentativa em outra rodada. Na CLI, use `verify status|pause|resume|enable|disable|start`. O scan da CLI encerra sem manter um processo residente.

O scanner calcula a assinatura completa de sucessoras candidatas e confirma ao concluir a varredura apenas quando existe uma correspondência inequívoca na raiz. A leitura adicional pode aumentar o tempo de scans com muitas movimentações. Com dúvida, preserva a ausente e cadastra cada cópia. Use `reconcile ID_ANTIGO list [--after ID]` ou `reconcile ID_ANTIGO AÇÃO ID_NOVO`. As ações são independent, defer, associate, keep-old-rating e keep-new-rating. A associação manual preserva o ID antigo, soma contagens, conserva a reprodução mais recente e a inclusão mais antiga em Favoritas, reúne vínculos de playlist e filas salvas e requer escolha entre avaliações conflitantes. A operação não escreve na mídia. Uma fila ativa que continha o ID incorporado precisa ser recapturada para usar a nova associação.

### 3.0.3 · Seleção em lote

A migração 0013 identifica a versão do catálogo exibida. O cliente usa `view_revision` antes e depois da leitura e `freeze_batch` ao selecionar. O trabalhador guarda no SQLite a ordem, o ID de faixa e a ocorrência de playlist. A seleção mantém apenas o intervalo, as exceções e a referência compartilhada à captura. Até oito visões ficam disponíveis por catálogo. Em caso de expiração, filtro incompatível ou falta de prova, refazer a seleção.

A escrita revalida o conjunto na transação. Para remover da playlist, cada ocorrência precisa continuar na origem. Avaliações e Favoritas usam IDs de música. Inclusões e fila seguem a ordem original e as regras de duplicatas. As consultas de faixa inicial e de fila usam a mesma captura. Em 100 mil itens, duas inclusões com deduplicação levaram 380 ms incluindo a captura inicial de 79 ms, contra 325 ms antes. Aceita-se o custo inicial da prova para impedir a troca de alvo. O intervalo contínuo reaproveita as posições sem ordenar novamente.

### 3.0.4 · Capas

A thread de imagens chama `ensure_cover` antes de carregar a textura. A migração 0014 indexa fontes por capa. A manutenção em páginas de 128 também está disponível em `covers verify|repair|clear`. Cada cópia é conferida pelo BLAKE3. Os reparos concorrentes são serializados por grupo de hashes no processo. O desktop mantém o intervalo de 30 s entre falhas e permite nova tentativa após atualização.

Os originais de playlist são permanentes em `playlist-originals` junto ao catálogo. O reparo e a limpeza promovem as cópias legadas recuperáveis. Sem fonte confirmada, a limpeza preserva o arquivo. Gravações usam temporário no diretório de destino, sincronização e publicação atômica com tempfile. O core reutiliza image para validar JPEG, PNG e WebP com limites de 32 MiB para entrada e alocação do decodificador e 8192 pixels por eixo. O limite do Lofty também se aplica às imagens embutidas. Uma imagem incompatível pode exigir substituição manual.

### 3.0.5 · Pesquisa e paginação

O core usa unicode-normalization para decomposição canônica antes de remover marcas combinantes na comparação. Os resultados mantêm a grafia original. Ctrl+K usa FTS5 para músicas e permite alternar entre artistas, álbuns e playlists. Ctrl+F na coleção usa os termos literais separados por espaço em título, artista exibido e álbum, ou no nome de uma entidade. Apóstrofos, % e _ são literais. A fila captura o mesmo predicado e desempate.

As consultas de coleção projetam IDs e posições antes de carregar os metadados da página. A contagem reflete todos os resultados mesmo com limite zero ou fim ultrapassado. A busca em uma playlist continua linear dentro da lista. Em release, 128 linhas com filtro em 100 mil ocorrências levaram 96,8 ms na primeira página e 90,3 ms no deslocamento 99.870.

### 3.0.6 · Reprodução paginada na CLI

LibraryService::capture_queue fixa a ordem no SQLite temporário. PlayerController::load_session_queue usa páginas de até 128 resumos, revalidando o ID na transição. A reprodução por termo limita a busca a 50. ID, playlist e retomada preservam seus próprios limites. Lacunas deslocam o cursor para a próxima posição ou a última disponível sem transferir o tempo salvo. A CLI confirma a sequência e o cursor juntos após abrir arquivo e saída. A falha inicial preserva a sessão anterior. O desktop mantém tabelas próprias.

Em Linux release com 100 mil ocorrências, WAV sintético e ALSA nula, o pico mediano da CLI medido por VmHWM caiu de 41.316 para 15.216 KiB em playlist e de 41.572 para 14.944 KiB na retomada. O tempo do lançamento até a abertura caiu de 75,80 para 65,91 ms e de 70,43 para 66,15 ms, respectivamente. Cinco execuções por cenário. Abertura não mede latência física.

### 3.1.1 · Relógio e bancada

A posição conta frames completos entregues ao driver, inclusive silêncio da mídia e volume zero. O produtor e o consumidor preservam o alinhamento dos canais. PlayerController::output_metrics expõe totais acumulados de chamadas, frames entregues, chamadas com falta, frames faltantes e erros da saída. Espera inicial, pausa, limpeza e ociosidade após o fim sinalizado não geram faltas. O contador de mídia é independente do reposicionamento. A bancada injeta chamadas no mesmo consumidor CPAL com tempo controlado. A posição aproxima a escuta e não compensa a latência física.

### 3.1.2 · Conversão e fim natural

PcmConverter::new retorna Result. Para entradas multicanal use for_output com o layout informado pelo decoder. CPAL fornece contagem sem posições, portanto a saída aceita mono e estéreo. Mono duplica, estéreo para mono usa média. Na matriz estéreo, frontais valem 1 no respectivo lado, laterais e traseiros 1/√2, centro frontal 1/√2 em ambos, centro traseiro 0,5 e LFE 0,25 em ambos. Divide-se pela maior soma por lado, no mínimo 1. Posições desconhecidas retornam erro. Picos só são limitados na saída.

Taxas iguais dispensam filtro. Com taxas diferentes, o FIR de janela Blackman usa fase inteira e até 512 fases tabeladas, antecipação de 24 frames de entrada multiplicada pela razão de redução, arredondada a múltiplo de quatro, limitada a 1.024. Em 96 → 48 kHz são 48 frames de entrada (0,5 ms). A fronteira acumula a duração e arredonda ao frame mais próximo, com empate para cima. A troca de formato carrega o resto fracionário. No fim natural, finish compensa o atraso uma vez e a fila espera o último frame do ring. Stop e salto descartam a cauda. Tolerância entre blocos do mesmo formato é zero, entre mono e um canal estéreo é 1e-6. A transição contínua entre arquivos pertence à 3.2.

### 3.1.3 · Controles e falhas

Volumes não finitos são rejeitados antes da alteração. Limites de 200% no core, 150% na CLI e 100% no desktop. Ganho não finito e pico não positivo ou não finito são ignorados com diagnóstico. O core sinaliza Busy ao atingir 128 mensagens pendentes entre comandos, leitor e eventos. Os canais têm 512 vagas para acomodar respostas e cancelamento. Até oito comandos por rodada, agrupando volume ou seek absoluto consecutivo. Stop e encerramento têm caminho reservado. A gravação síncrona espera até dois segundos e valida prazo e ocorrência antes do commit. O encerramento sinaliza cancelamento e aguarda a thread por até 500 ms. Uma chamada externa travada pode sobreviver ao prazo em thread isolada, com áudio cancelado.

PlayerEvent::Error carrega categoria, sessão, ocorrência, índice, possibilidade de recuperação e mensagem. Falha inicial não substitui a sessão salva. Em fila paginada ativa, a navegação pula falhas persistentes até o limite de uma passagem. O decoder devolve controle após corrupção e limita a oito rodadas sem progresso. WAV e FLAC com duração em frames declarada distinguem truncamento de EOF. Para outros formatos o EOF pode ser indistinguível de truncamento sem erro do codec. Falha de seek ou limpeza sem confirmação em cerca de 40 ms preserva o ponto em pausa. Play tenta novamente e a tecla 0 da CLI permite reiniciar.

### 3.1.4 · Saída por sessão

A atualização do CPAL para 0.17.3 permite obter DeviceId em ALSA e WASAPI. PlayerController::output_devices lista nome, ID opaco derivado do backend, indicação de padrão e formatos compatíveis. select_output recebe um ID ou None para o padrão. output_status separa escolha e dispositivo ativo. A abertura revalida o ID e rejeita ausência ou ambiguidade. Nomes e índices de apresentação não identificam dispositivos. Nenhuma configuração de saída é gravada. Taxa nativa tem prioridade, depois a mais próxima, estéreo e F32 entre equivalentes. Também aceita mono, I16 e U16.

Use `spotibee outputs` e `spotibee play --output ID` ou `--output default`. Durante a reprodução, a tecla O permite digitar o número da lista atual e confirmar com Enter. Esc cancela, D volta ao padrão. A troca pausa o fluxo anterior e só libera áudio após reconstrução no destino. Mantém o tempo e o estado, sem repetir histórico nem estatística. Falha deixa a saída anterior em pausa. Um roteador virtual do sistema pode mudar de destino físico sem alterar o ID.

### 3.1.5 · Perda da saída

Erro do fluxo ou 750 ms sem progresso com mídia no buffer e reprodução ativa congela a posição entregue. A engine isola o fluxo antigo, cancela navegação pendente e preserva a ocorrência em pausa. Um sinal explícito vale também em pausa. A falta isolada de dados continua nos contadores. O driver não acessa a fila nem emite logs.

Para identidades confiáveis, três tentativas do mesmo ID após esperas de 1, 2 e 4 segundos. Cada abertura tem prazo de dois segundos e existe uma única abertura automática em curso por controlador. Uma chamada nativa bloqueada pode seguir na thread isolada, sem autorização para emitir áudio. Stop, encerramento e troca de sessão descartam respostas antigas. A recuperação reconstrói a saída em pausa, sem nova contagem. Requer novo Play. A CLI interativa oferece T para nova tentativa e O ou D para seleção deliberada. Sem interação, salva o ponto e retorna erro se precisar de ação.

WASAPI expõe ID do endpoint. No ALSA, apenas hw:CARD= e plughw:CARD= são elegíveis à tentativa automática. Índices e aliases virtuais como default podem mudar de destino. Sem identidade confiável, a recuperação exige escolha explícita. Os prazos são parâmetros de engenharia sujeitos a ensaios nativos.

### 3.2.1 · Previsão de avanço natural

`PlayerController::preview_next` devolve um receptor com a ocorrência prevista ou ausência de próxima. A resposta identifica sessão, revisão, origem, destino, repetição e semente prevista. Uma navegação pendente pode retornar `Busy`. A consulta compartilha a decisão do avanço real e mantém a sequência capturada. Só o avanço aplica histórico, remoção de inserções e novo ciclo. A CLI consulta no máximo uma ocorrência adicional fora da página.

### 3.2.2 · Preparação revogável

Depois de abastecer A, antecipar até quatro pacotes de B em uma única tarefa por controlador. Limites de 16.384 frames e 256 KiB de amostras f32 preparadas, além do decoder e dos anéis. A antecedência soma a reserva ao quádruplo do tempo de abertura anterior, limitado a 1–10 s. Duração desconhecida permite antecipação imediata. A consulta final confere a ocorrência completa. Tamanho, mtime, hash das extremidades e, em Unix, identidade e ctime protegem a janela de leitura. Este controle não estabelece equivalência de conteúdo para movimentações de catálogo.

Uma tarefa bloqueada conserva sua vaga até retornar. Troca de sessão ou saída, edição, salto e parada descartam resultados antigos. Uma falha antecipada fica privada até resolução normal. Cada stream dispõe de dois anéis fixos rtrb. No callback, cancelamento e reserva disputam o mesmo estado atômico. O primeiro trecho dependente pode anteceder o marco de B por causa do filtro. A entrega contínua pelo controlador e a confirmação pelos clientes seguem nas duas entregas seguintes.

### 3.2.3 · Fronteiras de áudio

Na chegada ao EOF, conservar a saída e preparar o anel alternativo. O callback pode consumir os dois lados na mesma chamada. O conversor preserva fase e histórico com formatos iguais, usa a duração acumulada na troca de formato e conserva um estado revogável até a reserva. O relógio passa a contar B somente após a cauda de A. Atrasos reais resultam em silêncio mensurado e mantêm a última posição entregue. O fim normal drena o áudio. Em indisponibilidade de preparação, usar a resolução de fila convencional.

O decoder delega os recortes indicados de MP3 e Vorbis ao Symphonia 0.5.5. Para AAC ADTS e M4A sem recorte seguro, mantém o PCM disponível, inclusive eventual preenchimento. A continuidade não implica retirada de silêncio gravado. O custo de preparar apenas uma candidata pode aparecer em sequências de trechos menores que uma chamada.

### 3.2.4 · Inícios, contagem e encerramento

`TrackChanged` contém `PlaybackStart` com sessão, índice, ocorrência quando disponível e número de execução no controlador. O primeiro frame de mídia entregue confirma inclusive silêncio e volume zero. O leitor da fila desktop grava histórico e contagem em ordem, separado da renderização. A CLI grava pelo cliente e ambos usam `StartCursor` com memória constante. Repetir conta novamente, pausar e retomar preserva a execução. Eventos atrasados não comandam a navegação. Uma falha de persistência é sinalizada. Não há garantia de recuperação de eventos após término abrupto.

`freeze_at_exit` congela a entrega antes de obter a posição. A migração 0015 registra a espera por uma próxima ocorrência por cliente, vinculada à identidade anterior. Uma retomada explícita resolve o avanço pendente. O desktop reabre em pausa e verifica índice e ocorrência ao salvar. Inserções após a reserva de uma sucessora adjacente conservam a ordem B → C mesmo se o filtro ainda entregar a cauda de A. A janela recolhida à bandeja continua com o player ativo.

### 3.3.1 · Escolha de ReplayGain

`LibraryService::replay_gain` consulta só os quatro campos da faixa pelo ID. Desligado é o padrão e dispensa consulta. Faixa só aceita ganho individual. Álbum prioriza o ganho comum, inclusive zero, e tenta a faixa quando necessário. A escolha distingue dados ausentes, inválidos e consulta indisponível. Sem ganho, um pico isolado não inicia a correção.

Aceitar valores finitos e sufixo dB opcional, uma vez e sem diferenciar caixa. O fator linear precisa permanecer positivo e finito em f32. O pico deve ser positivo, finito e ter recíproco diferente de zero em f32. Preservar valores acima de 1. Nenhuma análise em massa ou escrita no arquivo.

### 3.3.2 · Ganho no produtor

`PlayerController::set_replay_gain` seleciona o modo. A consulta da ocorrência é feita no leitor do catálogo ou da fila da CLI. Sem fonte de dados ou se a consulta da faixa atual não responder em 30 ms, o ganho fica neutro. A previsão de B é revalidada antes de entrar no anel. O modo desligado evita a consulta e preserva as amostras. A correção usa `min(10^(dB/20), 1/pico)` depois da conversão de taxa e canais. Na falta de pico não amplifica. Para pico individual maior que o do álbum, respeita o teto mais restritivo.

Mudanças manuais partem do fator corrente em 10 ms de áudio novo e respeitam imediatamente o novo teto. O anel existente continua tocando. A passagem natural aplica o ganho de cada ocorrência a partir do seu primeiro frame, inclusive quando o filtro usa antecipação. O teto declarado não protege de picos de conversão ou de aumentos posteriores no EQ e no volume mestre.

### 3.3.3 · Preferências e diagnóstico de ReplayGain

A migração 0016 separa os modos da CLI e do desktop da sessão de reprodução. Na primeira abertura e diante de valor desconhecido, usar Desligado. Comunicar configuração inválida e falhas de gravação. A CLI oferece `replaygain [off|track|album] [--track ID]` para configurar e prever o efeito e a tecla `g` durante a reprodução. No desktop, usar o submenu ReplayGain em F10.

`PlayerController::replay_gain` informa a escolha, a origem, o teto, o alvo e o fator entregue de acordo com os frames consumidos. Antes da entrega, indica espera de áudio. Volume mestre e dados de origem permanecem independentes. O comando `info` mantém os metadados separados da previsão.

### 3.4.1 · Filtros e margem de ganho

`EqCurve` aceita valores finitos de −12 a +12 dB para pré-ganho e centros de 31, 62, 125, 250, 500, 1000, 2000, 4000, 8000 e 16000 Hz. `PlayerController::with_equalizer` inicia com uma curva. O padrão continua desligado. O produtor aplica pré-ganho e biquads de pico com Q √2, depois do ReplayGain e antes do buffer de saída. A memória é independente por canal. A passagem natural usa uma cópia especulativa do filtro. O caminho neutro preserva os bits do PCM.

Os filtros mantêm estados e coeficientes em f64 e verificam estabilidade pelo critério de Jury. Suspender centros em Nyquist ou acima dele e bandas instáveis. Em falha aritmética, desarmar o filtro e informar o erro. `Equalizer::margin` estima reforço nos centros e em malha logarítmica com refinamento local. Sugere atenuação em dB inteiros até 12 e informa eventual excesso, sem alterar a curva ou garantir ausência de saturação.

### 3.4.2 · EQ durante a reprodução

`PlayerController::set_equalizer` recebe a configuração inteira. Uma alteração entra no primeiro trecho editável, sem limpar o anel. O produtor aquece o segundo conjunto com os últimos 20 ms de entrada após ReplayGain, limitados a 65536 amostras em frames completos. Mistura as saídas com pesos lineares complementares em 20 ms e guarda só o próximo alvo mais recente. O relógio de `equalizer()` distingue configuração solicitada, ativa, em transição e frames enfileirados antes da troca.

A pausa congela o avanço. Na preparação de outra ocorrência os filtros e o histórico avançam em cópia e só substituem o estado corrente na confirmação. Salto, navegação descontínua, reabertura de saída e parada descartam a memória anterior. Nunca prolongar a faixa para completar a rampa.

### 3.4.3 · Presets e saturação

A migração 0017 guarda presets compartilhados com ID estável, revisão e formato 1 (pré-ganho e dez decimais por frequência crescente). Cada cliente mantém a própria cópia da curva e o estado ligado. Renomear acompanha o ID, salvar uma edição ou excluir em outro cliente mantém a cópia como personalizada. Escritas em formato desconhecido e edições obsoletas são recusadas. Plano é imutável. Desligar conserva a curva.

Na CLI, `eq set 62 3` e `eq set pre -4` ajustam a curva. `eq create "Fone de casa"` cria uma cópia. `eq list` mostra ID e revisão usados por `select`, `duplicate`, `rename`, `save` e `delete`. Usar `eq flat`, `eq on`, `eq off`, `eq status --rate 32000` e, no player interativo, `e` para recarregar. Desktop F10 → Equalizador permite aplicar presets, atualizar, ligar, desligar e restaurar Plano.

A estimativa de risco assume entrada de pico unitário após ReplayGain. `OutputMetrics::clipped_samples` conta por controlador as amostras efetivamente limitadas após o volume, inclusive em modo neutro. O callback acumula localmente e publica por incremento atômico se houver ultrapassagens.

### 3.5.1 · Documento de playlist inteligente

`SmartRule::parse` aceita JSON de até 64 KiB, versão 1, máximo de 64 condições, cinco níveis de grupos e 256 caracteres por texto. O predicado de `LibraryService::matches_smart` testa uma faixa disponível por ID. Só literais dos enums formam SQL. Todos os valores são vinculados.

```json
{"version":1,"rule":{"all":[{"favorite":true},{"text":["genre",{"eq":"Rock"}]},{"any":["never_played",{"time":["last_played",{"older_days":90}]}]}]},"order":"last_played","never_first":true,"limit":50}
```

- Usar `all`, `any`, `not`, `"available"`, `"unrated"`, `"never_played"` e `{"favorite":false}`. Uma ausência continua desconhecida sob negação. Grupos vazios são inválidos.
- `text` admite title, artist, album_artist, album, genre, comment, mood, label, grouping, isrc e initial_key. Operadores eq, contains, starts_with, present e absent. Comparações literais ignoram caixa e acentos. Incluir participações, excluir compositores sem crédito de intérprete.
- `number` admite year, duration_ms, rating em estrelas, plays e bpm. Usar eq, lt, le, gt, ge ou between com dois limites inclusivos. BPM aceita decimais positivos com ponto ou inteiros positivos. Comparar nota na escala original sem arredondar dados legados.
- `time` usa last_played ou added com before e since em segundos Unix ou last_days e older_days em períodos de 24 h. A ordem padrão é title crescente. Também aceitar artist, album, year, duration_ms, rating, plays, last_played ou added. Opções descending, never_first somente em last_played e limit inteiro positivo.

### 3.5.2 · Avaliação e paginação

`evaluate_smart` fixa a revisão do catálogo e um instante Unix em segundos. Uma captura temporária de IDs por conexão, substituída na próxima avaliação, sem manter transação entre páginas. `smart_page` recusa uma captura substituída ou desatualizada e devolve até 512 itens. A migração 0018 inclui mudanças de tags, créditos e gêneros na revisão.

Filtrar disponíveis, avaliar condições, ordenar com desempate por ID crescente e nulos no final (exceto never_first), limitar a coleção e só então filtrar, reordenar e paginar a visão. Para N dias, usar o intervalo fechado até agora, sem incluir datas futuras. Mais de N dias exige data anterior ao corte. `SmartEvaluation::expired` indica quando reavaliar, inclusive após retrocesso do relógio. As páginas de uma mesma captura usam o instante original.

### 3.5.3 · Edição e cópia comum

A migração 0019 atribui uma revisão monotônica a cada definição em playlists, inclusive quando o ID é reutilizado. A fachada exige ID e revisão para editar a regra, renomear, duplicar, congelar ou excluir. O histórico de revisões não permite que uma edição desatualizada sobrescreva a atual. Definições incompatíveis ou com membros legados conflitantes ficam preservadas e indisponíveis. Inclusão, arraste e remoção manuais são recusados também em lote.

Na CLI, `smart preview regra.json` mostra total e página sem salvar. Usar `smart create Nome regra.json` e `smart show ID`. Os comandos `edit`, `rename`, `duplicate`, `freeze` e `delete` recebem ID e revisão antes do arquivo ou nome quando aplicável. A cópia comum recebe ocorrências próprias na ordem integral da regra, com data da cópia e sem filtro temporário. Em caso de falha toda a cópia é revertida.

### 3.5.4 · Coleção dinâmica e fila capturada

A coleção aberta reutiliza uma avaliação por conexão até mudança de revisão ou vencimento. No desktop a verificação acontece pelo leitor a cada segundo. O filtro local e a ordenação valem para a página e a captura. O mosaico global prioriza a capa personalizada ou até quatro imagens distintas na ordem original. A listagem identifica regras sem avaliar todas para exibir totais. Consulte por ID para o total atual.

Play captura as identidades da sequência no SQLite. A CLI usa a playlist inteira, inclusive acima de 50. Uma abertura inicial inválida da regra conserva a sessão anterior. O desktop valida em leitor separado com fila limitada e ignora respostas superadas. Contagens, Favoritas, exclusão e edição da regra atualizam a coleção sem reordenar a fila. Ações sobre seleção desatualizada são recusadas.

### 3.6.1 · Observador por raiz

A migração 0020 guarda apenas adesões explícitas pelo ID da raiz. F10 → Monitorar pastas mostra a preferência e o registro efetivo. O desktop mantém uma assinatura recursiva por raiz habilitada, sem seguir links, inclusive na bandeja. Registra antes da atualização inicial. F5 permite tentar outra vez após indisponibilidade. A CLI não ativa o observador. O cadastro sob transação imediata rejeita sobreposição por componentes. Conflitos herdados suspendem observação e varreduras conflitantes, inclusive prune, sem mudar a propriedade dos arquivos.

notify 8.2.2 usa eventos nativos sem sondagem da árvore no Linux e Windows. Manter notify-types 2.2.0 no lock para Rust 1.89. Os sinais de mudança ficam pendentes para o agrupamento e a reconciliação da 3.6.2–3.

### 3.6.2 · Rajadas e estabilidade

Cada raiz aguarda 750 ms de silêncio ou até 5 s de atividade contínua. O produtor usa tentativa de acesso sem esperar pelo scanner. Na contenção, perda ou excesso de 1.024 caminhos distintos por raiz ou 4.096 globais, o detalhe cede lugar à revisão integral. Perda sem origem vale para todas as assinaturas. Acessos e arquivos próprios ficam fora. As três novas tentativas esperam 1, 2 e 4 segundos sem progresso. Nova atividade reinicia a sequência.

A atualização automática observa tamanho e modificação em tabela temporária, espera pelo menos 750 ms uma vez por raiz com itens a validar e verifica novamente. Valida o primeiro pacote de áudio, comprimento declarado de RIFF e imagens externas. Instabilidade suspende ausências. Uma cópia pausada com prefixo decodificável e sem tamanho confiável ainda pode parecer completa. A integração do agendamento com o desktop é da 3.6.3.

### 3.6.3 · Reconciliação por raiz

A migração 0021 associa uma identidade ao diretório. Unix usa dispositivo, inode e criação quando disponível. Windows usa serial do volume e índice de arquivo pela API segura de winapi-util, já presente no lock. O scanner confere antes de ler, por lote e antes de confirmar ausências. Caminho igual em outra origem suspende a operação, inclusive prune. Uma raiz antes populada sem faixas requer nova leitura após 750 ms. Para legado populado, procura uma assinatura completa coincidente em até 32 candidatas. Se faltar prova, confira a montagem e use `spotibee confirm-root CAMINHO` apenas para associar explicitamente o diretório atual. O comando não varre nem exclui.

O desktop executa uma passagem integral incremental por vez, sem prune. Abertura e F5 cobrem todas as raízes, eventos vencidos se alternam e F5 pendente tem prioridade. Uma trava ocupada adia nova tentativa por dois segundos. Mudança durante a passagem ou saída real interrompe o trabalho automático em ponto seguro. Lotes confirmados persistem, o lote em curso é revertido e a última verificação completa fica intacta. A importação manual conserva o fechamento próprio. F5 ou nova abertura refaz o registro ao reconectar a unidade.

### 3.6.4 · Comunicação com o desktop

A atividade por raiz expõe preferência, registro, execução, pendência, indisponibilidade, eventos e último resultado com revisão. Os totais parciais incluem somente lotes já confirmados. A janela recebe no máximo uma mensagem de progresso pendente a cada 100 ms e o resultado final por passagem. Quando uma tentativa recupera a origem habilitada, o desktop refaz as assinaturas antes de uma passagem de cobertura.

A migração 0022 inclui mudanças de capa, raízes e playlists comuns na revisão. O desktop confere a revisão ao receber foco, consultar páginas e concluir a atualização. A navegação é mantida. Ao invalidar a página, a seleção só é reconstruída se todos os pares faixa e ocorrência estiverem comprovados na página recarregada. A nova seleção precisa de nova captura antes de agir. Uma revisão idêntica evita recarregar a tela. A fila capturada e a faixa atual continuam independentes das atualizações do catálogo.

### 3.7.1 · Dados e recuperação

CLI e desktop verificam o histórico antes de ativar WAL ou migrar. A sequência deve ser um prefixo contínuo das 22 versões, com os marcadores de schema correspondentes. Versão futura, histórico ausente em base populada ou incoerência impedem a abertura. O desktop verifica a compatibilidade antes da trava de instância. Preferências sem versão são legadas do formato 1. Um formato desconhecido ou ilegível conserva o arquivo, usa padrões na janela e impede gravação sobre o conteúdo. A publicação usa temporário exclusivo no mesmo diretório, sincronização e substituição atômica via tempfile.

A matriz cobre criação, v1, v3, v10, interrupção da 11 à 22 e duas conexões. Exigir integridade SQLite e chaves estrangeiras sem órfãos. Para restauração em ensaio, usar cópia consistente do SQLite com as transações do WAL e preservar originais de capas e configurações. Os caminhos de cache persistidos são absolutos. A prova de recuperação conserva a localização original para recompor o cache. Nenhum recurso de backup foi incluído.

### 3.7.2 · Estabilidade e custo

A [bancada Linux](pocs/estabilidade/README.md) reproduz os perfis da base, candidata desligada, ReplayGain, EQ, monitoramento e integração. Executar cinco vezes por cenário curto em release. Registrar separadamente período e taxa de saída, CPU por núcleo, memória residente, pico, descritores, threads, leituras, arquivos temporários, latências, p95 e tamanho da amostra. Investigar desvios acima de 10% com recursos desligados. A saída ALSA virtual usa um leitor externo temporizado e verifica finitude. O custo de CPAL e do plugin ALSA permanece no processo medido.

A rodada integrada exige pelo menos 3.600 segundos contínuos, oito sinais em seis formatos, shuffle com semente 372, fila e consultas de 100 mil entradas, lotes, monitoramento de 10 mil caminhos, verificação de conteúdo, ganho e EQ ao vivo. O piloto de 90 segundos serve para diagnóstico. Conferir inícios efetivos por faixa, ordem FIFO, ausência de faltas inesperadas, integridade SQL e posição após reabrir. Testar erros propositais e disputas no último frame em separado. A seleção vencida de uma playlist inteligente recusa alterações, enquanto a fila já capturada mantém a ordem original.

A saída virtual, os links físicos e a compilação cruzada têm alcance limitado. O aceite da 3.7.3 exige a candidata identificada nos dois sistemas, dispositivos reais, integrações de sistema, monitoramento e nova escuta das transições, saltos, ReplayGain, presets e reconexão.

### 3.7.3 · Compatibilidade e aceite humano

Ao abrir a faixa em uma saída nova, o produtor pode preparar áudio antes do primeiro callback. O anel recém-criado está vazio. Esperar a confirmação de limpeza nesse ponto causava pausa indevida quando o dispositivo demorava a despertar. Manter a limpeza ao reutilizar a saída e nos saltos. A confirmação do início continua dependendo do primeiro frame de mídia entregue, inclusive com volume zero. Uma falha ao reaproveitar a saída deve preservar o ponto para nova tentativa.

Em cada plataforma, registrar revisão e patch local, hashes dos binários, sistema, driver, dispositivo, taxa, canais, bloco, volume, escala e resultados por cenário. Separar testes com saída simulada, análise de PCM, execução em hardware com volume zero e relato humano. Verificar também sessão pausada, contagem de ocorrências, MPRIS ou SMTC, teclas de mídia, bandeja, retorno da janela e da raiz monitorada, cópia parcial, Unicode e volume removível autorizado.

A candidata em validação no Linux passou pelo teste de regressão com primeiro callback tardio. Os ensaios digitais e a compilação cruzada Windows são complementares. A homologação permanece aberta até a conferência de hardware, escuta e execução nativa nos dois sistemas. Uma alteração no comportamento integrado exige repetir a carga da 3.7.2 na nova candidata, preservando o registro anterior.

## Interface desktop do SpotBee · implementação em validação

O nome de apresentação é SpotBee. Os nomes de crates, comandos, diretórios de dados, sessão, IPC e serviços de mídia permanecem compatíveis. A marca e as oito ilustrações têm autorização para uso no produto. A distribuição deve acompanhar a licença da Inter em [assets](crates/spotibee-desktop/assets/README.md).

- **Início.** Até oito atalhos distintos com prioridade aos fixados. Na mínima, quatro e Mostrar tudo. Músicas começa na coleção. A barra de reprodução acompanha a sessão do desktop. F11 alterna a tela cheia da janela. Esc dispensa camadas internas antes de sair.
- **Navegação.** A estrela Favoritos abre a coleção Favoritas. Pastas navega na biblioteca e Importar pasta inicia a escolha de uma raiz. Em janelas baixas, os dois controles dividem uma linha. A criação de playlist permanece no menu F10 mesmo quando o trilho não comporta o botão de criação.
- **Fila.** A linha secundária identifica a ocorrência atual e as inserções manuais. Para o restante da sequência, mostra o artista. O controle de ações informa a origem e o artista ao leitor de tela e na dica do ponteiro.
- **Inspeção.** Selecionar uma linha não troca a reprodução. Ver detalhes ou Alt + Enter mantém o alvo pelo ID da faixa. Avaliar no painel usa esse alvo. Voltar à reprodução encerra a inspeção. O identificador da ocorrência continua sendo necessário para operações na fila e nas playlists.
- **Consulta.** Gêneros e formatos aceitam várias opções com união dentro do mesmo campo e interseção entre campos. Ano inicial e final são inclusivos. Avaliação ausente difere de zero. Filtros pertencem à visão e participam da contagem, paginação e captura. Lista, Compacta e Grade compartilham a seleção. Filtros e visualização reúne os modos e Personalizar colunas. Restaurar colunas preserva o modo.
- **Playlists.** A criação manual grava nome, descrição, referência de capa e eventual primeira faixa na mesma transação. A imagem fica no cache de disco. Quatro capas distintas permitem um mosaico. O lápis abre a escolha de arquivo e o ícone de imagem abre Ilustrações do SpotBee. Uma escolha explícita de arquivo ou ilustração substitui a capa automática. As inteligentes usam o documento v1 validado pelo core, prévia paginada e ações por revisão.
- **Configuração.** F10 dá acesso aos controles de pastas, monitoramento e áudio. A janela de áudio reúne saída, ReplayGain, pré-ganho, dez bandas e presets. A edição usa as fachadas existentes e preserva a separação entre desktop e CLI. O estado das novas telas não altera o aceite da candidata RC2.
- **Teclado.** Ao entrar num submenu de filtros, o foco acompanha a camada aberta. Voltar ou Esc restaura o foco ao comando de origem. Os separadores dos painéis têm nomes acessíveis e aceitam setas em passos de oito unidades, respeitando os limites da janela.
- **Prévia de edição.** Restaurar mosaico consulta as capas automaticamente em segundo plano. Cancelar mantém a arte gravada. Respostas de um diálogo anterior não substituem o rascunho atual. As páginas de até 16 faixas da prévia inteligente compartilham a mesma avaliação. Uma mudança de regra invalida a prévia. Criar cópia comum usa a versão salva da regra.

### Apresentação da reprodução e capas

- A capa da faixa abre uma ampliação independente da seleção e da inspeção. A capa da barra inferior abre a reprodução na janela. O ícone de tela cheia do transporte entra diretamente na reprodução imersiva. F11 alterna a tela cheia da janela atual. Esc dispensa o volume antes de voltar. Desafixar restaura a apresentação anterior.
- O miniplayer solicita 340 × 406 pontos, sem decoração, acima das demais janelas. É a mesma janela e a mesma sessão. A biblioteca mantém o mínimo de 480 × 480. O gerenciador de janelas controla a aplicação de posição e prioridade.
- O desktop solicita ao core 395 picos calculados em blocos por faixa, fora do callback. O desenho agrega os picos em 55 ou 79 barras e usa o progresso da sessão. A análise é cancelável e não depende de SQLite. Falha de decodificação mantém o transporte disponível.
- A lateral alterna lista e capas por perfil de largura. Usa páginas independentes do seletor de destinos e carrega capas visíveis por ID. Artistas exibem prévia de até quatro álbuns após as músicas e mantêm o acesso à discografia completa. Na janela média baixa, oito atalhos do Início podem ocupar quatro colunas.
