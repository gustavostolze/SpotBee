# Spotibee · Duas interfaces para a Fase 2

**PoCs encerradas.** Este workspace independente conserva os protótipos e o benchmark para consulta. O desenvolvimento continua em `crates/spotibee-desktop` conforme o [ROADMAP](../../ROADMAP.md).

As duas interfaces usam a mesma lógica Rust, capas, ícones, dimensões iniciais de 1280 × 800 e a mesma saída de áudio. O Spotibee adotou egui para a Fase 2. O protótipo Slint fica como referência de comparação.

- **egui 0.38.1** usa eframe com glow e `ScrollArea::show_rows`. As colunas são desenhadas só para as linhas visíveis.
- **Slint 1.19.1** usa Winit com FemtoVG, um `Model` Rust sob demanda e um `ListView` em `slint/src/ui.slint`. O componente de atribuição fica em **Sobre / Slint**.
- **spotibee-demo** compõe 20 faixas fictícias em 5.000 edições e desenha 10 capas originais. Cada seleção da fila conserva a visão da biblioteca que a originou. A busca por título, álbum, artista e edição ignora acentos e caixa. Não há carga nem alteração do SQLite pessoal.

O comando de reprodução usa o `PlayerController` do core com WAVs PCM estéreo de 44,1 kHz **silenciosos** em diretório temporário. A posição vem da engine. O catálogo sintético, a busca em memória e os favoritos duram uma sessão. Não há importação de músicas pessoais nem serviços de mídia do sistema nesta etapa.

## Rodar

Para compilar, use Rust 1.95 ou superior para as provas. O workspace principal continua em Rust 1.89. No Linux, tenha um compilador C, pkg-config, desenvolvimento ALSA, Fontconfig e ambiente gráfico com OpenGL. No Windows, prefira a toolchain MSVC com Visual Studio Build Tools, suporte a C++ e Windows SDK.

Execute na pasta deste README, escolhendo uma janela por vez.

```sh
cargo build --release --locked
cargo run --release --locked -p spotibee-egui
cargo run --release --locked -p spotibee-slint
```

Quem recebeu os executáveis pode abrir diretamente `spotibee-egui` ou `spotibee-slint` com a extensão `.exe` no Windows.

## Roteiro de comparação manual

1. Arraste as divisórias verticais entre os painéis. Role a tabela de 100 mil faixas e observe legibilidade, fluidez, cortes e alinhamento.
2. Busque `iris fases 5000`. As duas faixas encontradas devem ser de Íris Vale. Clique em uma delas e confira a mudança de capa e da fila.
3. Clique no coração e abra Favoritas. Troque de playlist e confira se a fila ativa se mantém até a nova seleção.
4. Teste a barra de tempo, o volume, pausa, retomada, anterior, próxima e uma das faixas em A seguir. O áudio é silencioso. A reprodução exige um dispositivo de saída disponível.
5. Feche o protótipo para descartar o estado e os arquivos temporários.

## Medir

O argumento `--benchmark` percorre automaticamente 5 s em repouso, 7 s de reprodução e 5 s de reprodução com rolagem de aproximadamente 12.000 pixels. A janela fecha ao final. Deixe-a visível, sem interação. O modo inclui temporizadores para trocar de etapa.

O script opcional requer Python 3 com `psutil`. Ele abre somente uma janela por vez, inverte a ordem a cada rodada e apresenta as medianas. Use `python` ou `python3` conforme a instalação.

```sh
python -m pip install psutil
python benchmark.py --runs 3
```

Se estiver usando o pacote de executáveis, execute `python benchmark.py --bin-dir . --runs 3` na pasta extraída. Sem Python, é possível observar um executável com `--benchmark` pelo monitor do sistema.

- O tempo de inicialização vai do lançamento ao primeiro ciclo instrumentado da UI. A posição desse ciclo difere entre os frameworks. A medição é aproximada e não identifica o primeiro pixel apresentado.
- CPU do processo em porcentagem de um núcleo. As janelas de coleta são de 3, 5 e 3 segundos, iniciadas 650 ms após cada transição. Valores de 0% podem ficar abaixo da resolução do contador.
- RSS em MiB ao fim de cada amostra inclui páginas compartilhadas e bibliotecas do driver. No Windows, a métrica equivalente é o conjunto de trabalho. Compare frameworks no mesmo sistema.
- Atualizações por segundo contam comandos de deslocamento no percurso automático. Para medir FPS efetivo é preciso instrumentar a apresentação dos quadros.
- O cenário não mede latência do SQLite, decodificação de MP3/FLAC ou uma biblioteca com 100 mil capas distintas.

## Resultados no Linux

Medianas de três execuções por interface em modo release no Ubuntu 26.04.1 LTS, com GNOME em Wayland, Ryzen 5 5500X3D e GeForce RTX 3060.

| Cenário | egui | Slint |
|---|---:|---:|
| Inicialização aproximada | 232 ms | 313 ms |
| CPU em repouso | 0,3% | 0,0% |
| CPU em reprodução | 1,0% | 0,8% |
| CPU em reprodução com rolagem | 4,7% | 17,7% |
| RSS em repouso | 171,3 MiB | 185,1 MiB |
| RSS em reprodução | 176,9 MiB | 190,3 MiB |
| RSS em reprodução com rolagem | 176,9 MiB | 194,9 MiB |

O egui levou vantagem na rolagem e na memória residente. O Slint teve CPU ligeiramente menor em repouso e em reprodução. Os dois ultrapassaram as metas preliminares de 50 MiB em repouso e 80 MiB em reprodução pelo critério de RSS. Vale separar a memória privada das páginas compartilhadas do driver antes de estimar o custo da interface.

Compare as capturas de [egui](preview/egui.png) e [Slint](preview/slint.png) no Linux a 1280 × 800. O Slint dá mais destaque aos títulos em negrito. A diferença de tipografia reflete o estilo implementado em cada protótipo.

Os binários para Windows x64 foram compilados no Linux com o alvo `x86_64-pc-windows-gnu`. Faltam validar a execução, testar a escala de tela em 100% e 150% e repetir as medições no Windows.

## Verificar o workspace de protótipos

```sh
cargo fmt --all -- --check
cargo clippy --release --workspace --all-targets -- -D warnings
cargo test --release --workspace
```
