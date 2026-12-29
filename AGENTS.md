# AGENTS.md — Regras de Desenvolvimento do Spotibee

Este documento define as regras obrigatórias para qualquer contribuição (humana ou de agentes) no repositório **Spotibee**.

## 1. Arquitetura e Modularidade

- **Core agnóstico de UI:** `spotibee-core` nunca deve depender de crates de interface (`clap`, `crossterm`, `iced`, `slint`, `egui`, etc.) nem escrever diretamente em `stdout`/`stderr` (`println!`, `eprintln!`).
- **Fronteira explícita:** binários (`spotibee-cli`, futuro `spotibee-desktop`, futuro `spotibee-android`) interagem com o core exclusivamente pela fachada pública (`LibraryService`, `PlayerController`, modelos e eventos).
- **Sem `tokio` sem justificativa:** o core usa `std::thread` e canais padrão para manter o binário pequeno e o consumo de RAM mínimo. Não introduza runtime assíncrono no core sem necessidade comprovada.
- **Zero codecs em C na Fase 1:** priorize crates 100% Rust para manter builds simples e portáteis entre Linux, Windows e Android.

## 2. Memória, Performance e Áudio Real-Time

- **Regra absoluta da thread de áudio (`cpal` callback):** é estritamente proibido alocar memória (`Vec`, `String`, `Box`), travar `Mutex`, fazer I/O de disco ou acessar SQLite dentro do callback de saída de áudio. Use apenas ring buffer lock-free (`rtrb`) e tipos atômicos (`Atomic*`).
- **Streaming em vez de carregamento integral:** nunca carregue arquivos de áudio inteiros nem toda a biblioteca de faixas em memória. Use decodificação por chunks, iteradores preguiçosos (`walkdir`) e consultas paginadas/filtradas no SQLite.
- **Capas fora do banco:** imagens de capa nunca devem ser gravadas como `BLOB` no SQLite; salve-as em cache de disco deduplicado por hash BLAKE3 e carregue sob demanda.
- **Evite clones desnecessários:** prefira `&str`, `&Path` e slices em assinaturas internas; aloque apenas quando a posse (*ownership*) for necessária.

## 3. Rust Idiomático e Tratamento de Erros

- **Sem `unwrap()`/`expect()` em produção:** trate todos os erros explicitamente. `unwrap()`/`expect()` são aceitos apenas em testes ou em invariantes matematicamente garantidas e documentadas com comentário `// SAFETY:` ou `// INVARIANT:`.
- **Erros bem separados:**
  - `spotibee-core`: erros tipados com `thiserror` (`SpotibeeError` / erros por módulo).
  - Binários (`spotibee-cli`, etc.): podem usar `anyhow` na borda para enriquecer mensagens ao usuário.
- **Logging estruturado:** use macros do `tracing` (`debug!`, `info!`, `warn!`, `error!`) no core; a inicialização do subscriber pertence apenas aos binários.

## 4. Banco de Dados (SQLite)

- **Migrações imutáveis:** toda alteração de schema deve ser adicionada como novo arquivo numerado em `crates/spotibee-core/migrations/`. Nunca edite uma migração já aplicada.
- **Consultas seguras e rápidas:** use sempre parâmetros vinculados (*prepared statements*), nunca interpolação de strings em SQL.
- **Operações em lote:** o scanner e atualizações múltiplas devem agrupar escritas em transações para preservar desempenho e vida útil do disco.

## 5. Qualidade, Testes e Commits

- **Verificação obrigatória antes de finalizar alterações:**
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
- **Testes determinísticos:** testes de banco devem usar SQLite em memória (`:memory:`) e testes do scanner devem usar diretórios temporários isolados, sem depender de arquivos pessoais da máquina.
- **Commits:** siga Conventional Commits em PT-BR com verbo no presente do indicativo (ex.: `feat(scanner): adiciona detecção incremental por mtime e hash parcial`, `fix(audio): corrige conversão de sample rate no output`).
