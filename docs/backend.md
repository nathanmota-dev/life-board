# Backend

[← Guia da documentação](guide.md)

A API fica em `src-tauri/crates/api`, em Rust (axum + rusqlite), e segue uma MVC
reduzida. O contrato HTTP e o formato do banco estão em
[`CONTRACT.md`](../src-tauri/crates/api/CONTRACT.md).

- `src/dto/`: validação de body, query e params de cada módulo.
- `src/controllers/`: rotas; validam a entrada com o DTO e chamam o service.
- `src/services/`: regras de negócio e acesso ao banco.
- `src/db/schema/`: tabelas SQLite; `migrations/` guarda as migrations.
- `src/plugins/`: CORS e o hook de autenticação.

Módulos: tasks, thoughts, links, goals (com milestones), calendar, mood,
habits, stats, github, google e file-boards. Todas as rotas usam o prefixo `/api`.

O banco `life-board.db` e os uploads ficam na pasta de dados do Electron
(`~/.config/life-board-app/` no Linux). As migrations rodam sempre que a API
inicia.

A pasta dos uploads pode ser trocada em Configurações > Arquivos
(`/api/settings/files`). A escolha fica na tabela `app_settings`, e os arquivos
vão para `<pasta>/life-board-app/uploads`. Ao trocar de pasta, a API copia todos
os arquivos para a nova, salva a escolha e só então apaga os antigos. Se alguma
cópia falhar, nada muda. Apagar um board ou um arquivo remove as linhas do banco
e os arquivos do disco de vez.

O token do GitHub e o refresh token do Google Agenda são salvos cifrados com
AES-256-GCM. O cliente OAuth do Google vem embutido no build (veja
[Google Agenda](google-agenda.md#cliente-oauth-embutido)). A chave fica em
`secret.key.enc`, protegida pelo chaveiro do sistema via `safeStorage` do
Electron (libsecret/KWallet no Linux, Keychain no macOS, DPAPI no Windows). O
processo principal abre a chave e a envia ao backend por uma linha no stdin, nunca
por variável de ambiente ou argumento. No
Linux, o app não inicia sem um chaveiro de verdade, para não cair no modo
`basic_text`. Quando a chave é trocada (`resetSecrets`), a API apaga
`github_settings` e `google_settings`, que só guardam esses segredos e o que
depende deles; o resto do perfil fica. O processo residente guarda uma cópia
dela no chaveiro; veja [Chave dos segredos no processo residente](#chave-dos-segredos-no-processo-residente).

A conexão com o Google usa OAuth 2.0 com PKCE (`S256`), com o crate `oauth2` sobre
o `reqwest` do workspace. O login abre no navegador padrão, e o Google devolve o
navegador para a própria API em `http://127.0.0.1:<porta>/api/google/oauth/callback`,
a porta em que ela está escutando. O fluxo pendente (`state`, verificador PKCE,
validade de 10 minutos) e o access token ficam só na memória. Veja
[Google Agenda](google-agenda.md).

Ainda não há login. Só `/api/health` e o retorno do OAuth do Google
(`/api/google/oauth/callback`, chamado pelo navegador) são públicas; as demais rotas passam pelo
`Authenticator` de `src/plugins/auth.rs`, que hoje libera tudo. Quando a
autenticação chegar, basta implementar esse trait.

O React recebe a URL da API com `window.desktop.getApiBaseUrl()`.

## Protocolo do sidecar

O Electron inicia o binário `life-board-api` e conversa com ele por linhas JSON,
uma mensagem por linha, no stdin e no stdout (`src/server.rs`). O stderr fica só
para os logs.

1. O Electron envia `{"type":"secret-key","key":"<base64>","resetSecrets":false}`.
2. A API migra o banco, começa a escutar e responde `{"type":"ready","url":"http://127.0.0.1:<porta>"}`,
   seguido do primeiro `pomodoro-state`.
3. Daí em diante, a API atende as mensagens do Pomodoro (abaixo). Uma linha
   desconhecida ou inválida vai para o log, sem o conteúdo, e é ignorada.
4. Quando o Electron fecha o stdin, ou sai, a API encerra.

O processo residente fala as mesmas mensagens do Pomodoro com a janela que ele abre, e
acrescenta as do shell; veja o [canal de controle](arquitetura.md#processo-residente-e-janela).

O timer do Pomodoro roda dentro da API (`src/services/pomodoro/`): `timer.rs` tem a
máquina de estados em funções puras, e `service.rs` guarda o estado, salva os
arquivos e conclui as fases. Os comandos **nunca** passam pela API HTTP, que não tem
autenticação e aceita a origem `null`.

| Direção | Mensagem | Campos |
| --- | --- | --- |
| Electron → API | `pomodoro-dispatch` | `id`, `command` (`start`, `pause`, `toggle`, `reset`, `skip`, `select-phase`) |
| Electron → API | `pomodoro-update-settings` | `id`, `patch` (configurações parciais) |
| Electron → API | `pomodoro-preserve-update` | `id` |
| Electron → API | `pomodoro-cancel-update` | `id` |
| API → Electron | `pomodoro-reply` | o mesmo `id`, e `state` ou `error` |
| API → Electron | `pomodoro-state` | `state`, a cada mudança |
| API → Electron | `pomodoro-completed` | `phase`, `next`, `sound`, logo depois do `pomodoro-state` da nova fase |

O `state` tem o formato de `web/src/types/pomodoro.ts`. Um comando inválido não muda
nada, mas recebe a resposta com o estado atual. As configurações são limitadas como
antes: foco de 1 a 180 minutos, pausa curta de 1 a 60, pausa longa de 1 a 90, pausa
longa a cada 2 a 8 sessões e meta diária de 1 a 24.

Os arquivos continuam os da 1.5.1, na pasta de dados:

- `pomodoro.json`: configurações, estatísticas do dia e ciclo, salvos a cada mudança.
  Se faltar ou estiver corrompido, valem os padrões. Um timer em andamento volta
  parado depois de um reinício normal.
- `pomodoro-update.json`: o timer em andamento ou pausado, gravado só antes de uma
  atualização reiniciar o app (`pomodoro-preserve-update`). A API o lê uma vez ao
  iniciar, valida com os mesmos limites e o apaga. Se ele não puder ser gravado, a
  atualização falha com `storage` e o app não reinicia.

Enquanto o timer roda, a API compara o relógio real uma vez por segundo, então uma
fase que terminou com o computador suspenso conclui logo ao acordar. Parado ou
pausado, não há tick: a API só acorda na meia-noite local para começar as
estatísticas de um novo dia, que também viram em qualquer comando. Com a feature
`e2e`, o relógio segue o da suíte Playwright (`src/clock.rs`).

## Chave dos segredos no processo residente

O processo residente (`src-tauri/crates/resident`, só no Linux e só no pacote de
`npm run package:linux:resident`) inicia a API antes de existir qualquer Electron, então
precisa da chave sozinho. O `secret.key.enc` continua sendo a fonte da verdade: só o
Electron cria, lê ou redefine esse arquivo, e a versão anterior continua abrindo o perfil.

- **Cópia.** O processo residente guarda uma cópia da chave em um item próprio do
  chaveiro, pela API Secret Service (`src/linux/secret_service.rs`). Os atributos
  identificam o app e a pasta do perfil, então dois perfis nunca dividem uma chave. O
  segredo do item é o SHA-256 do `secret.key.enc` de onde a chave veio, seguido da chave.
- **Hash.** A cada início, o processo lê o `secret.key.enc` e compara o hash. Se bater,
  usa a cópia e o Electron não é iniciado. Se o item não existir, estiver corrompido ou o
  arquivo tiver mudado (por exemplo, a 1.5.1 redefiniu a chave), a cópia é ignorada.
- **Exportação.** Sem cópia válida, o processo roda `life-board-window
  --export-secret-key` uma vez, sem janela, API, bandeja nem atualizador
  (`desktop/src/secret-key-export.ts`). O Electron usa o mesmo `openSecretKey`, com o
  diálogo de recuperação, e responde com uma linha JSON no stdout, no formato
  `secret-key` do sidecar (`key`, `resetSecrets`). Os códigos de saída separam sucesso
  (0), o usuário sair (3), a falta de chaveiro (4) e outras falhas. Depois o processo
  salva a cópia; se salvar falhar, ele só registra o erro e exporta de novo no próximo
  início.
- **Perfil novo.** Segue o mesmo caminho: o Electron cria o `secret.key.enc` e o
  `secret.key.reset`. O processo residente nunca cria uma chave. O `mvp.key` do MVP é
  apagado.
- **Redefinição.** O `secret.key.reset` mantém o significado. O processo só o apaga
  depois que a API iniciou e já descartou os segredos antigos.
- **Chaveiro bloqueado ou ausente.** Um chaveiro bloqueado mostra o pedido de senha do
  próprio chaveiro. Sem chaveiro, ou se o usuário sair do diálogo, nenhuma chave é criada e
  o processo encerra sem iniciar a API.
- **Exposição.** A mesma de hoje: a chave do Chromium também fica no chaveiro da sessão,
  legível pelos programas do próprio usuário depois de desbloqueado. A cópia usa a sessão
  `plain` do Secret Service, então passa pelo barramento da sessão como a chave do
  Chromium. Ela nunca vai para argumentos, variáveis de ambiente, arquivos temporários ou
  logs, e as cópias em memória são zeradas depois do uso.

## Migrations

As migrations ficam em `src-tauri/crates/api/migrations/` e são embutidas no
binário em tempo de compilação, na ordem de `meta/_journal.json`. Não há
`drizzle-kit`. Os snapshots de `meta/` antigos ficam só como histórico. O formato
de registro em `__drizzle_migrations` continua igual ao das versões em Node, para
os perfis existentes seguirem migrando.

Para alterar o banco:

1. Crie `migrations/<índice>_<nome>.sql`, com `--> statement-breakpoint` entre os
   comandos. Nunca edite uma migration já lançada: o hash do arquivo fica salvo no
   perfil do usuário.
2. Acrescente a entrada em `migrations/meta/_journal.json`, com o mesmo `tag`,
   o próximo `idx` e um `when` maior que o de todas as anteriores, em milissegundos.
   Só roda a migration cujo `when` é maior que o da última aplicada.
3. Ajuste as tabelas em `src/db/schema/`.
4. Adicione em `tests/suite/db/` um teste que abre um perfil existente, aplica a
   migration e confere que os dados antigos continuam lá, como em
   `goals_migration.rs`.

## Testes

`npm run test:rust` roda a suíte de `tests/suite`, traduzida dos testes da API Node.
Os testes golden comparam as respostas com as gravadas da API Node 1.1.2 em
`tests/fixtures/` (perfil `node-1.1.2.db`, respostas dos GETs, segredos selados
com uma chave de teste e a lista das rotas). Esses arquivos estão congelados: a
API Node não existe mais para regravá-los.

Comandos: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`npm run test:rust` e `npm run test:coverage`.
