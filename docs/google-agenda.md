# Google Agenda

[← Guia da documentação](guide.md)

O Life Board se conecta ao Google Agenda com OAuth 2.0, usando o cliente OAuth do
próprio Life Board (um cliente do tipo **App para computador** no Google Cloud). O
usuário não cria nem cola credenciais: em **Configurações > Google Agenda**, basta
clicar em **Conectar Google Agenda**.

Depois de conectada, os eventos da agenda principal aparecem no Calendário do Life
Board e se mantêm atualizados (veja [Importação dos eventos](#importação-dos-eventos)).
Eles podem ser editados no Life Board, e as mudanças voltam para o Google (veja
[Envio dos eventos](#envio-dos-eventos)).

## Cliente OAuth embutido

O ID e a chave secreta do cliente entram no binário da API na compilação, pelas
variáveis `LIFE_BOARD_GOOGLE_CLIENT_ID` e `LIFE_BOARD_GOOGLE_CLIENT_SECRET`
(`GoogleCredentials::built_in()`, com `option_env!`). Eles não ficam no repositório.
Para um cliente do tipo App para computador, o Google não trata a chave secreta como
confidencial, mas ela continua fora do código para não ser copiada por outros
projetos.

- **Build local**: exporte as duas variáveis antes de `npm run dev`, `npm run build`
  ou `npm run package:linux`. O Cargo recompila a API quando elas mudam.

  ```bash
  export LIFE_BOARD_GOOGLE_CLIENT_ID="<id>.apps.googleusercontent.com"
  export LIFE_BOARD_GOOGLE_CLIENT_SECRET="<chave secreta>"
  npm run dev
  ```

- **Release**: o workflow **Build Linux** lê os secrets de repositório
  `LIFE_BOARD_GOOGLE_CLIENT_ID` e `LIFE_BOARD_GOOGLE_CLIENT_SECRET` no passo de
  empacotamento. Pull requests não recebem os secrets, então os pacotes de PR saem
  sem o Google Agenda.
- **Sem as variáveis**, o build funciona normalmente, mas `GET /api/google/status`
  responde `available: false`, as Configurações mostram que o Google Agenda não está
  disponível nesta versão, e `POST /api/google/connect` responde
  `400 missing_credentials`.
- **E2E**: com a feature `e2e`, `LIFE_BOARD_E2E_GOOGLE_CLIENT_ID` e
  `LIFE_BOARD_E2E_GOOGLE_CLIENT_SECRET` substituem o cliente em tempo de execução;
  `e2e/support/main.cjs` passa o cliente sintético que o Google falso aceita.

### Configuração no Google Cloud

Feita uma vez, no projeto do Life Board:

1. Em **APIs e serviços > Biblioteca**, ative a **Google Calendar API**. Sem ela, o
   login funciona, mas a sincronização falha com `google_unavailable`.
2. Em **Google Auth Platform**:
   - **Branding**: nome, logo, página inicial, política de privacidade e termos em
     `lifeboard.nathanmota.dev`, com o domínio `nathanmota.dev` autorizado;
   - **Público-alvo**: tipo **Externo**, status **Em produção**. No status **Em
     teste**, o Google expira o refresh token depois de 7 dias;
   - **Acesso a dados**: adicione `https://www.googleapis.com/auth/calendar.events`
     (escopo sensível), `openid` e `.../auth/userinfo.email` (o escopo `email`). Os
     dois últimos não são sensíveis: não mudam a verificação nem o limite de usuários;
   - **Clientes**: um cliente **App para computador**, cujo ID e chave secreta vão
     para as variáveis acima.
3. Em **Central de verificação**, envie o app para a verificação do escopo sensível.
   Até a aprovação, o login mostra "O Google não verificou este app", e o usuário
   continua em **Avançado > Acessar Life Board (não seguro)**. Apps não verificados
   com escopo sensível ficam limitados a 100 usuários.

## Conectar a conta

1. No Life Board, abra **Configurações > Google Agenda**.
2. Clique em **Conectar Google Agenda**. O login abre no seu navegador padrão, onde
   você normalmente já está conectado ao Google: escolha a conta, aprove o acesso e
   mantenha marcada a permissão da agenda.
3. O navegador mostra "Google Agenda conectado" e as Configurações passam a mostrar
   a conta, sem nenhum clique no app.

A página que o navegador mostra no fim, de sucesso ou de erro, sai no idioma do app:
o Life Board manda o idioma em `POST /api/google/connect?language=pt|en`. Sem ele, vale
o primeiro idioma aceito no `Accept-Language` do navegador, e por fim o inglês.

Se você negar o acesso ou desmarcar a permissão da agenda, o navegador mostra uma página de erro e o app volta a
oferecer **Conectar Google Agenda**. O navegador tem até 10 minutos para responder.
Após a aprovação, as Configurações continuam aguardando enquanto o app consulta o
Google e salva a conta. Se as consultas ultrapassarem 30 segundos, o app volta a
oferecer **Conectar Google Agenda**. Você pode cancelar enquanto o app aguarda o
navegador ou o Google.

## Reconectar e desconectar

- **Reconectar** aparece quando o Google deixa de aceitar a autorização salva (por
  exemplo, depois de remover o acesso na sua conta do Google).
- **Desconectar** revoga o acesso no Google, apaga o refresh token e o e-mail e
  **remove os eventos importados**; os eventos criados no Life Board continuam.
  Reconectar é um clique.

## Como funciona

- Fluxo **authorization code com PKCE** (`S256`), para cliente do tipo **App para
  computador**. O app pede os escopos `openid`, `email` e `calendar.events`.
- O e-mail da conta vem do `id_token` que acompanha a troca do código. O app confere
  `iss`, `aud` e `email_verified`, mas não a assinatura: o token chega direto de
  `oauth2.googleapis.com` por TLS, caso em que o OpenID Connect a dispensa. Sem um
  e-mail verificado, a conexão falha com `google_email_unavailable`. O app não lê a
  agenda em si (`GET /calendars/primary`), porque `calendar.events` não dá esse acesso.
- Com mais de um escopo, o Google deixa o usuário aprovar o login e recusar a agenda.
  O app confere o `scope` da resposta e, sem `calendar.events`, trata como
  consentimento negado (`access_denied`).
- O login abre no navegador padrão (`shell.openExternal`), nunca numa janela do
  Electron: o Google bloqueia OAuth em webviews embutidas, e a RFC 8252 recomenda o
  navegador do sistema para apps nativos.
- O Google devolve o navegador para a API local, em
  `http://127.0.0.1:<porta>/api/google/oauth/callback`. O Google aceita qualquer
  porta de loopback para clientes de computador, então a porta aleatória da API
  funciona.
- O refresh token fica cifrado com AES-256-GCM na tabela `google_settings`, como o
  token do GitHub (veja
  [Backend](backend.md)). O access token fica só na memória e é renovado 60 segundos
  antes de expirar.
- Só a agenda **principal** da conta é usada.
- A migration `0012_google_builtin_client` remove de `google_settings` as colunas do
  cliente que o usuário colava antes. Uma conta já conectada continua conectada; se o
  cliente antigo for outro, a renovação do token falha e a sincronização mostra o
  erro; desconecte e conecte de novo.

## Cliente da API do Google Agenda

`services/google_calendar_client.rs` concentra as chamadas à Calendar API v3, como
o cliente do GitHub: o trait `GoogleCalendarApi` permite um fake nos testes,
`with_base_url` aponta para o `wiremock`, e, com a feature `e2e`,
`LIFE_BOARD_E2E_GOOGLE_URL` troca o host pelo servidor falso
`e2e/support/google-server.cjs`. Cada chamada recebe o access token, que só vai no
cabeçalho `Authorization`. O cliente não renova o token nem repete pedidos; quem
decide é a sincronização.

- **Listagem**: `GET /calendars/{id}/events` com `singleEvents=true` (o Google já
  expande os eventos recorrentes em ocorrências), `showDeleted=true`, `timeMin`,
  `timeMax` e `maxResults=250`, seguindo o `nextPageToken` até o fim.
- **Escrita**: `POST` cria, `PATCH` com `If-Match: <etag>` altera e `DELETE` remove.
- **Erros**: `Unauthorized` (401), `Conflict` (412), `Gone` (404 ou 410 ao alterar
  ou remover), `RateLimited` (429 ou 403 `rateLimitExceeded`/`userRateLimitExceeded`),
  `Http` e `Network`.
- **Eventos de dia inteiro**: o Google manda `start.date` e um `end.date`
  **exclusivo**. O Life Board guarda, como o formulário (`valuesToEventInput`) e a
  visão do calendário, a meia-noite local do primeiro dia e a do **último** dia: de
  `2026-10-12` a `2026-10-13` no Google é um dia só, com `startAt == endAt`. As datas
  são lidas no fuso local, qualquer que seja o fuso da agenda no Google.
- **Eventos com horário**: `dateTime` em RFC 3339 com offset, enviado sem
  `timeZone`.
- **Cores**: as 11 cores de evento do Google (`colorId` de "1" a "11") viram hex;
  sem `colorId`, o evento fica com a cor padrão. Na volta, a cor guardada vai para o
  `colorId` mais próximo pela distância RGB, como `colorName` no frontend.
- Convidados, lembretes, anexos e videoconferência não são lidos nem enviados, e
  `linkedTaskIds`/`linkedThoughtIds` ficam só no Life Board.

## Vínculo dos eventos com o Google

A migration `0010_calendar_event_source` acrescenta a `calendar_events` as colunas
que ligam um evento ao Google. Perfis antigos migram com todos os eventos `local` e
as demais colunas `NULL`.

| Coluna | Significado | Na API |
| --- | --- | --- |
| `source` | Onde o evento nasceu: `local` ou `google`. Nunca muda. | `source` |
| `external_id` | Id do evento no Google; `NULL` se não está vinculado. | interno |
| `external_calendar_id` | Id da agenda no Google (o e-mail da agenda principal). | interno |
| `external_etag` | Último `etag` visto, enviado como `If-Match` ao alterar. | interno |
| `external_updated_at` | `updated` do Google, em milissegundos. | interno |
| `external_url` | `htmlLink` do Google, para "Abrir no Google Agenda". | `externalUrl` |
| `recurring_event_id` | `recurringEventId` de uma ocorrência de evento recorrente. | `recurringEventId` |
| `sync_state` | `NULL`, `pending_create`, `pending_update` ou `pending_delete`: o que falta enviar. | `syncState` |

- Um índice único em `(external_calendar_id, external_id)`, só onde `external_id` não
  é `NULL`, impede que uma importação duplique um evento. Outro índice, em
  `sync_state` onde não é `NULL`, serve à fila de envio.
- `createEventBody` e `updateEventBody` não aceitam esses campos: só os serviços de
  sincronização os gravam, com `upsert_external` e `find_by_external`
  (`db/schema/calendar.rs`).
- Os testes golden descartam os quatro campos públicos novos da resposta antes de
  comparar com as gravações da API Node 1.1.2, que continuam intactas.

## Importação dos eventos

`services/google_calendar.rs` (e `google_calendar/import.rs`) lê a agenda principal
e grava os eventos em `calendar_events`, como `services/github/sync.rs` faz com o
GitHub: registra `last_sync_at` ou `last_sync_error` em `google_settings`, e uma
falha no meio não apaga o que já estava salvo.

- **Janela**: do início do dia local de 30 dias atrás até 365 dias à frente. Linhas
  fora da janela ficam como estão.
- **Quando sincroniza**: logo depois de conectar; 10 segundos depois que a API
  inicia, se houver conta conectada; a cada **15 minutos** enquanto o app roda; e em
  **Sincronizar agora**, em Configurações > Google Agenda
  (`POST /api/google/sync`, `409 not_connected` sem conta). Com a feature `e2e`,
  `LIFE_BOARD_E2E_GOOGLE_SYNC=off` desliga o ciclo para os testes serem
  determinísticos.
- **Uma sincronização por vez**: um segundo pedido espera a que está rodando e
  devolve o mesmo resultado.
- **Leitura completa**: cada sincronização lê a janela inteira (ainda sem
  `syncToken`) e grava tudo em **uma transação** com `upsert_external`. Só depois de
  **todas as páginas** chegarem, os eventos `google` cujo início está na janela e
  que o Google não devolveu são removidos. Uma sincronização que falha no meio não
  remove nada.
- **Cancelados e removidos**: `status = cancelled` (inclusive uma ocorrência
  cancelada de um evento recorrente) remove a linha com `deleted_at`, como uma
  exclusão local. Se o Google devolver o evento de novo, o `upsert` limpa
  `deleted_at`.
- **Sem título**: o evento é guardado com título vazio, e o calendário mostra "Sem
  título"/"No title".
- **Pendências**: antes de ler a agenda, cada sincronização envia as mudanças
  pendentes (veja "Envio dos eventos"). As linhas que ainda têm `sync_state` depois
  disso (o Google falhou, ou a linha está esperando) são ignoradas pela importação e
  não são removidas por "o Google não devolveu".
- **Vinculados**: eventos criados no Life Board e já enviados também são atualizados
  e removidos pela importação, como os importados.
- **Erros**: `401` renova o token uma vez (`GoogleService::access_token()`) e repete;
  autorização recusada (`ReauthRequired`) interrompe e as Configurações passam a
  oferecer **Reconectar**; limite de requisições ou falha de rede interrompem,
  gravam `last_sync_error` e esperam o próximo intervalo.
- **Editáveis**: eventos do Google podem ser movidos, redimensionados, editados e
  excluídos no Life Board (não existe mais `409 read_only_event`). Os detalhes
  mostram "Google Agenda" e **Abrir no Google Agenda** (`externalUrl`, liberado em `app:open-external` para
  `https://www.google.com/calendar/` e `https://calendar.google.com/`).
- **Desconectar** (e `reset_secrets`) apaga de verdade as linhas `google` e limpa os
  campos de vínculo e o `sync_state` das linhas `local`.
- **Calendário aberto**: a tela consulta `GET /api/google/status` a cada 60 segundos
  e recarrega os eventos quando `lastSyncAt` muda. Um aviso com atalho para as
  Configurações aparece quando `reauthRequired` ou `lastSyncError` estão preenchidos.
- **Dashboard**: eventos importados contam no painel e nas estatísticas como os locais.

## Envio dos eventos

Com a conta conectada, o que você faz no Life Board chega ao Google em segundos.

- **Primeiro o local**: `POST`, `PATCH` e `DELETE /api/calendar/events` gravam na hora,
  marcam `sync_state` e respondem **sem esperar o Google**. A tela não trava nem falha
  sem rede.
- **O que vai**: eventos criados **depois de conectar** (`pending_create`) e todo
  evento vinculado (`pending_update`, `pending_delete`). Eventos criados antes de
  conectar ficam só locais, e editá-los não os envia. Campos enviados: título,
  descrição, local, início, fim, dia inteiro e cor (`to_google`). Tarefas e
  pensamentos vinculados ficam só no Life Board, e mudar só eles não envia nada.
- **O trabalhador** (`google_calendar/export.rs`): é acordado a cada mudança (um
  `Notify` compartilhado entre o serviço de calendário e o de sincronização) e também
  roda no começo de toda sincronização, antes da importação. Divide a trava de
  "uma sincronização por vez", então enviar e importar nunca se sobrepõem. Envia por
  ordem de alteração.
- **Junção de edições**: várias edições do mesmo evento antes do envio viram um só
  `PATCH` com os últimos valores; editar um `pending_create` continua
  `pending_create`; excluir um `pending_create` descarta o evento sem chamar o Google.
- **Sem sobrescrever o mais novo**: o resultado de um envio só é gravado na linha se
  ela não mudou durante o pedido (`updated_at`, `deleted_at` e `sync_state`). Se mudou,
  a linha continua pendente e o resultado útil (o vínculo de um evento recém-criado ou
  o novo `etag`) é guardado, para não duplicar nem tomar `412` à toa.
- **Conflitos**: o `PATCH` leva `If-Match` com o `external_etag`. No `412`, o evento é
  buscado no Google (`GET`), sobrescreve a linha local, `sync_state` é limpo e
  `GET /api/google/status` passa a trazer `lastConflict` (`title`, `at`): **o Google
  vence**. O aviso fica só em memória e some ao reiniciar.
- **Apagado do outro lado**: `404`/`410` no `PATCH` apaga o evento localmente; no
  `DELETE`, conta como sucesso.
- **Falhas**: `401` renova o token uma vez. Limite de requisições, rede e `5xx` mantêm
  o `sync_state` e tentam de novo com espera de 1, 5 e 15 minutos por evento (em
  memória; zera ao reiniciar); limite de requisições e rede interrompem a rodada.
  **Sincronizar agora** ignora essa espera. Um `4xx` de corpo inválido limpa o
  `sync_state` e grava em `last_sync_error` o título do evento, em vez de repetir
  para sempre.
- **Ocorrências**: o id guardado é o da ocorrência, então editar ou excluir uma
  ocorrência muda só ela (o Google guarda uma exceção). "Esta e as seguintes" e a
  edição da série não existem; os detalhes dizem "As alterações valem só para esta
  ocorrência."
- **Desconectar** descarta as pendências: os eventos locais continuam, desvinculados.
- **Na tela**: eventos com `syncState` mostram uma marca "Ainda não sincronizado" e a
  agenda recarrega a cada 3 segundos enquanto houver pendência. Configurações mostra
  quantas mudanças aguardam envio e, quando o Google venceu, qual evento; um aviso
  também aparece uma vez no calendário.
- Com a feature `e2e`, `LIFE_BOARD_E2E_GOOGLE_SYNC=off` desliga só a sincronização
  periódica: o envio de mudanças continua.
