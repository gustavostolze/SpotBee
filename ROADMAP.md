# Spotibee — Roadmap e Documento Âncora do Projeto

> **Propósito deste documento:** servir como **âncora de contexto e backup de decisões** para que o projeto possa ser retomado a qualquer momento — inclusive em um novo chat — sem perda de alinhamento arquitetural, de escopo ou de estado do ambiente.
>
> **Leitura recomendada ao retomar em outro chat:**
> 1. `ROADMAP.md` (este arquivo — visão geral, decisões, checkpoint atual e próximos passos)
> 2. `SPEC.md` (arquitetura do workspace, crates, pipeline PCM, schema SQLite e CLI)
> 3. `AGENTS.md` (regras obrigatórias de engenharia, performance, real-time audio e testes)

---

## 1. Contexto e Objetivo do Projeto

O **Spotibee** é um **reprodutor de músicas local, nativo, multiplataforma e ultraleve**, inspirado no **MusicBee**, criado com foco absoluto em **baixo consumo de RAM e CPU** — mesmo em bibliotecas grandes (dezenas de milhares de faixas).

- **Perfil do projeto:** primeiro software nativo multiplataforma do autor (desenvolvedor Full Stack Web/APIs com hobby em eletrônica/Arduino), unindo Rust + conceitos de sistemas multimídia multiplataforma.
- **Alvos finais:** Linux, Windows e Android.
- **Arquitetura de duas frentes:**
  1. **Core compartilhado em Rust (`spotibee-core`):** indexação incremental da biblioteca local, leitura de metadados/tags, cache deduplicado de capas, persistência em SQLite, gestão de fila/playlists e engine de áudio PCM.
  2. **Camadas de UI adaptadas ao SO:**
     - **Fase 1 (CLI):** binário leve no terminal (`spotibee-cli`).
     - **Fase 2 (Desktop — Linux/Windows):** UI nativa 100% em Rust (sem Electron).
     - **Fase 4 (Android):** ponte FFI para o core nativo respeitando serviço em segundo plano, `MediaSession`, controles de mídia e `AudioFocus`.

### Em que nos inspiramos no MusicBee

- **Metadados ricos:** separação entre `Artist` e `Album Artist`, múltiplos artistas com papéis (`artist`, `album_artist`, `composer`, `featuring`), múltiplos gêneros (N:N), múltiplos discos (`disc_number`/`disc_total`), campos de ordenação (`sort_title`/`sort_name`), `rating` (`0..100`, compatível com meias estrelas), `play_count`, `last_played_at` e tags livres (`track_extra_tags`).
- **Biblioteca local rápida e escalável:** scanner incremental rápido, busca instantânea (`FTS5`), capas fora do banco (cache em disco deduplicado por hash com suporte a capa embutida e `cover.jpg`/`folder.jpg`).
- **Playlists sem duplicação de arquivos:** uma mesma música pode pertencer a várias playlists (ou repetir na mesma playlist) sem duplicar o arquivo físico nem o registro em `tracks`; mover/renomear arquivos preserva `track_id`, estatísticas e playlists via hash parcial.
- **Recursos audiófilos planejados (Fase 3):** gapless playback, ReplayGain (colunas já reservadas no schema da Fase 1), EQ/DSP e Smart Playlists.
- **UI Desktop (Fase 2):** inspirada no MusicBee em **ergonomia e densidade de informação** (navegação, tabela/lista de faixas, fila, capa, atalhos e bandeja), porém com **visual mais limpo e moderno** (evitando a estética clássica de Windows do MusicBee padrão).

---

## 2. Decisões Arquiteturais Fechadas

Todas as decisões abaixo foram alinhadas e validadas antes do início da codificação:

| Tema | Decisão | Justificativa |
| --- | --- | --- |
| **Nome do projeto / binário** | `spotibee` (`spotibee-core`, `spotibee-cli`, `spotibee-desktop` e futuro `spotibee-android`) | Nome curto e consistente para workspace, pacotes e comando de terminal. |
| **Engine de áudio (Fase 1)** | `symphonia` + `rtrb` + `cpal` direto (sem `rodio`) | Pipeline PCM próprio em Rust; mais controle desde o início e base pronta para gapless, ReplayGain, EQ e Android sem reescrever a engine na Fase 3. |
| **Formatos de áudio (Fase 1)** | Codecs **100% Rust**: `MP3`, `FLAC`, `OGG Vorbis`, `WAV`, `M4A/AAC` | Zero dependências C de codec; builds simples e portáteis entre Linux, Windows e Android. |
| **Schema SQLite** | Relacional estilo MusicBee desde a Fase 1 (`rusqlite` com `bundled` + `FTS5`) | Evita migrações estruturais dolorosas depois; já suporta multi-artista, multi-gênero, `album_artist`, múltiplos discos, playlists, fila, estado persistente e colunas de ReplayGain. |
| **Cache de capas** | Em disco, deduplicado por hash `blake3` (nunca `BLOB` no SQLite) | Mantém o banco leve na RAM e evita armazenar a mesma capa várias vezes por álbum. |
| **Scanner incremental** | `walkdir` + fast-path `(file_size, mtime_ns)` + `content_hash` (BLAKE3 parcial: 64 KB início + 64 KB fim + tamanho) + `scan_generation` | Re-scans quase instantâneos, baixo uso de memória, commits em lote e preservação de histórico/playlists ao mover ou renomear arquivos. |
| **CLI da Fase 1** | Subcomandos diretos (`scan`, `list`, `search`, `info`, `play`) + controles de teclado leves via `crossterm` | Validação rápida fim a fim sem o peso de uma TUI completa (`ratatui`) nem complexidade de daemon. |
| **UI Desktop (Fase 2)** | Nativa **100% em Rust** com `egui` e `eframe` | Menor uso de CPU na rolagem e de memória residente no teste Linux frente ao Slint. O core permanece 100% agnóstico por trás de `LibraryService` e `PlayerController`. |
| **Runtime / Concorrência** | `std::thread` + canais padrão + ring buffer lock-free `rtrb` (**sem `tokio` no core**) | Binário menor, menor consumo de RAM e arquitetura direta para I/O local + áudio real-time. |
| **Padrões de engenharia** | Clean Architecture, Clean Code e regras do `AGENTS.md` | Isolamento estrito core/UI, zero alocação/lock/I/O no callback do `cpal`, zero `unwrap`/`expect` em produção, `thiserror` no core, `anyhow` nos binários, `tracing`, Conventional Commits em PT-BR. |

> **Nota sobre skills:** foi mencionado o uso opcional de skills de *Clean Architecture*, *Clean Code* e *Ponytail*, mas nenhuma dessas skills estava instalada localmente (`~/.agents/skills`, `~/.codex/skills`) ou no marketplace. Os princípios de Clean Architecture (separação clara entre domínio, casos de uso/serviços, portas/interfaces e adaptadores de infraestrutura) e Clean Code devem ser aplicados diretamente em toda a implementação e revisão.

---

## 3. Checkpoint Atual (Estado do Repositório e Ambiente)

**Data da âncora:** `2026-12-29`
**Marco atual** — 31 de 32 entregas da Fase 3 validadas em Linux. A **3.7.3** permanece em validação. A **2.10.5** tem homologação Windows separada. As [27 decisões do desktop](SPEC.md#8-decisões-do-desktop) continuam vigentes.

### Estrutura implementada em `/home/stolze/projects/music-software`

- `SPEC.md`, `AGENTS.md`, `ROADMAP.md`, `Cargo.toml`, `.gitignore`.
- `crates/spotibee-core/` — fachada `LibraryService` e `PlayerController`, erros tipados (`thiserror`), `config`, `model`, `db` (SQLite `bundled` + `FTS5` + migrações `0001_initial.sql`, `0002_artwork_source.sql` e `0003_library_title.sql`), `metadata` (`lofty` + cache de capas deduplicado por `blake3`), `scanner` (incremental `walkdir` + `mtime`/`size`/hash parcial + detecção de movimentação), `queue` e `audio` (`symphonia` + `PcmConverter` + `rtrb` + `cpal`).
- `crates/spotibee-cli/` — binário `spotibee` (`scan`, `list`, `search`, `info`, `play`, `playlist`) + player leve no terminal (`crossterm`).
- `crates/spotibee-desktop/` — binário `spotibee-desktop` com eframe, egui, glow, seletor de pastas, tabela virtualizada e reprodução local.

### Ambiente validado na máquina (Linux — Ubuntu 26.04.1 LTS)

- O core e a CLI continuam com Rust 1.89.0. O desktop declara Rust 1.95.0, mínimo de `eframe` e `egui` 0.38.1. Usar 1.95 ou superior para o workspace completo.
- O desktop usa OpenGL com X11 ou Wayland. Para o seletor do `rfd`, usar XDG Desktop Portal com suporte a FileChooser. O `rfd` também oferece fallback via Zenity.
- `rustc 1.101.0` (instalado via `rustup` em `~/.cargo/bin`)
- `cargo 1.101.0`
- `rustfmt 1.12.0-stable`
- `clippy 0.1.101`
- `gcc`, `pkg-config`, `git`
- `libasound2-dev` (`pkg-config --modversion alsa` → `1.2.15.3`)

> **Lembrete para shells não-interativos:** incluir `export PATH="$HOME/.cargo/bin:$PATH"` ao executar comandos `cargo`/`rustc`.

---

## 4. Roadmap Completo por Fases

### Fase 1 — Core + CLI no Desktop *(Concluída)*

**Objetivo:** construir a fundação limpa e testável do `spotibee-core` e validá-la ponta a ponta com a CLI `spotibee` (escanear pasta de músicas, ler tags/capas, persistir no SQLite, buscar e tocar `.mp3`/`.flac`/`.ogg`/`.wav`/`.m4a` diretamente do banco pelo terminal).

#### Checklist de Execução da Fase 1

- [x] **Passo 0 — Especificação, Regras e Ambiente:** `SPEC.md`, `AGENTS.md`, `ROADMAP.md`, Rust toolchain e `libasound2-dev` validados.
- [x] **Passo 1 — Bootstrap do Workspace Cargo:**
  - `.gitignore`, `Cargo.toml` raiz (`resolver = "2"`, `[workspace.dependencies]`, `[workspace.lints]` com `unsafe_code = "forbid"`, `unwrap_used`, `expect_used`).
  - Esqueletos de `crates/spotibee-core` e `crates/spotibee-cli` validados com `cargo check`.
- [x] **Passo 2 — Configuração, Erros e Camada SQLite:**
  - `error.rs` (`thiserror`), `config.rs` (`directories` para caminhos XDG/AppData) e entidades em `model/`.
  - `crates/spotibee-core/migrations/0001_initial.sql`, runner idempotente de migrações e PRAGMAs (`WAL`, `foreign_keys`, `synchronous = NORMAL`, `temp_store = MEMORY`, `busy_timeout`).
  - Testes unitários determinísticos em SQLite `:memory:`.
- [x] **Passo 3 — Metadados e Cache de Capas (`metadata/`):**
  - Integração `lofty` (múltiplos artistas/gêneros, `album_artist`, `disc_number`, ReplayGain, tags extras e propriedades técnicas) com fallback por nome de arquivo quando sem tags.
  - Extração de capa embutida ou externa (`cover.*`, `folder.*`, `front.*`) em cache de disco deduplicado por hash `blake3`.
- [x] **Passo 4 — Scanner Incremental e FTS5 (`scanner/`):**
  - Varredura lazy com `walkdir`, fast-path `(file_size, mtime_ns)`, invalidação por hash parcial, detecção segura de arquivos movidos/renomeados, commits em lote (250 itens), `is_missing` / `--prune` e sincronização `tracks_fts`.
  - Coberto por testes automatizados em diretórios temporários.
- [x] **Passo 5 — Repositórios da Biblioteca, Playlists e Fila (`db/` + `queue/`):**
  - Listagem paginada/filtrada, busca instantânea via `FTS5`, detalhes por `track_id`, playlists sem duplicar arquivos e persistência de `playback_queue`/`playback_state`.
  - Fachada pública `LibraryService` exposta em `lib.rs`.
- [x] **Passo 6 — Engine de Áudio PCM (`audio/`):**
  - Decodificador `symphonia` (`mp3`, `flac`, `ogg`, `vorbis`, `wav`, `pcm`, `isomp4`, `aac`) para `f32` interleaved com `seek`.
  - Conversor `PcmConverter` (adaptação de canais e resampling cúbico streaming, ex.: 44.1 kHz ↔ 48 kHz).
  - Ring buffer lock-free `rtrb`, thread decodificadora dedicada e saída `cpal` (zero alocação/lock/I/O no callback real-time).
  - Fachada `PlayerController` com comandos, snapshots e eventos.
- [x] **Passo 7 — CLI `spotibee` (`crates/spotibee-cli`):**
  - Subcomandos `scan`, `list`, `search`, `info`, `play` e `playlist` (`create`, `list`, `add`, `show`) com `clap` + `anyhow` + `tracing-subscriber`.
  - Controles leves no terminal durante `play` via `crossterm` (`Space`, `←/→`, `+/-`, `n/p`, `r`, `q`/`Ctrl+C`) com restauração segura via RAII.
- [x] **Passo 8 — Revisão, Testes Ponta a Ponta e Qualidade:**
  - Validado ponta a ponta nos 5 codecs (`.mp3`, `.flac`, `.ogg`, `.wav`, `.m4a`), re-scan incremental, playlists e reprodução contínua da fila direto do SQLite.
  - Aprovados com zero warnings: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` e `cargo test --workspace` (15 testes passando).

#### Estabilização da Fase 1 · 29/12/2026

- [x] **Proteger o catálogo.** Se houver erro de acesso, leitura ou extração, o scanner preserva os lotes válidos, avisa na CLI e suspende a marcação de ausentes e o `--prune` de toda a raiz. O horário da última varredura completa é preservado. Resolver os erros e repetir o scan para reconciliar exclusões reais. Uma segunda varredura simultânea da mesma raiz recebe `ScanInProgress`. O bloqueio do SO usa um arquivo `library.db.scan-<id>.lock` ao lado do banco e termina ao fechar o arquivo.
- [x] **Atualizar metadados.** Ao mover, o scanner relê tags e capa e mantém ID, histórico e playlists. O nome novo vira título apenas na ausência de título explícito. A busca FTS5 separa termos com pontuação, como em `alpha-beta`.
- [x] **Sincronizar capas.** A migração 0002 registra a origem da capa. Na primeira varredura após atualizar, as faixas com capa antiga passam por uma releitura para identificar a origem. As seguintes detectam adição, troca e remoção de imagem externa sem reabrir o áudio inalterado. Capas embutidas têm prioridade.
- [x] **Estabilizar reprodução.** A conversão de 192 para 32 kHz mantém a fase em blocos curtos sem descartar além das amostras disponíveis. `PlayerController::try_recv_event` agora retorna `Result<Option<PlayerEvent>>` e distingue fila vazia de desconexão da thread.
- [x] **Preservar a sessão.** A CLI confirma fila e estado juntos após o primeiro `TrackChanged`. Uma falha inicial de arquivo ou saída mantém a sessão anterior. A inclusão em playlist também é transacional. A retomada considera lacunas nas posições após remoções.
- [x] **Paginar consultas.** `LibraryService::get_playlist_page` e `load_queue_page` aceitam limite e deslocamento. `playlist show <nome> [--limit N] [--offset N]` imprime em lotes de até 250 faixas. A fila ativa da engine ainda mantém os resumos em memória.
- [x] **Validar.** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` e build release aprovados. São 24 testes unitários do core e duas integrações, uma do core e uma da CLI. A atualização de um banco temporário criado com o binário anterior preservou IDs, estatísticas, playlist e fila.

**Verificação em Linux.** A CLI reproduziu amostras sintéticas em MP3, FLAC, OGG Vorbis, WAV, M4A/AAC e AAC avulso com volume zero. A transição de 32 para 192 kHz em uma saída de 32 kHz concluiu a fila. Em release, um scan de 10.000 WAVs curtos sem capas levou 0,74 s e o segundo levou 0,17 s. Os picos de RSS foram 10.464 e 9.560 KiB. Uma execução local serve como referência inicial.

**A verificar no desktop.** Medir uma biblioteca representativa com tags e capas, memória da fila ativa, CPU em reprodução e comportamento em Windows. No teste de MP3, pausa, avanço de 5 s e retomada funcionaram. O Symphonia registrou `invalid main_data_begin` durante o reposicionamento. Falta avaliar se há efeito audível.

**Critério de pronto da Fase 1:** executar `spotibee scan <pasta>`, `spotibee search <termo>` e `spotibee play <id|termo>` tocando `.mp3`/`.flac` lidos do SQLite com controles de teclado estáveis, re-scan incremental rápido e toda a suíte (`fmt`, `clippy`, `test`) verde.

---

### Fase 2 — Desktop (Linux e Windows)

**PoCs encerradas.** Usar egui com eframe no Linux e no Windows. As [provas de conceito](pocs/desktop/README.md) ficaram visualmente próximas. No Linux, egui consumiu menos CPU na rolagem e menos memória residente. Falta validar o Windows. A versão mínima de Rust foi definida por crate.

#### 2.1 — Desktop, biblioteca real e reprodução

- [x] Criar `crates/spotibee-desktop` com egui e eframe. Usar a [tela da PoC](pocs/desktop/preview/egui.png) como referência. Não depender do catálogo sintético nem do áudio silencioso.
- [x] Acessar o core apenas por `LibraryService`, `PlayerController`, modelos e eventos. Avaliar snapshots de posição e documentar necessidades de consultas de álbum e artista.
- [x] Importar uma pasta pelo seletor do sistema. Mostrar progresso e erros sem bloquear a janela. Reimportar sem duplicar faixas e recuperar a biblioteca ao reabrir o app.
- [x] Exibir tabela virtualizada com paginação, busca FTS5 e capas sob demanda pelo cache. Evitar carregar a biblioteca inteira na memória.
- [x] Tocar uma faixa real selecionada. Mostrar posição e duração, permitir pausar, retomar, ajustar volume, buscar na faixa e avançar ou voltar. Delegar **Anterior** a `PlayerController::previous`. Depois de 3 segundos reinicia a faixa e até 3 segundos volta à anterior quando disponível.

**Decisões da 2.1**

- A janela usa a mesma `AppConfig` da CLI. A abertura lê o catálogo existente. O seletor e o scanner rodam fora da interface, com progresso limitado a uma atualização a cada 100 ms após o primeiro arquivo. Uma varredura incompleta informa o total de falhas e o primeiro erro. O desktop não usa `prune`.
- `LibraryService::track_page` e `count_tracks` consultam faixas disponíveis. A migração 0003 indexa títulos com desempate por ID. A busca usa a ordem de relevância FTS5. A interface aguarda 100 ms após a digitação, descarta respostas obsoletas e mantém uma página de 256 linhas. `ScrollArea::show_rows` desenha apenas o trecho visível.
- A página inclui caminhos do cache de capas. Uma thread decodifica imagens sob demanda. O desktop retém até 96 miniaturas de 72 px e duas capas de 512 px. Arquivos ausentes ou inválidos recebem um ícone.
- `PlayerController::load_paged_queue` recebe a seleção e solicita até 128 resumos por vez nas transições. A posição vem de `snapshot()`, com atualização periódica a cada 200 ms durante a reprodução. Ao pausar, o processamento de comandos acorda a janela, inclusive após o seek. O callback CPAL permanece inalterado. O desktop registra reproduções e preserva a sessão salva pela CLI.
- O painel mostra os metadados de `get_track_detail`. O nome do artista e o álbum já vêm na linha. Para telas dedicadas serão necessárias consultas por ID de artista e álbum, contagens e páginas de faixas com ordenação por disco e número. Não há navegação por entidade nesta etapa.

**Como testar**

Na raiz do projeto, com saída de áudio e sessão gráfica disponíveis, execute o comando abaixo. Use o mesmo diretório na segunda execução. Sem `--data-dir`, a biblioteca é compartilhada com a CLI nos diretórios padrão do sistema.

```sh
cargo run --release --locked -p spotibee-desktop -- --data-dir /caminho/para/dados-de-teste
```

1. Clique em **Importar pasta** e selecione a pasta de músicas. Confira o progresso, o resumo e a contagem ao repetir a importação.
2. Role a tabela e busque parte do título ou nome de artista. Clique para selecionar e use Enter, duplo clique ou Play para tocar. **Músicas** limpa a busca.
3. Confira a capa, a duração, o volume e a pausa. Arraste a barra de tempo e retome. Teste **Anterior** antes e depois dos três segundos e **Próxima**.
4. Feche e abra novamente. A biblioteca deve estar disponível sem nova varredura.

**Verificação inicial de 29/12/2026** — Formatação, Clippy com `-D warnings`, 35 testes do workspace e build release passaram no Linux com Rust 1.101.0. Com o lockfile, 35 testes passaram em 1.95.0 e os 31 do core e da CLI em 1.89.0. Compilação cruzada do desktop para `x86_64-pc-windows-gnu` em 1.95.0 aprovada.

Em sessão X11 isolada com Xvfb e seletor GTK via portal, a primeira importação adicionou 507 arquivos temporários em WAV, MP3 e FLAC. A segunda encontrou 507 inalterados. Verificados reabertura, capa externa, busca sem acento, rolagem em 505 resultados, erro de WAV inválido, controles e transição automática de MP3 para WAV. As amostras testam a cadeia de reprodução, sem avaliação auditiva. Não há medição representativa de RAM e CPU do desktop definitivo.

**Estabilização de 29/12/2026**

- A fila paginada antecipa a página e revalida o caminho por ID em uma thread própria. Parar descarta leituras pendentes e preserva a fila. A saída CPAL é liberada ao parar ou terminar. No Xvfb, durante a reprodução de B, renomear C para D e repetir o scan pela CLI resultou na sequência A → B → D.
- O botão de reprodução mantém o primeiro resultado mesmo após rolar. Fechar durante a varredura aguarda o scanner concluir. Capas com falha voltam a ser tentadas após 30 s ou nova importação. O decoder reduz JPEG antes do recorte e limita dimensões e memória. Imagens fora dos limites ou com formato de cor incompatível usam o ícone.
- A CLI consulta resumos diretamente. Na busca alternativa, `%` e `_` são literais. Após enviar a primeira página de buscas amplas, o desktop prepara os IDs em ordem de relevância numa tabela SQLite temporária por conexão. A classificação é refeita ao mudar a consulta, após scan local ou mudança externa do banco.

Comparação em release no Linux com a versão local anterior à estabilização. A base sintética tinha 100 mil títulos correspondentes a `pista`. Os tempos de página medem `track_page` com 256 linhas, sem contagem nem desenho.

| Cenário | Antes | Depois |
| --- | ---: | ---: |
| FTS5, primeira página | 72,7 ms | 69,6 ms |
| FTS5, primeiro acesso ao deslocamento 99.000, incluindo preparação | 179,1 ms | 126,7 ms |
| FTS5, cinco leituras seguintes entre 98.000 e 99.000 | 171,9–177,8 ms | 0,29–0,61 ms |
| CLI `search pista --limit 100000`, mediana de 5 execuções com saída descartada | 0,58 s | 0,42 s |
| CLI, mediana do pico de RSS | 55.016 KiB | 51.908 KiB |
| Desktop, pico de RSS com JPEG de 4400 × 4300 em Xvfb | 235 MiB | 131 MiB |

O RSS após carregar a capa ficou próximo de 130 MiB nos dois casos. Após avançar além da última faixa, a thread de saída ALSA desapareceu. Em 10 s de repouso, o processo passou de dois ticks de CPU para zero (100 ticks/s). É uma amostra isolada, sem extrapolação para outras bibliotecas ou hardware.

Passaram formatação, Clippy, build release e 43 testes no Linux. Os 43 passaram também no Rust 1.95.0 e os 35 do core e da CLI no 1.89.0. O desktop foi recompilado para Windows x64 GNU com 1.95.0. Faltam execução nativa no Windows, escuta e medições em uso representativo.

#### Plano aprovado após a 2.1

A numeração anterior de 2.2 a 2.5 foi substituída. Atalhos e layout vêm primeiro para que as novas telas já funcionem no monitor vertical. A fila estável antecede a edição de playlists e o shuffle. A Home usa as consultas, estatísticas e sessões entregues nas etapas anteriores.

Os identificadores abaixo remetem às [decisões D01 a D27](SPEC.md#8-decisões-do-desktop). Cada caixa representa uma entrega testável. A [especificação técnica](SPEC.md#9-contratos-técnicos-do-desktop) distingue o que já existe das extensões planejadas.

| Etapa | Prioridade | Depende de | Decisões |
|---|---|---|---|
| 2.2 · Interação, atalhos e responsividade | Muito alta | 2.1 | 01–04, 09–10, 27 |
| 2.3 · Fila dinâmica e repetição | Muito alta | 2.2 | 05–07, 10 |
| 2.4 · Navegação da biblioteca | Alta | 2.2 e 2.3 | 04–05, 17, 22 |
| 2.5 · Playlists e ocorrências | Alta | 2.3 e 2.4 | 14–15, 17 |
| 2.6 · Avaliações, ordenação e reordenação | Alta | 2.3 e 2.5 | 04–05, 14, 16 |
| 2.7 · Shuffle e continuidade da sessão | Alta | 2.3 e 2.6 | 06–08, 12–13 |
| 2.8 · Home | Alta | 2.4 a 2.7 | 12, 14, 18–20, 22, 27 |
| 2.9 · Personalização e refinamento | Média | 2.2 a 2.8 | 09–11, 15–16, 21, 23–24, 27 |
| 2.10 · Integração e estabilização | Obrigatória | 2.2 a 2.9 | 12–13, 25–27 |

<details>
<summary>Índice das 27 decisões aprovadas</summary>

| Reprodução e layout | Painéis, sessões e coleções | Home, preferências e sistema |
|---|---|---|
| D01 · Seek | D10 · Painéis | D19 · Home |
| D02 · Troca de faixa | D11 · Preferências | D20 · Estatísticas |
| D03 · Roda e foco | D12 · Retomada | D21 · Densidade |
| D04 · Linhas | D13 · Clientes | D22 · Busca |
| D05 · Contexto | D14 · Favoritas | D23 · Colunas |
| D06 · Tocar a seguir | D15 · Duplicatas | D24 · Seleção múltipla |
| D07 · Repetição | D16 · Ordenação | D25 · Atualização |
| D08 · Shuffle | D17 · Pastas | D26 · Janela |
| D09 · Vertical | D18 · Atalhos da Home | D27 · Identidade |

</details>

**Verificação por entrega.** Manter os testes de regressão da 2.1 e executar `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` e `cargo test --workspace`. Validar core e CLI em Rust 1.89 e workspace em 1.95. Usar SQLite em memória e amostras isoladas para o scanner. Medir cada custo novo no momento da entrega, no mesmo ambiente e com a mesma carga da referência. Os resultados da PoC e da 2.1 têm cenários distintos.

#### 2.2 — Interação, atalhos e responsividade

- [x] **2.2.1** Integrar teclado, foco e roda do mouse aos controles existentes.
- [x] **2.2.2** Separar seleção, duplo clique, Play individual, links e indicadores de estado.
- [x] **2.2.3** Adaptar colunas, altura da barra inferior e limites da janela à área útil.
- [x] **2.2.4** Permitir abrir, recolher, redimensionar e fixar painéis com animações leves.

**Aceite.** O player não intercepta a digitação, a navegação nem a rolagem da lista. Um clique seleciona e um duplo clique válido toca uma vez. Em 768 × 1336, todos os controles continuam acessíveis.

**Riscos e testes.** Simular foco, menus, cliques rápidos em linhas distintas, mouse e touchpad. Ouvir seeks em MP3, testar pausa e limites da faixa. Medir repaints após as transições.

**2.2.1 concluída em 29/12/2026 · D01–D03**

- Espaço usa a ação do botão principal. ←/→ deslocam 5 s ou 15 s com Shift. Ctrl + ←/→ usa Anterior/Próxima e Ctrl + ↑/↓ ajusta o volume em 5 pontos percentuais. Tab e Shift + Tab mostram o foco em âmbar. A busca e os controles focados têm prioridade.
- A roda atua sobre a barra de progresso e os dois tempos ou sobre o ícone e a barra de volume. O desktop agrupa deltas de alta resolução. O core limita o seek relativo ao último milissegundo válido, evitando erro de fim de arquivo em FLAC e saltos repetidos para o último pacote.
- Passaram formatação, Clippy, 54 testes no Linux, release Linux e compilação cruzada Windows x64. No Xvfb, foram verificados foco, busca, seletor de pastas, rolagem, arraste, pausa e retomada com catálogo temporário.
- O usuário confirmou os atalhos, o Tab após o ajuste visual, os saltos em MP3, FLAC e WAV e a transição automática. O aviso `invalid main_data_begin` do Symphonia ocorreu nos mesmos cinco saltos em MP3 que na versão `92adced`, sem falha auditiva relatada. O touchpad foi simulado.

**2.2.2 concluída** — Clique seleciona, Enter e duplo clique reproduzem. Controle e links têm alvos independentes. A navegação por ID entra na 2.4.3. Eventos egui e Xvfb com 400 MP3 sintéticos confirmaram numeração, foco, pausa, busca, rolagem e uma reprodução por ativação. Formatação, Clippy e 56 testes passaram no Linux.

**2.2.3 concluída** — Mínimo de 480 × 480 pontos. Abaixo de 900 o transporte ocupa 156 pontos. Título e artista compartilham a coluna quando a tabela tem menos de 680 pontos. Inspeção Xvfb em 480 × 480, 900 × 640 e 768 × 1336, incluindo escala de 150% no vertical. Formatação, Clippy e 58 testes passaram no Linux.

**2.2.4 concluída** — Painéis com transições de 160 ms e redução de movimento no menu da lateral esquerda. Eventos egui confirmaram fim dos repaints. Xvfb validou fixação, arraste, Esc, clique externo, transporte, seek pausado e avanço em MP3 sintético. Em debug, janelas de 2 s deram 0, 44 e 0 ticks de CPU em repouso, reprodução e pausa (100 Hz, renderização por software). Formatação, Clippy e 60 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.3 — Fila dinâmica e repetição

- [x] **2.3.1** Estabilizar o contexto e paginar as ocorrências da fila ativa no core.
- [x] **2.3.2** Expor a fila ao painel direito e integrar os três modos de repetição.
- [x] **2.3.3** Abrir o menu na linha e no título inferior com Reproduzir agora, Tocar a seguir e Adicionar ao fim da fila.
- [x] **2.3.4** Permitir remoção da fila, pular arquivos ausentes e tratar erros de abertura.

**Aceite.** Inserções preservam posição e demais itens. A seguir respeita FIFO. Mudar a busca ou navegar mantém a sequência. Sem repetição, o fim libera a saída. Sem candidatas disponíveis, o player para mesmo em repetição.

**Riscos e testes.** Testar 100 mil ocorrências, mudança de página, renomeação e scan externo, ausência confirmada versus falta de permissão, parada com leitura pendente e respostas antigas.

**2.3.1 concluída** — SQLite temporário privado captura IDs em ordem, com páginas de 128 e revalidação por ID. Testes de mudança de ordem, remoção, caminho, FTS e respostas antigas. Com 100 mil faixas em release, captura de 62,87 ms, mais 0,20 ms para a página final e 2.842.624 bytes temporários. Em debug Xvfb, 323 ms do comando de clique ao início e RSS de 150.176 para 162.816 KiB incluindo áudio. Formatação, Clippy e 62 testes passaram no Linux.

**2.3.2 concluída** — Painel com janela de 128 itens e destaque da ocorrência atual. Botão junto ao volume alterna fila e informações. Xvfb confirmou as duas visões e indicadores. Testes cobrem páginas, ciclo Off/All/One e avanço manual. Formatação, Clippy e 64 testes passaram no Linux.

**2.3.3 concluída** — Linha e título inferior oferecem reprodução imediata, a seguir e fim. A primeira inserção em fila vazia aguarda Play. Conferidos no Xvfb os menus e a inserção durante reprodução. SQLite em memória validou FIFO, rollback, duplicatas e reinício do contexto sem adições manuais. Formatação, Clippy e 65 testes passaram no Linux.

**2.3.4 concluída** — Testados remoção por ID, raiz indisponível, cancelamento e esgotamento em repetição. Em Xvfb, A → E pulou B ausente, C sem permissão e D corrompido, marcando somente B. Outro scan pela CLI renomeou 3.wav para 0.wav e a fila tocou 2 → 0 após mudar a busca. O fim liberou a saída ALSA. Formatação, Clippy e 68 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.4 — Navegação da biblioteca

- [x] **2.4.1** Criar navegação com histórico, voltar e avançar, seleção e rolagem por página.
- [x] **2.4.2** Paginar artistas, detalhes, músicas e álbuns por artista.
- [x] **2.4.3** Paginar álbuns e faixas por disco e número. Ativar os links correspondentes na tabela.
- [x] **2.4.4** Navegar por pastas indexadas e separar busca global de filtro local.

**Aceite.** Voltar de um álbum restaura filtro, ordem, seleção e posição do artista. Links nunca disparam reprodução. Alternar subpastas muda a visão sem novo scan.

**Riscos e testes.** Cobrir coletâneas, nomes iguais, tags ausentes, vários discos e raízes. Medir consultas por página para detectar consultas por linha e crescimento do histórico.

**2.4.1 concluída** — Histórico separado da fila, com até 64 destinos, sem páginas ou texturas. Mil visitas simuladas, descarte do futuro ao ramificar e inspeção Xvfb de Alt + setas restaurando a linha 13, posição e busca. Formatação, Clippy e 69 testes passaram no Linux.

**2.4.2 concluída** — Uma consulta por página de artistas, discografia ou músicas inclui contagem, capa e créditos. Teste de álbuns homônimos com múltiplos papéis sem duplicação. Em Xvfb, artista com 400 músicas, reprodução pelo detalhe e abertura da discografia. Formatação, Clippy e 70 testes passaram no Linux.

**2.4.3 concluída** — IDs de artista e álbum em todas as páginas. Ordem por disco, número, título e ID com número ausente ao fim do disco. Testes de homônimos e múltiplos discos. Xvfb confirmou artista → álbum → voltar com seleção preservada sem iniciar áudio. Formatação, Clippy e 71 testes passaram no Linux.

**2.4.4 concluída** — Consultas por raiz e prefixo literal, árvore em páginas de 32 e histórico de subpastas. Ctrl + F filtrou a pasta, Ctrl + K encontrou outra faixa e Alt + ← restaurou o filtro no Xvfb. Alternar subpastas mudou 3 para 2 itens sem scan. Menu do título inseriu a pasta em bloco. Criação de playlist e fixação na Home dependem de 2.5 e 2.8. Formatação, Clippy e 73 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.5 — Playlists e ocorrências

- [x] **2.5.1** Dar identidade estável às ocorrências e consultar playlists por ID com paginação e data de inclusão.
- [x] **2.5.2** Listar na lateral, criar vazia ou com faixa, adicionar pelo menu e pelo ⊕. Integrar Favoritas.
- [x] **2.5.3** Exibir página de playlist e remover uma ocorrência específica. Integrar a busca e a criação a partir de pasta.
- [x] **2.5.4** Editar título, descrição e capa, com opção de restaurar o mosaico.

**Aceite.** Reabrir preserva nomes, datas e repetições. Uma remoção não afeta outras ocorrências. Favoritas não duplica. A CLI continua lendo as playlists existentes.

**Riscos e testes.** Migrar uma base da versão 0003, testar rollback de criação com faixa, nomes ambíguos, inclusões no mesmo segundo, renomeação e capas inválidas ou compartilhadas.

**2.5.1 concluída** — Migração 0004 preservou lacunas, datas iguais, posições e duplicatas. Índice de playlist e posição confirmado por EXPLAIN, foreign_key_check sem erros. CLI releu 1, 1, 2 da base temporária 0003. Testados nomes ambíguos e Rust 1.89. Formatação, Clippy e 74 testes passaram no Linux.

**2.5.2 concluída** — Migração 0005 mantém Favoritas única e independente da avaliação. Seletor paginado de 32 itens. Xvfb confirmou criação vazia, confirmação de duplicata e inclusão em Favoritas pelo ⊕. SQLite em memória cobriu rollback de criação com faixa e repetição autorizada. Formatação, Clippy e 75 testes passaram no Linux.

**2.5.3 concluída** — Página com data e hora locais, busca global por playlist e criação transacional da pasta. Em Xvfb, toque da segunda duplicata, remoção da primeira sem interromper a segunda, Favoritas e busca da playlist de três faixas criada da pasta. Testada proteção contra ID de outra lista. Formatação, Clippy e 76 testes passaram no Linux.

**2.5.4 concluída** — A migração 0006 referencia capas em disco. Testes cobriram imagem inválida, deduplicação, rollback de nome em conflito e quatro capas distintas na ordem personalizada. Xvfb confirmou edição, restauração e reabertura. A CLI releu ambas as faixas após renomear. Formatação, Clippy e 79 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.6 — Avaliações, ordenação e reordenação

- [x] **2.6.1** Editar e remover notas de 0 a 5 em passos de meia estrela.
- [x] **2.6.2** Ordenar por contexto, inverter direção e memorizar a visão por playlist.
- [x] **2.6.3** Arrastar ocorrências na ordem personalizada e persistir a nova posição.
- [x] **2.6.4** Reordenar a fila ativa sem alterar a playlist de origem.

**Aceite.** Distinguir zero de ausência de nota. A classificação temporária não regrava posições. Mover uma duplicata mantém sua data. Mover itens na fila não interrompe o áudio nem perde o progresso.

**Riscos e testes.** Testar empates, nulos, fronteiras de página, arraste com rolagem automática, cancelamento, rollback e custo de mover itens entre extremos de playlists grandes.

**2.6.1 concluída** — Coluna opcional, painel e menus usam a mesma escala. SQLite em memória cobriu os 11 valores, rejeição de entradas inválidas, legado 73, duplicatas e independência de Favoritas. Eventos do egui e Xvfb confirmaram edição durante reprodução, 3,5 nas duas visões, remoção para NULL e zero persistido. Formatação, Clippy e 80 testes passaram no Linux.

**2.6.2 concluída** — A migração 0007 separa a preferência de cada playlist e de Favoritas das posições e datas. Testes cobriram empates, notas ausentes por último nos dois sentidos, segunda duplicata e busca FTS5 com 520 resultados em três páginas. Xvfb confirmou inversão por cabeçalho, reabertura, retorno à ordem personalizada e fila preservada. Release Linux, Rust 1.89 no core e CLI, Rust 1.95 no workspace e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes. Formatação, Clippy e 84 testes passaram no Linux.

**2.6.3 concluída** — Arraste pela capa na ordem personalizada. Xvfb e eventos egui verificaram destino, rolagem de borda e Esc em 400 faixas. SQLite em memória preservou duplicata e data com lacunas, reverteu falha injetada e moveu entre extremos de 100 mil inclusões em 885 ms em debug. Formatação, Clippy e 86 testes passaram no Linux.

**2.6.4 concluída** — O leitor da fila reposiciona o cursor por ID na mesma transação. Duplicatas e origem intactas em teste. No Xvfb, seek, movimento durante reprodução, pausa preservada em 13 s ao mover a atual e avanço na nova sequência. CPU em debug por 1 s com renderização por software registrou 22 ticks tocando e zero em pausa. Formatação, Clippy e 87 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.7 — Shuffle e continuidade da sessão

- [x] **2.7.1** Embaralhar ocorrências pendentes e manter histórico de reprodução.
- [x] **2.7.2** Conciliar shuffle, repetição, Anterior, reordenação e inserções manuais.
- [x] **2.7.3** Salvar e restaurar a sessão pausada do desktop isoladamente da CLI.

**Aceite.** Cada ocorrência elegível toca uma vez por ciclo sem repetição de faixa. Desativar shuffle recupera a ordem restante. Reabrir restaura posição, sequência, histórico, volume e modos sem iniciar áudio.

**Riscos e testes.** Usar sementes fixas, filas vazias, unitárias e com duplicatas, seis combinações dos modos e falhas ao abrir ou gravar. Verificar a sessão da CLI e medir tempo e memória com 100 mil itens.

**2.7.1 concluída** — Chaves determinísticas via functions do rusqlite evitam materializar IDs em Rust. Testes com semente fixa, duplicatas, fila unitária e prioridades manuais. Em Xvfb, 400 faixas com restauração da ordem em pausa. Release, versões mínimas e compilação cruzada Windows x64 passaram. Formatação, Clippy e 88 testes passaram no Linux.

**2.7.2 concluída** — Seis combinações de shuffle e repetição, prioridade FIFO, descarte das inserções ao reiniciar, identidade após arraste e fronteira sem repetição imediata no shuffle. Xvfb confirmou a sequência sintética 001 → 277 → 001 → 277 sem novo sorteio. Formatação, Clippy e 90 testes passaram no Linux.

**2.7.3 concluída** — Migração 0008 e gravação transacional com rollback. Xvfb confirmou sessão a 18 s, volume, modos, histórico e fila, Espaço e saída normal. Zero ticks em 1 s na pausa. Teste release com 100 mil itens em SQLite em memória registrou shuffle em 617 ms, gravação em 70 ms, restauração em 70 ms e pico do processo de teste de 36.712 KiB. Fila da CLI preservada. Formatação, Clippy e 91 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.8 — Home

- [x] **2.8.1** Criar consultas limitadas por seção e cache intermediário para cards.
- [x] **2.8.2** Abrir na Home com filtros, atalhos híbridos e seções recentes.
- [x] **2.8.3** Integrar continuidade, estatísticas e avaliações conforme os dados disponíveis.
- [x] **2.8.4** Adaptar grades e seções, implementar Mostrar tudo e orientar a primeira importação.

**Aceite.** A Home abre sem reprodução automática. Fixados não se repetem nos espaços automáticos. Seções vazias somem. Mostrar tudo abre a coleção paginada e Voltar restaura a posição.

**Riscos e testes.** Comparar abertura a frio e com cache aquecido, biblioteca vazia e grande, imagens ausentes e JPEGs grandes. Verificar que cards visíveis não entram em ciclo de descarte e recarga.

**2.8.1 concluída** — Migração 0009 com índices parciais e plano verificado. Três consultas de oito destaques sobre 100 mil faixas em memória levaram 7,16 ms na primeira execução e 6,79 ms na seguinte em release. Cache independente de 32 cards de 192 px limitado a 4,5 MiB de pixels RGBA. Testados nulos, ausentes, paginação, JPEG e descarte. Formatação, Clippy e 94 testes passaram no Linux.

**2.8.2 concluída** — Migração 0010 separa fixação e recência por identidade. A marca Spotibee retorna ao início. Xvfb confirmou abertura sem áudio, filtros, menu de fixação, arraste, Play e abertura da playlist. Corrigida colisão de IDs entre seções. Testados oito atalhos, deduplicação e remoção de Favoritas dos atalhos. Formatação, Clippy e 96 testes passaram no Linux.

**2.8.3 concluída** — Xvfb confirmou retomada pelo card sem trocar de fila, contagens por artista e atualização de 4,5 acima de zero pelo painel. Teste com catálogo vazio não criou estatísticas artificiais. Formatação, Clippy e 97 testes passaram no Linux.

**2.8.4 concluída** — Xvfb confirmou abertura das coleções, retorno ao fim da Home e orientação de importação em 480 × 520. Corrigida disputa ao ativar WAL na primeira execução. Quatro diretórios novos em release exibiram a mesma tela inicial sem erro. Formatação, Clippy e 98 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.9 — Personalização e refinamento

- [x] **2.9.1** Persistir preferências por categoria de largura e restaurar padrões.
- [x] **2.9.2** Configurar colunas, larguras, ordem e densidade por tela.
- [x] **2.9.3** Adicionar seleção múltipla e operações em lote com tratamento de duplicatas.
- [x] **2.9.4** Revisar atalhos, acessibilidade, legibilidade, redução de movimento e feedback de arraste.

**Aceite.** Ao voltar à janela ampla, recuperar as escolhas desse perfil. Selecionar toda a visão sem materializar a biblioteca. Operações em lote respeitam as opções de duplicatas.

**Riscos e testes.** Alternar monitores, escalas de 100%, 125%, 150% e 200%, fontes e configurações inválidas. Testar seleção entre páginas e uso apenas pelo teclado.

**2.9.1 concluída** — Serde e serde_json mantêm perfis tipados em desktop.json separado do catálogo. Testados valores inválidos e limites. Xvfb restaurou painel de 275 pontos e fila após 1280 → 768 → 1280 e reabertura. Menu de contexto da Biblioteca restaurou os padrões. Compilação cruzada Windows x64 aprovada. Formatação, Clippy e 99 testes passaram no Linux.

**2.9.2 concluída** — Consulta paginada traz gêneros e informações técnicas sem multiplicar linhas. Título flexível e capa ancorados. Xvfb confirmou mudanças de largura, troca de álbum e artista, formato e linhas de 36 pontos em Músicas, playlist independente a 50, persistência e restauração. Formatação, Clippy e 101 testes passaram no Linux.

**2.9.3 concluída** — Ctrl+A guarda um intervalo e Ctrl+clique apenas exceções. Testados seleção entre páginas, fila FIFO, notas, Favoritas, remoção, rollback e duplicatas. Inserir e verificar 100 mil faixas em memória levou 1,48 s em debug. Xvfb confirmou Shift, Ctrl, menu, cancelamento, somente novas, fila e Voltar. Formatação, Clippy e 105 testes passaram no Linux.

**2.9.4 concluída** — AccessKit habilitado para expor os controles às tecnologias assistivas. Testados nome acessível, foco nas barras e movimento reduzido. Xvfb confirmou F10, Shift+F10, Tab, Esc, arraste e escalas 100%, 125%, 150% e 200%, incluindo 768 × 1336 a 150%. Sem ensaio humano com leitor de tela nem troca física de monitor. Formatação, Clippy e 108 testes passaram no Linux. Release Linux, testes nas versões mínimas e compilação cruzada Windows x64 GNU aprovados. Execução nativa no Windows e escuta humana seguem pendentes.

#### 2.10 — Integração e estabilização

- [x] **2.10.1** Atualizar incrementalmente em segundo plano ao abrir e com F5.
- [x] **2.10.2** Integrar bandeja, instância ativa, fechamento configurável e saída explícita.
- [x] **2.10.3** Integrar MPRIS no Linux.
- [x] **2.10.4** Integrar SMTC no Windows.
- [ ] **2.10.5** Validar áudio, compatibilidade, escalas e desempenho em ambos os sistemas.

**Aceite.** Controles do sistema refletem o mesmo player. Varredura incompleta protege o catálogo. Fechar nunca deixa a aplicação inacessível. Validar execução nativa em Linux e Windows.

**Riscos e testes.** Exercitar scan concorrente, desligamento, ausência de bandeja e dispositivos de áudio. Ouvir os formatos suportados e o seek em MP3. Registrar inicialização, CPU, memória de fila e capas, rolagem e uso prolongado em bibliotecas representativas.

**2.10.1 concluída** — Varredura incremental por raiz, sem prune e com exclusão mútua. Testados desconexão, falha parcial, concorrência e encerramento. Xvfb detectou a faixa 401 ao abrir e a 402 por F5. A lista manteve a rolagem e o áudio sintético avançou de 1 a 3 segundos. Formatação, Clippy e 109 testes passaram no Linux.

**2.10.2 concluída** — Trava local com ativação por loopback. ksni monitora a disponibilidade do host Linux e tray-icon fornece o menu nativo no Windows. Xvfb com D-Bus isolado confirmou ocultação, áudio contínuo, segunda abertura, perda do host, saída pelos dois menus e preferência desligada. Compilação cruzada Windows x64 aprovada. Aviso de reservatório MP3 ao retomar em posição salva será investigado na 2.10.5. Formatação, Clippy e 111 testes passaram no Linux.

**2.10.3 concluída** — O desktop reutiliza zbus para o serviço org.mpris.MediaPlayer2.spotibee. D-Bus isolado confirmou metadados, Play, pausa oculto, Raise, Seeked, volume, shuffle, repetição, próxima, anterior, Stop e Quit. Testados posição obsoleta e limites. OpenUri desabilitado para manter o escopo do catálogo local. Formatação, Clippy e 112 testes passaram no Linux.

**2.10.4 concluída** — souvlaki e raw-window-handle conectam os controles à janela Win32 sem FFI no aplicativo. Conversões de comandos, posição e estado testadas no Linux. MPRIS revalidado com sessão em pausa. Binário e testes compilados para Windows x64 GNU, incluindo Clippy com Rust 1.95. O SMTC real aguarda o ensaio nativo da 2.10.5. Formatação, Clippy e 114 testes passaram no Linux.

**2.10.5 em validação** — Alterações locais sobre `19aea74`. O decoder prepara até 250 ms antes do destino MP3 e descarta os frames anteriores ao ponto solicitado. Em três sinais sintéticos (CBR 64 e 192 kbps e VBR), 15 saltos reproduziram exatamente as 4.096 amostras PCM de referência por salto. O Symphonia ainda avisa sobre o reservatório durante a preparação. Quando o Lofty falha na leitura de propriedades ADTS, a alternativa valida codec e primeiro pacote com Symphonia, preserva a leitura das tags e usa duração estimada. Testado também AAC inválido.

No Linux, formatação, Clippy e 116 testes passaram. Rust 1.89 passou no core e CLI e 1.95 no workspace. Builds release Linux e Windows x64 GNU concluídas. Testes do workspace compilados para Windows e Clippy do desktop aprovado nesse alvo. No Linux com Xvfb, a automação em volume zero percorreu AAC, FLAC, M4A, MP3, Ogg Vorbis e WAV até parar, com pausa e seek verificados via MPRIS. Uma configuração ALSA sem saída utilizável exibiu o erro e preservou a navegação. Inspeção visual a 100%, 125%, 150% e 200%, incluindo 768 × 1336 a 150%.

Medições release em Linux, Xvfb e catálogo temporário de 10 mil entradas por links físicos com 100 capas. Scan inicial em 1,95 s e incremental em 0,22 s. Com NVIDIA via Zink, mediana de 310 ms até a janela visível em cinco reaberturas, todas pausadas. Em 1280 × 800, CPU do processo em relação a um núcleo e RSS total com o driver incluído. Rolagem contínua de ida e volta por 10,23 s usou 99,1%, reprodução por 15 s usou 14,7% com 314,2 MiB e pausa por 3 s usou 0,33%. O custo de rolagem merece comparação em tela física. Por software, RSS de 137,9 MiB na Home, 142,2 MiB após rolar as capas e 152,2 MiB com a fila carregada. Em 144 s de reprodução e 12 transições, o RSS passou de 152,8 para 152,7 MiB. O ensaio curto não permite concluir estabilidade por horas.

**Pendências do aceite** — Executar nativamente no Windows x64, incluindo SMTC, bandeja, escalas, áudio e desempenho. Ouvir os seis formatos, transições e saltos MP3 nos dois sistemas. A 2.10.5 permanece aberta e sem commit.

#### Ideias futuras sem etapa definida

Explorar rádios dinâmicas, recomendações, redescoberta da biblioteca local, geração inteligente de playlists e continuação automática opcional. Na Fase 2, a reprodução termina ao esgotar a fila com repetição desligada. A retomada ao abrir é uma preferência futura distinta da continuação ao fim da fila.

---

### Fase 3 — Recursos de Assinatura (Estilo MusicBee)

- [x] **3.0.1** A migração 0011 reserva IDs e separa referências incertas. R01 reproduzido e corrigido. Formatação, Clippy e 120 testes passaram no Linux. A 2.10.5 continua aberta para homologação Windows.

- [x] **3.0.2** Verificação de conteúdo, reconhecimento de movimentações inequívocas e associação explícita. R02 corrigido, 126 testes, formatação e Clippy aprovados.

- [x] **3.0.3** Seleções identificadas no SQLite e lotes atômicos. R03 corrigido. Formatação, Clippy e 130 testes aprovados.

- [x] **3.0.4** Reparo de capas sob demanda e manutenção explícita. R07 corrigido. Formatação, Clippy e 134 testes aprovados.

- [x] **3.0.5** Busca sem distinção de caixa e acentos, filtros locais por título, artista e álbum e contagem em páginas vazias. R08 e R09 corrigidos. Formatação, Clippy e 137 testes aprovados.

- [x] **3.0.6** CLI paginada com confirmação transacional após abertura. Formatação, Clippy, 141 testes, release Linux, mínimos Rust e compilação cruzada Windows x64 aprovados. Homologação nativa pendente.

- [x] **3.1.1** Relógio por frames completos, métricas de faltas e bancada compartilhada. Formatação, Clippy e 145 testes passaram.

- [x] **3.1.2** Conversão polifásica, matriz por posição e entrega da cauda completa. R04 e R05 corrigidos. Formatação, Clippy e 150 testes aprovados.

- [x] **3.1.3** Validação de volume, filas limitadas, falhas tipadas e prazos. R06 corrigido. Formatação, Clippy, 159 testes e seis formatos sintéticos na CLI passaram.

- [x] **3.1.4** Escolha de saída por sessão, capacidades e troca com posição preservada. Formatação, Clippy, 162 testes, Rust 1.89 e cross Windows x64 passaram.

- [x] **3.1.5** Perda de saída, recuperação limitada e retorno em pausa. Formatação, Clippy, 166 testes, release Linux, versões mínimas e cross Windows x64 aprovados. Dispositivos físicos pendentes.

- [x] **3.2.1** Prevê a próxima ocorrência sem consumir a fila, inclusive na virada do shuffle.

- [x] **3.2.2** Prepara uma candidata em tarefa isolada e arbitra cancelamento e reserva no callback. Integração da passagem contínua na 3.2.3.

- [x] **3.2.3** Mantém o stream nas transições naturais preparadas, conserva a fase do filtro e mede faltas reais. 180 testes aprovados.

- [x] **3.2.4** Confirma cada início no primeiro frame entregue e mantém sessões independentes. Release Linux, Rust 1.89/1.95 e cross Windows x64 aprovados. Escuta e Windows nativo pendentes.

- [x] **3.3.1** Resolve ReplayGain por identidade com modos Desligado, Faixa e Álbum. Valida tags e dados antigos.

- [x] **3.3.2** Aplica ReplayGain por trecho, limita o ganho pelo pico e suaviza trocas manuais em 10 ms.

- [x] **3.3.3** Salva ReplayGain por cliente e mostra o efeito previsto e o áudio entregue.

- [x] **3.4.1** Processa dez bandas no produtor e estima a margem para reforços combinados.

- [x] **3.4.2** Suaviza ajustes do EQ e acompanha o efeito pelos frames entregues.

- [x] **3.4.3** Persiste presets com revisão, isola a seleção dos clientes e mede saturação real.

- [x] **3.5.1** Valida regras tipadas e preserva a diferença entre ausências, zero e dados inválidos.

- [x] **3.5.2** Avalia playlists por revisão e instante UTC, limita antes do filtro e pagina os IDs capturados.

- [x] **3.5.3** Gerencia regras versionadas, protege membros dinâmicos e congela cópias em transação.

- [x] **3.5.4** Integra playlists inteligentes à coleção e à fila estável dos dois clientes.

- [x] **3.6.1** Adiciona monitoramento opcional por pasta no desktop e impede raízes sobrepostas.

- [x] **3.6.2** Agrupa eventos com memória limitada e adia arquivos em alteração.

- [x] **3.6.3** Confirma a origem, protege lotes e reúne abertura, F5 e observação sem prune.

- [x] **3.6.4** Publica resultados por raiz e atualiza o catálogo sem substituir a reprodução.

- [x] **3.7.1** Protege bancos futuros e valida migração, recuperação e vínculos com falhas induzidas.

- [x] **3.7.2** Valida uma hora de áudio com catálogo, fila, DSP, monitoramento e reabertura da sessão em Linux.

- [ ] **3.7.3** Concluir a matriz de compatibilidade, a saída física e a escuta da candidata no Linux e no Windows. Manter a homologação da 2.10.5 separada.

**3.7.3 em validação · 30/12/2026** — RC2 sobre `1e082f2`. Corrigida pausa intermitente antes do primeiro callback em saída recém-aberta. Regressão reproduzida antes e aprovada após a correção. Linux passou por formatação, Clippy, 242 testes em debug e release, 193 com Rust 1.89 no core e CLI e 242 com Rust 1.95 no workspace. Sinais sintéticos, PCM, MPRIS isolado, bandeja simulada, escalas virtuais, monitoramento e saída USB com volume zero exercitados. Release, testes compilados e Clippy para Windows x64 GNU passaram. A nova hora integrada passou com 985 inícios, 172.359.365 frames de mídia, zero faltas e reabertura pausada a 3652 ms. A escuta ficou manual. Faltam o despertar da saída após suspensão natural, outros cenários físicos, volume removível e Windows nativo com SMTC.

**Escopo planejado:**
- **Gapless playback:** pré-abertura da próxima faixa na thread decodificadora alimentando o mesmo ring buffer `rtrb` sem reinicializar o stream `cpal`.
- **ReplayGain:** aplicação de ganho por faixa ou álbum no estágio DSP usando os metadados já persistidos no SQLite desde a Fase 1 (com proteção contra clipping via peak).
- **Equalizador (EQ):** filtros biquad multibanda em `f32` no pipeline PCM da thread decodificadora, com presets persistidos.
- **Smart Playlists:** avaliador de regras sobre `playlists.is_smart` / `smart_query` (gênero, artista, ano, `rating`, `play_count`, `track_extra_tags`).
- **File Watcher:** monitoramento em tempo real das pastas registradas (`notify`) disparando atualizações incrementais automáticas.

---

### Fase 4 — Port / Ponte para Android

**Escopo planejado:**
- Criar crate `crates/spotibee-android` expondo `LibraryService` e `PlayerController` via FFI (`UniFFI`).
- Integração com app Kotlin/Android respeitando:
  - Foreground Service para reprodução em segundo plano.
  - `MediaSession` e controles de notificação / tela de bloqueio / Bluetooth.
  - Gerenciamento de `AudioFocus` (pausar/reduzir volume em chamadas ou outros apps).
  - Saída de áudio via `cpal` (AAudio/Oboe) e acesso às pastas de música respeitando o Storage Access Framework / permissões do Android.

---

## 5. Como Retomar em um Novo Chat

**Fase 3 · retomar pela 3.7.3.** Conferir o estado local e o patch da candidata antes de recompilar. Usar a matriz da RC2 da nota 17 do Mega Brain, com binários isolados em `target/validacao-fase-3/retomada-373-bvDfv8/rc2/`. Preservar o kit e o diff anterior da 2.10.5. A escuta Linux já aprovada pertence à Fase 2. Manter a entrega aberta até o aceite da mesma candidata nos dois sistemas.

**Próximo passo previsto · 2.10.5.** Revisar as alterações locais de MP3 e AAC sobre `19aea74` e as evidências da seção 2.10. Concluir a escuta nos dois sistemas e a validação nativa no Windows antes de marcar a entrega e fazer o commit.

## SpotBee · trilha da interface desktop

Implementação local em validação, independente da 2.10.5 e da 3.7.3. Os itens abaixo agrupam as 22 entregas da nota 19. A marcação depende das respectivas provas de aceite.

- [x] UI.01 · Registrar referência Linux automatizada com dados descartáveis, capturas, árvore AT-SPI e medições de repouso. [Roteiro](pocs/desktop/README.md#referência-automatizada-do-spotbee).
- [ ] UI.02–05 · Conferir tema, painéis, transporte, tela cheia e Início em janela nativa e diferentes escalas.
- [ ] UI.06–08 · Verificar inspeção durante o avanço, fila por ocorrência e navegação com leitor de tela.
- [ ] UI.09–12 · Completar matriz de facetas, modos, lotes e edição de capas, incluindo erros e concorrência.
- [ ] UI.13.1–13.4 · Homologar troca e recuperação de saída, ReplayGain, equalização e conflitos de presets.
- [ ] UI.14.1–14.4 · Validar coleções dinâmicas, editor de regras, pastas e recuperação do monitoramento.
- [ ] UI.15–16 · Conferir integrações do sistema, fidelidade visual, desempenho e acessibilidade no Linux e Windows nativos.

### Verificações concluídas em ambiente isolado no Linux

- [x] UI.02 e UI.10 · Percorrer os cinco submenus com teclado e conferir o retorno de foco via AT-SPI com Orca sem voz em quatro tamanhos.
- [x] UI.10 e UI.12 · Exercitar os três modos em oito contextos e cancelar a restauração de um mosaico de quatro capas sem perder a ilustração.
- [x] UI.13.4 e UI.14 · Provocar conflitos de preset e regra pela CLI, conferir a prévia composta, paginar e copiar 57 faixas e verificar a persistência de uma raiz monitorada após reabrir.
- [x] UI.16 · Medir custo de desenho durante rolagem com renderização por software. A apresentação de quadros e o uso de recursos com aceleração nativa permanecem em validação.
- [x] UI.16 · Comparar as 22 pranchas em duas rodadas com a mesma biblioteca sintética. Conferir a posição das quatro bordas em oito diálogos de playlist e quatro menus de filtros a 100% e verificar abertura dos filtros a 125%, 150% e 200%. [Roteiro da auditoria](pocs/desktop/README.md#auditoria-das-pranchas).

### Revisão das 37 pranchas

- [x] Implementar ampliação, reprodução na janela, forma de onda, entrada imersiva, miniplayer, playlists com capas, atalhos e artistas responsivos.
- [x] Adicionar [cenário isolado de reprodução](pocs/desktop/README.md#revisão-de-37-pranchas) e testes de cancelamento, preferências e respostas atrasadas.
- [ ] Homologar com compositor nativo em Linux e Windows, incluindo prioridade, decoração, reconexão de monitores, acessibilidade e consumo durante reprodução. Manter o aceite visual e a RC2 independentes.
