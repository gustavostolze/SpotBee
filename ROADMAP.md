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
**Marco atual** — Fase 2.1 estabilizada na árvore local após `d0adb74`. A janela foi exercitada no Linux e o binário Windows x64 foi compilado no Linux. A execução no Windows e a avaliação auditiva continuam pendentes. As etapas 2.2 a 2.5 permanecem em aberto.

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

### Fase 2 — UI Desktop Mínima (Linux e Windows)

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
2. Role a tabela e busque parte do título ou nome de artista. Clique em uma faixa para tocar. **Músicas** limpa a busca.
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

#### 2.2 — Controles completos, fila dinâmica e menu de contexto

- [ ] Exibir a fila ativa, integrar os modos de repetição e manter a fila ao mudar a busca.
- [ ] Abrir o menu da faixa com o botão direito. Oferecer **Reproduzir agora**, **Tocar a seguir** e **Adicionar ao fim da fila**. Inserir após a faixa atual ou ao fim sem interromper a reprodução nem perder as demais faixas.
- [ ] Pular automaticamente arquivos ausentes, marcar `is_missing` e encerrar a reprodução se não houver próxima faixa disponível.

#### 2.3 — Playlists e reordenação por arrastar e soltar

- [ ] Criar playlists e incluir **Adicionar à playlist** no menu. Persistir a ordem após reabrir o app e permitir mover uma ocorrência de uma música repetida sem afetar as demais.
- [ ] Arrastar e soltar faixas em playlists e na fila. Reordenar a fila sem alterar a playlist de origem, interromper a reprodução ou perder a posição.

#### 2.4 — Personalização, atalhos e usabilidade

- [ ] Permitir ajustar painéis e colunas e restaurar as preferências na próxima sessão.
- [ ] Integrar atalhos de navegação e reprodução respeitando o foco dos campos de texto. Revisar legibilidade, seleção e feedback de arraste.

#### 2.5 — Integração, otimização e estabilização

- [ ] Integrar bandeja do sistema e controles de mídia via MPRIS no Linux e SMTC no Windows.
- [ ] Atualizar a biblioteca incrementalmente em segundo plano ao abrir e com F5, aproveitando WAL e a comparação de data e tamanho.
- [ ] Validar Linux e Windows com bibliotecas representativas. Medir inicialização, CPU, memória da fila ativa e das capas, rolagem e escala de tela. Verificar o áudio após reposicionamento em MP3 e cobrir regressões.

---

### Fase 3 — Recursos de Assinatura (Estilo MusicBee)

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

**Ponto de retomada — Fase 2.1 estabilizada localmente.** Conferir a árvore local e os commits a partir de `d0adb74`. Ler AGENTS.md, ROADMAP.md e SPEC.md. A próxima etapa prevista é a 2.2, ainda não iniciada. Manter a paginação e a separação das fachadas ao evoluir a fila.
