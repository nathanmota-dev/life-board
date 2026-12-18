# Arquitetura do app

[← Guia da documentação](guide.md)

O Life Board é um app desktop com Electron, Vite, React, TypeScript,
Tailwind CSS 4 e shadcn/ui. O backend usa Rust, axum e SQLite.
Os caminhos abaixo são relativos à raiz do repositório.

## Estrutura

- `desktop/src/main.ts`: janela e ciclo de vida do Electron.
- `desktop/src/preload.ts`: APIs disponibilizadas para o React via `contextBridge`.
- `desktop/src/backend.ts`: inicia o binário `life-board-api`, que sobe a API
  numa porta livre em `127.0.0.1`, avisa o processo principal com uma linha no
  stdout e encerra quando o app fecha o stdin. As linhas seguintes, nos dois
  sentidos, controlam o Pomodoro (veja o [protocolo do sidecar](backend.md#protocolo-do-sidecar)).
- `desktop/src/pomodoro.ts`: cliente do timer, que roda na API. Guarda o último
  estado recebido para a bandeja e as regras da janela, repassa os comandos das
  janelas e da bandeja e mostra a notificação ao fim de cada fase.
- `desktop/src/resident.ts`: cliente do processo residente (veja
  [Processo residente e janela](#processo-residente-e-janela)). É usado por padrão nos
  pacotes Linux; no desenvolvimento (`npm run dev`), Windows e macOS, o Electron segue
  como processo principal.
- `src-tauri/crates/api/`: backend em Rust + SQLite (veja [Backend](backend.md)).
- `src-tauri/crates/resident/`: processo residente do Linux, com API, timer, bandeja,
  notificações, som, regras de janela e opções de inicialização.
- `web/src/main.tsx`: entrada React e layout compartilhado com sidebar e cabeçalho.
- `web/src/router.ts`: TanStack Router, layout `sidebar` e rota `/dashboard`.
- `web/src/routes/dashboard.tsx`: conteúdo da página Dashboard.
- `web/src/components/app-sidebar.tsx`: sidebar personalizada sobre o shadcn/ui.
- `web/src/components/ui/`: componentes do shadcn/ui.
- `web/src/index.css`: Tailwind e tema claro.
- `electron.vite.config.mts`: configuração do main, preload e frontend Vite.

As rotas usam hash history para funcionar também com `file://` no Electron
compilado. A entrada `/` redireciona para `/dashboard`. Os módulos ficam na
sidebar, com Settings no rodapé. A busca encontra as páginas pelo nome
traduzido ou pelo caminho. Os novos arquivos React seguem kebab-case.

O React não acessa o Node diretamente. Para novas funcionalidades, exponha
métodos específicos no preload e registre os handlers no processo principal.
Como exemplo, `window.desktop.getVersion()` retorna a versão do app.

## Pages: onde ficam as páginas

A API `/api/pages` guarda uma árvore de pastas e páginas em markdown. O SQLite
(tabela `pages`) guarda só os metadados: título, pasta pai, tamanho e o
`storage_path`, como um app guarda a chave de um objeto no S3. O texto de cada
página é o arquivo `<id da página>.md`, num diretório plano:
`<pasta de dados>/pages` por padrão, ou `<pasta escolhida>/life-board-app/pages`
quando há uma pasta em Settings → Files, ao lado de `uploads`. Trocar essa pasta
move uploads e páginas juntos, tudo ou nada.

A árvore **não** é espelhada em disco. Pastas existem só no SQLite, e renomear
ou mover uma página ou pasta só altera o banco, então um título nunca precisa
ser um nome de arquivo válido e nenhum título ou `folderPath` forma um caminho.
Todo caminho em disco passa por `FileStorageService::resolve`.

Salvar escreve `<id>.md.tmp` e renomeia sobre `<id>.md`, para que uma queda não
deixe uma página pela metade. Na inicialização, os `*.md.tmp` que sobraram são
removidos. Excluir é permanente: a pasta, tudo dentro dela e os arquivos.

## Processo residente e janela

Nos pacotes Linux (DEB e AppImage gerados por `npm run package:linux`), o executável
principal é o processo residente em Rust (`life-board-app`), e o Electron vira
`life-board-window`, que roda **apenas enquanto há uma janela aberta**. Ele usa o perfil
real (`~/.config/life-board-app`, ou o `--user-data-dir` informado) e verifica antes de
abrir o banco se uma instância anterior (1.5.x) do Electron mantém o bloqueio
`SingletonLock` ativo; se sim, avisa o usuário e encerra sem tocar nos dados (bloqueios
órfãos de uma queda anterior são ignorados). O desenvolvimento local (`npm run dev`),
o Windows e o macOS continuam com o Electron como processo principal.

| Parte | Quem cuida |
| --- | --- |
| API, timer do Pomodoro, bandeja (anel e menu), notificações, som | processo residente |
| Idioma do menu e das notificações | processo residente, salvo em `resident-settings.json` |
| Iniciar com o sistema e segundo plano | processo residente (`startup-settings.json` e o `.desktop` de autostart) |
| Janela, diálogos, seletor de pasta | Electron |

**Canal de controle.** O residente inicia o Electron como filho e os dois trocam linhas
JSON, uma mensagem por linha, no stdin e no stdout do filho, como Electron e API já
fazem. **Nunca pela API HTTP**: ela não tem autenticação e aceita a origem `null`, então
uma página local poderia controlar o app. Linhas inválidas vão para o log, sem o
conteúdo, e são ignoradas; uma linha com mais de 64 KiB é descartada sem ser
guardada na memória. Os pedidos levam um `id` numérico.

| Direção | Mensagem | Campos |
| --- | --- | --- |
| residente → janela | `open` | `route` e `activationToken`, opcionais |
| residente → janela | `pomodoro-state`, `pomodoro-completed`, `pomodoro-reply` | as do [protocolo do sidecar](backend.md#protocolo-do-sidecar); em `pomodoro-completed`, `sound` é sempre `false` |
| residente → janela | `startup-settings` | `id` e `settings`, ou `error` |
| residente → janela | `quit` | |
| janela → residente | `hello` | `version`, a primeira linha |
| janela → residente | `pomodoro-dispatch` e as demais | as do protocolo do sidecar |
| janela → residente | `set-language` | `language` (`pt` ou `en`) |
| janela → residente | `notification-show` | `title`, `body`, `route`, `silent` |
| janela → residente | `startup-settings-get`, `startup-settings-update` | `id`, e `patch` no segundo |
| janela → residente | `focus-refused` | |
| janela → residente | `quit` | encerra o app inteiro, não só a janela |

O `hello` leva a versão do canal (`PROTOCOL_VERSION` em `control.rs`, igual a
`RESIDENT_PROTOCOL_VERSION` em `resident.ts`). Uma janela de outra versão é fechada com
um erro no log, e o residente continua. O `preload.ts` e o React mantêm o contrato
`window.desktop`: os módulos `pomodoro.ts`, `notifications.ts`, `startup-settings.ts` e
`locale.ts` só repassam as chamadas, pelos mesmos canais IPC.

**Janelas.** Se a janela já existe, o residente envia `open`. O Electron define
`XDG_ACTIVATION_TOKEN` com o token e traz a janela à frente; se após 1,5 s ela não tiver
o foco (o Wayland pode recusar), envia `focus-refused` e o residente faz a segunda
execução do Electron, que leva o token, pede o foco à primeira e encerra. Sem janela, o
residente inicia o Electron com `--open-route=<rota>`, para a primeira tela já ser a
certa, e o token no ambiente.

**Fechar a janela.** O Electron sempre encerra. O residente continua se **Continuar em
segundo plano** está ligado ou se há um Pomodoro em execução ou pausado; senão, encerra
também. Se o Electron cai (sinal ou código diferente de zero), a bandeja e o timer
seguem e **Abrir** inicia outro. **Sair** na bandeja fecha a janela primeiro, salva o
timer e para a API. Se o residente morre, o stdin do Electron fecha: ele mostra um
aviso e encerra, porque a API se foi.

**Notificações e som.** O residente usa `org.freedesktop.Notifications`, com as rotas
permitidas e os limites de `notifications.ts` (título 120, texto 400). O clique na
notificação (ação `default`) abre a rota, iniciando o Electron se preciso, e repassa o
token do sinal `ActivationToken`. O som de conclusão são as mesmas duas notas de
`web/src/lib/chime.ts` (880 Hz e 1318,5 Hz), geradas como WAV em
`$XDG_RUNTIME_DIR/life-board-chime.wav` e tocadas com `pw-play` ou `paplay`. Sem nenhum
dos dois, a notificação leva o arquivo na dica `sound-file`. Com o som desligado em
Settings, nada toca.

**Inicialização.** O residente grava o mesmo `dev.nathanmota.lifeboard.desktop` do
Electron (`$XDG_CONFIG_HOME/autostart`), apontando para o AppImage quando há
`APPIMAGE`. Nos testes, use sempre um `XDG_CONFIG_HOME` temporário: o app instalado usa
o mesmo arquivo.

## Inicialização e segundo plano

Em Settings → General → Inicialização e segundo plano, as duas opções começam
desativadas. Iniciar com o sistema registra o app no login do Windows/macOS ou
em `$XDG_CONFIG_HOME/autostart/dev.nathanmota.lifeboard.desktop` no Linux
(por padrão, `~/.config/autostart/`). O app inicia oculto na bandeja. No Linux,
o registro aponta para o AppImage instalado, não para sua montagem temporária.
Se o item for removido ou desativado no sistema, a opção reflete essa mudança.

Continuar em segundo plano faz o fechamento da janela destruí-la, liberando a
memória do renderer, enquanto o app, a API e a bandeja continuam ativos; use o
ícone instalado ou Abrir no menu da bandeja para reabrir e Sair para encerrar o
app. Abrir novamente cria outra janela com o tamanho, a posição e a
maximização salvos, na tela inicial ou na rota pedida pela notificação ou pela
bandeja. A interface é recarregada e busca os dados atuais; texto não salvo em
formulários é perdido. O app mantém uma única instância por perfil, inclusive
quando a janela já está visível. Uma nova execução com `--hidden` não traz a
janela à frente.
Um pomodoro em execução ou pausado sempre mantém o app em segundo plano,
mesmo com essa opção desativada. O timer roda na API, que continua contando sem
janela; a janela é apenas ocultada porque o som de conclusão ainda é tocado pelo
renderer, e reabrir reutiliza a mesma tela.
Sem ele e com a opção desativada, fechar a janela encerra o app em todos os
sistemas. As preferências ficam em `startup-settings.json` na pasta de dados do
Electron.

O processo principal também mantém um único serviço de atualizações, com histórico durável, notificações, download verificado e instalação explícita para DEB/AppImage. Consulte [Atualizações](atualizacoes.md).
