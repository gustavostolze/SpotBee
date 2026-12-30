# Ensaio de estabilidade no Linux

Na raiz do projeto, use o mesmo Rust para compilar o workspace e rodar a bancada. São necessários Python 3.10 ou superior, FFmpeg com os seis formatos, ALSA com os plugins file e null, procfs, inotify e espaço para uma base temporária em /tmp. O programa cria um diretório exclusivo, gera tons, configura uma saída virtual para os processos filhos e remove os dados ao sair. Redirecione stdout e stderr para preservar as amostras.

```sh
cargo build --locked --release --workspace
python3 pocs/estabilidade/ensaio.py --profile pilot >target/piloto.log 2>&1
python3 pocs/estabilidade/ensaio.py --profile hour >target/hora.log 2>&1
```

O piloto usa seis janelas de 15 segundos. A rodada completa usa seis de 600 segundos pelo relógio monotônico. A duração indicada pelo campo `completed` inclui o encerramento e a conferência após reabrir. Exigir saída do processo com código zero, conferir `last` com o segundo campo de `session` e a posição salva com a restaurada. A métrica zerada após reabrir pertence ao novo controlador.

| Janela | Trabalho |
|---|---|
| 1 | Reproduzir as oito faixas, importar os 10 mil caminhos e consultar a primeira página |
| 2 | Alternar repetição e inserir pares em ordem FIFO no ciclo com shuffle de semente 372 |
| 3 | Verificar FTS, filtro, páginas profundas, regra em instante fixo, fila e lote sobre 100 mil IDs |
| 4 | Alternar ReplayGain e presets, pausar e solicitar saltos nos WAVs |
| 5 | Verificar assinaturas, renomear temporários e trocar capas, consumir eventos e repetir a atualização manual |
| 6 | Repetir leituras iniciais, salvar, conferir contagens e reabrir em pausa |

Os controles nominais são enviados com pelo menos 150 ms de reprodução e 500 ms restantes. O teste de disputa na fronteira e as falhas deliberadas ficam nos testes do workspace. As três bases descartáveis isolam a reprodução, a escala de consultas e a varredura de arquivos. Os 10 mil caminhos do scanner têm dois conteúdos distintos, 9.998 links adicionais e uma capa por vez. O teste não estima o custo de um disco com 10 mil arquivos diferentes.

## Comparação curta

Use uma árvore separada da base com build próprio. Passe a pasta de artefatos dela em `--release` com `--profile base`. A bancada liga diretamente a biblioteca release e escolhe apenas as chamadas comuns nessa compilação. Use os perfis `off`, `gain`, `eq`, `watch` e `all` na candidata. Repita cinco vezes cada cenário, alternando as versões, sem compilar o projeto durante a reprodução. Cada rodada executa 50 comandos de repetição e 50 leituras paginadas em três segundos. Meça mediana e faixa das cinco rodadas. Para o p95 ordene cada série de latências e tome a posição arredondada para cima a partir de 0,95 × N, contando de um.

## Leitura do log

- `sample` registra tempo em segundos, ticks de CPU do processo, RSS e pico em KiB, threads, descritores incluindo a observação de procfs, bytes de arquivos temporários abertos sem nome, rchar, read_bytes, write_bytes e posição em ms. Divida a variação de ticks por `getconf CLK_TCK` e pelo tempo decorrido para obter a fração de um núcleo.
- `page` e `smart` trazem deslocamento e microssegundos. `command` registra modo e microssegundos até o snapshot refletir a mudança. `media_us` mede o primeiro frame de mídia contabilizado pela candidata. `position_us` mede a primeira posição positiva, disponível nas duas versões. O carregamento da sessão em pausa precede o cronômetro.
- `metrics` contém os acumulados do controlador. O plugin ALSA pode negociar tamanhos de período bem diferentes entre versões de CPAL. Registre o número de callbacks ao interpretar a CPU.
- `sink` registra taxa, canais, formato, bytes, pico absoluto, segundos, CPU em segundos e RSS máximo em KiB do leitor externo. O leitor verifica finitude e controla o fluxo por tempo real. A CPU do cliente inclui ALSA e CPAL. A saída virtual não testa percepção auditiva ou um dispositivo físico.
