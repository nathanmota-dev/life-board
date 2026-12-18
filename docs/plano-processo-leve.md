# Plano: processo leve em segundo plano

[← Guia da documentação](guide.md)

Status em 18/12/2026: as fases 0 a 6 foram implementadas. O processo residente é agora
o padrão nos pacotes Linux (`npm run package:linux`), usando o perfil real
(`~/.config/life-board-app`) com detecção de instância anterior (1.5.x), canal de teste
`e2e` e suíte Playwright dedicada (`e2e/resident.spec.ts`). Restam as validações manuais
em sessão real GNOME Wayland, medições do candidato de release com `resident-benchmark`
e a execução completa dos workflows de E2E e empacotamento no CI.

## Objetivo

Reduzir a memória do Life Board enquanto ele está na bandeja, sem reescrever a
interface. Um processo residente em Rust mantém API, timer, bandeja, notificações e
atalho global. O Electron só existe enquanto há uma janela aberta.

| Situação | Hoje (medido) | MVP (medido) | Meta |
| --- | --- | --- | --- |
| Bandeja, sem janela | ~226 MB (PSS) | 16 MB | até 60 MB |
| Janela fechada durante o Pomodoro | 308 MB, com o renderer vivo | 18 MB | até 60 MB |
| Janela aberta | 409 MB | 401 MB | sem mudança relevante |

Dos 226 MB, a API em Rust usa cerca de 13 MB. O resto é o Electron.

Fica fora do escopo: trocar a interface por GPUI, reduzir a memória com a janela
aberta e criar o processo residente no Windows e no macOS.

## O timer do Pomodoro é afetado?

Não. Iniciar, pausar, pular e reiniciar pela bandeja continuam funcionando com a
janela fechada. A lógica (`desktop/src/pomodoro-timer.ts`, 170 linhas) é feita de
funções puras, sem dependência de janela nem do Electron, e passou para Rust na fase 1
(`src-tauri/crates/api/src/services/pomodoro/`).

| Comportamento | Hoje | Depois |
| --- | --- | --- |
| Iniciar, pausar, pular e reiniciar pela bandeja | Electron | processo residente, com o mesmo menu |
| Anel de progresso e minutos restantes | Electron | processo residente |
| Notificação ao concluir | Electron | processo residente, via D-Bus |
| Som ao concluir | só toca se existir uma janela, mesmo oculta | toca sempre |
| Fechar a janela com o timer ativo | oculta a janela e mantém o renderer | encerra o Electron; o timer segue |
| O Electron trava | o timer se perde | o timer segue |
| Idioma do menu após iniciar com o sistema | idioma do sistema até abrir uma janela | idioma escolhido em Settings, salvo em disco |

**O ponto que exige cuidado é o som.** Ele é sintetizado no renderer
(`web/src/lib/chime.ts`). Se nada fosse feito, o som sumiria com a janela fechada.
Isso já acontece hoje quando o app inicia oculto e o timer começa pela bandeja: a
notificação aparece, mas não há janela para tocar o som.

Solução: gerar as mesmas duas notas (880 Hz e 1318,5 Hz) em um WAV incluído no pacote,
tocado pelo processo residente com `pw-play` ou `paplay`. Sem nenhum dos dois, a
notificação leva a dica `sound-file`; o GNOME 50 daqui anuncia suporte a som. O renderer
deixa de tocar o som no Linux, para não duplicar.

**Suspensão do computador.** O relógio monotônico para durante a suspensão. O timer
em Rust compara a hora real a cada segundo enquanto está rodando, então conclui logo
ao acordar, como hoje.

## Arquitetura

```text
life-board-app (Rust, residente)
├── API axum + SQLite + sincronização do Google   (crate atual, no mesmo processo)
├── timer do Pomodoro, bandeja, notificações, som
├── atalho global, instância única, verificação de atualização
└── life-board-window (Electron)   só enquanto há janela
    └── janelas, captura, seletor de pasta, diálogos, instalação de atualização
```

- O executável principal passa a ser o processo residente, **com o nome atual**
  (`life-board-app`). O binário do Electron vira `life-board-window`. Assim, o
  autostart, o `.desktop` e o reinício feito pela 1.5.x continuam apontando para o
  lugar certo.
- O processo residente inicia o Electron como filho. Os dois trocam linhas JSON por
  stdin e stdout, como Electron e API já fazem hoje, com os papéis invertidos.
- Os comandos de controle **não** entram na API HTTP. Ela não tem autenticação e
  aceita a origem `null`, então uma página local poderia controlar o app.
- A instância única usa um socket Unix com permissão `0600` em `$XDG_RUNTIME_DIR`,
  um por pasta de dados. Uma segunda execução pede "abrir janela" e termina.
- O `preload.ts` e o React mantêm o contrato `window.desktop`. O processo principal do
  Electron só repassa as chamadas.
- No Windows e no macOS o Electron continua sendo o processo principal, com a bandeja
  atual. O timer em Rust é compartilhado, para não haver duas implementações.

### Para onde vai cada parte

| Hoje em `desktop/src/` | Destino no Linux |
| --- | --- |
| `pomodoro-timer.ts`, `pomodoro.ts` | Rust, em todos os sistemas |
| `tray.ts`, `tray-icon.ts`, `tray-host.ts` | Rust (StatusNotifierItem) |
| `notifications.ts` | Rust (`org.freedesktop.Notifications`) |
| `login-item.ts`, `startup-settings.ts`, `app-lifecycle.ts` | Rust |
| `secret-key.ts` | Rust; o Electron só migra a chave e mostra diálogos |
| atalho de `capture-window.ts` | Rust; a janela de captura fica no Electron |
| verificação diária de `app-updates.ts` | Rust; download e instalação ficam no Electron |
| `gpu-release.ts` | desnecessário no Linux: o Electron inteiro encerra |
| `window-state.ts`, `directory-picker.ts`, `external-links.ts` | Electron |

## O que já foi verificado

Nesta máquina (Ubuntu, GNOME 50.1, Wayland), com perfis temporários:

- O Electron empacotado abre com o binário renomeado para `life-board-window`, iniciado
  por outro executável chamado `life-board-app`.
- No AppImage, abrir pela bandeja leva 0,6 s na mediana e 1,6 a 1,8 s na primeira vez ou
  com o cache frio. Hoje leva 0,24 s e 0,5 a 0,8 s.
- A montagem do AppImage continua de pé depois que o Electron encerra.
- O host da bandeja e o portal `GlobalShortcuts` (versão 1) estão disponíveis.

## Fases

Cada fase é um PR. Da 3 em diante, o novo modo fica atrás de
`LIFE_BOARD_RESIDENT=1` até a fase 6. Assim, a `main` continua publicável.

### Fase 0: MVP e decisão (feita)

O crate `src-tauri/crates/resident` tem API, bandeja, timer e notificação. Ele usa um
perfil separado (`~/.config/life-board-app-mvp`), recusa o perfil real e só entra no pacote
gerado por `npm run package:linux:resident`.

- [x] Até 60 MB de PSS somando todos os processos, sem janela, após 10 minutos: 17,7 MB.
- [x] Janela visível em até 1,5 s pela bandeja: mediana de 0,61 s, pior caso de 1,63 s.
- [x] A montagem do AppImage continua de pé depois que o Electron encerra.
- [ ] A janela aberta pela bandeja recebe foco no Wayland (sessão real).
- [ ] O ícone e o agrupamento na dock continuam corretos (sessão real).

O atalho global pelo portal passou para a fase 4.

### Fase 1: timer em Rust (feita)

- [x] Os casos do TypeScript (fases, ciclo, pausa longa, virada do dia, limites e auto
  start) viraram os testes de `timer.rs`, rodados em `UTC` e `America/Sao_Paulo`.
- [x] Estado, `pomodoro.json` e `pomodoro-update.json` ficam no crate da API, com os
  mesmos formatos.
- [x] O Electron envia comandos e recebe estados pelo
  [protocolo do sidecar](backend.md#protocolo-do-sidecar); não sobrou lógica de timer
  em TypeScript.
- [x] O processo residente usa o mesmo serviço e não tem timer próprio. A janela que ele
  abre controla esse timer pelas mesmas mensagens, no stdin e no stdout dela.

Pode ser publicada sozinha; ainda não economiza memória.

### Fase 2: chave dos segredos (feita)

Só o Electron decifra `secret.key.enc`, com `safeStorage`. O processo residente
precisa da chave antes de iniciar a API. Veja [Backend](backend.md#chave-dos-segredos-no-processo-residente).

- [x] Guardar uma cópia da chave em um item próprio no chaveiro do sistema (Secret
  Service), com o SHA-256 do `secret.key.enc` de origem.
- [x] Sem cópia válida, abrir o Electron uma vez, sem janela (`--export-secret-key`), para
  decifrar e entregar a chave pelo stdout, nunca por argumento, ambiente, arquivo ou log.
- [x] **Nunca** criar uma chave no processo residente. Um perfil novo também passa pelo
  Electron, que cria o `secret.key.enc`.
- [x] Manter `secret.key.enc` intacto, para permitir voltar à versão anterior.
- [x] Com o chaveiro bloqueado ou ausente, o Electron mostra o diálogo ou o erro de hoje.
- [x] Remover o `mvp.key` em texto puro do MVP.

### Fase 3: processo residente, bandeja e janelas (feita, falta a sessão real)

Detalhes em [Arquitetura](arquitetura.md#processo-residente-e-janela).

- [x] Bandeja com o mesmo menu (agora com **Abrir Pomodoro**), anel, dica e textos em
  português e inglês, com o idioma salvo em `resident-settings.json`.
- [x] Notificações cujo clique abre a rota, inclusive com o Electron fechado, e que
  repassam o token de ativação.
- [x] Som de conclusão pelo processo residente, uma só vez, e não quando está desligado.
- [x] Abrir, focar e encerrar o Electron pelo canal de controle (`open`, `quit`), com a
  segunda execução como reserva quando o foco é recusado.
- [x] Regras de fechamento: continua com "segundo plano" ligado ou com um Pomodoro ativo;
  caso contrário, encerra tudo.
- [x] Se o Electron cair, a bandeja e o timer continuam e **Abrir** o inicia de novo. Se o
  processo residente cair, o Electron avisa e encerra.
- [x] Opções de inicialização e o item de autostart no processo residente.
- [ ] Foco da janela, ícone na dock, clique na notificação e som no GNOME Wayland (sessão
  real, fora da sessão sem tela).
- [ ] Memória sem janela até 60 MB e abertura pela bandeja com mediana de até 1,5 s, com
  `desktop/scripts/resident-benchmark`.

### Fase 4: atalho e captura rápida (implementada)

- No Wayland, o processo residente usa o portal de atalhos. A integração do AppImage
  com o desktop deve instalar `dev.nathanmota.lifeboard.desktop` para o portal
  reconhecer o aplicativo. No X11, o processo registra `Ctrl+Shift+Space` diretamente.
- As Configurações exibem a combinação informada pelo sistema, ou **Nenhum** quando o
  atalho está indisponível.
- A captura reaproveita o Electron se a janela principal estiver aberta e atualiza a
  Caixa de entrada ao salvar. Quando só a captura está aberta, fechá-la encerra o
  Electron e mantém o processo residente disponível para o próximo atalho.
- Em uma sessão GNOME 50.1 isolada, a captura de desenvolvimento recebeu foco sobre
  outro app em tela cheia. Com o renderer aquecido, a mediana de quatro aberturas
  cronometradas foi de cerca de 0,48 s. Após fechar a captura, o residente ficou entre
  28 e 31 MiB de PSS. Falta repetir as medições no AppImage.

### Fase 5: atualizações (2 a 3 dias)

- [x] O processo residente lê `latest-linux.yml`, mantém o histórico e notifica
  sem precisar abrir uma janela.
- [x] A aba Atualizações encaminha a verificação manual ao residente. Download,
  verificação dos artefatos e instalação continuam no Electron.
- [x] Após instalar, o Electron pede o reinício. O residente salva o timer, encerra
  a janela e a API, libera o socket e reabre pelo caminho instalado.
- [ ] Validar com pacotes reais a passagem da 1.5.1 para o residente e entre
  versões residentes, em AppImage e DEB, seguindo o
  [roteiro com pacotes controlados](atualizacoes.md#processo-residente-no-linux).

### Fase 6: empacotamento, testes e ativação (implementada)

- [x] `after-pack.cjs` instala o processo residente por padrão em `linux-x64` e valida
  ambos os executáveis (`life-board-app` e `life-board-window`) como ELF x64 executáveis.
- [x] Perfil real (`~/.config/life-board-app`) ativado por padrão, com proteção contra
  execução simultânea com a 1.5.x (`SingletonLock`/`SingletonSocket`, ignorando bloqueios
  órfãos de queda).
- [x] Canal de teste sob a feature `e2e` (`LIFE_BOARD_E2E_CONTROL`) e suíte Playwright
  dedicada em `e2e/resident.spec.ts` (mantendo a suíte atual do Electron intacta).
- [x] `smoke-deb.sh`, `release-checks.mts`, `desktop/electron-builder.yml`
  (`pipewire-bin | pulseaudio-utils`), `ci-cache.yml`, `build-linux.yml` e documentação
  atualizados; `LIFE_BOARD_RESIDENT` e `package:linux:resident` removidos.
- [ ] Validações finais em sessão real GNOME Wayland, medição com `resident-benchmark`
  contra a 1.5.1 e workflows de E2E/empacotamento no CI.

**Total estimado das fases 1 a 6: 13 a 19 dias de trabalho.**

## Riscos

| Risco | Impacto | Como tratar |
| --- | --- | --- |
| Perder a chave dos segredos na migração | GitHub e Google desconectados | Fase 2: nunca recriar, manter o arquivo antigo, testar com um perfil da 1.5.1 |
| Desmontagem do AppImage com o app ativo | o processo residente cai | não ocorreu em mais de 25 ciclos do MVP |
| Atualização da 1.5.x não reinicia | o app não volta após atualizar | manter o nome do executável; teste dedicado na fase 5 |
| Janela abre sem foco no Wayland | o GNOME só avisa que a janela está pronta | token de ativação; critério da fase 0 |
| Portal pede permissão para o atalho | um diálogo a mais no primeiro uso | aceitar; o app funciona sem o atalho |
| Versões diferentes dos dois processos | falha de comunicação | os dois vão no mesmo pacote e conferem a versão ao conectar |
| Duas formas de rodar o app (Linux e os demais) | mais manutenção | timer compartilhado; só Linux é distribuído hoje |

## Como voltar atrás

Reinstalar a versão anterior (1.5.x) continua funcionando porque o banco, `pomodoro.json`,
`pomodoro-update.json`, `startup-settings.json`, `updates.json` e `secret.key.enc`
mantêm local e formato.

## Critérios de aceite

- [ ] Memória na bandeja dentro da meta, com e sem Pomodoro ativo.
- [ ] Todos os itens da tabela do timer conferidos no app instalado.
- [ ] Som de conclusão com a janela aberta, fechada e após iniciar com o sistema.
- [ ] Um perfil da 1.5.1 abre com GitHub e Google ainda conectados.
- [ ] Atualização da 1.5.x concluída em AppImage e DEB, com um timer em andamento.
- [ ] Verificação completa do `AGENTS.md` aprovada.
