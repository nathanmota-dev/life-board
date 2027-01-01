const { createServer } = require("node:http")
const { readFileSync } = require("node:fs")

// The sidecar reaches this server instead of oauth2.googleapis.com and
// www.googleapis.com, so the suite exercises the real OAuth and Calendar clients
// without Google.
const CLIENT_ID = "synthetic-e2e-client.apps.googleusercontent.com"
const CLIENT_SECRET = "synthetic-google-secret-for-e2e-only"
const CODE = "synthetic-google-code"
const REFRESH_TOKEN = "synthetic-google-refresh-token-for-e2e-only"
const ACCESS_TOKEN = "synthetic-google-access-token"
const EMAIL = "synthetic.user@gmail.com"
// What the access token may do. Like Google, `calendars.get` refuses `calendar.events`.
const GRANTED_SCOPES = ["openid", "https://www.googleapis.com/auth/userinfo.email", "https://www.googleapis.com/auth/calendar.events"]
const CALENDARS_GET_SCOPES = ["calendar", "calendar.readonly", "calendar.calendars", "calendar.calendars.readonly", "calendar.app.created"].map(name => `https://www.googleapis.com/auth/${name}`)
// The scenario "changed" lists the calendar after an edit in Google: this event is gone
// and the timed one has a new title (the scenario file is read on every listing).
const REMOVED_EVENT_ID = "synthetic-all-day"
const RENAMED_EVENT_ID = "synthetic-timed"
const RENAMED_TITLE = "Synthetic meeting renamed"
// Patching this event always answers 412, as if it had just changed in Google: its
// title there is GOOGLE_TITLE from then on.
const CONFLICT_EVENT_ID = "synthetic-conflict"
const GOOGLE_TITLE = "Synthetic conflict from Google"
const EVENTS_PATH = /^\/calendar\/v3\/calendars\/([^/]+)\/events(?:\/([^/]+))?$/
const LIST_PARAMS = ["singleEvents", "showDeleted", "timeMin", "timeMax", "maxResults"]

// The primary calendar, listed in two pages: the first event, then the rest. The
// recurring event comes as two occurrences, as `singleEvents=true` expands it.
function seedEvents() {
  const event = (id, fields) => ({ id, status: "confirmed", etag: `"${id}-1"`, updated: "2026-10-01T12:00:00.000Z", htmlLink: `https://www.google.com/calendar/event?eid=${id}`, ...fields })
  return new Map([
    event("synthetic-timed", { summary: "Synthetic meeting", start: { dateTime: "2026-10-12T09:00:00-03:00" }, end: { dateTime: "2026-10-12T10:00:00-03:00" }, colorId: "7" }),
    event("synthetic-all-day", { summary: "Synthetic trip", start: { date: "2026-10-14" }, end: { date: "2026-10-17" } }),
    event("synthetic-series_20261013T120000Z", { summary: "Synthetic standup", recurringEventId: "synthetic-series", start: { dateTime: "2026-10-13T09:00:00-03:00" }, end: { dateTime: "2026-10-13T09:30:00-03:00" } }),
    event("synthetic-series_20261015T120000Z", { summary: "Synthetic standup", recurringEventId: "synthetic-series", start: { dateTime: "2026-10-15T09:00:00-03:00" }, end: { dateTime: "2026-10-15T09:30:00-03:00" } }),
    event(CONFLICT_EVENT_ID, { summary: "Synthetic conflict", start: { date: "2026-10-20" }, end: { date: "2026-10-21" } }),
  ].map(item => [item.id, item]))
}

function listEvents(events, url) {
  if (LIST_PARAMS.some(name => !url.searchParams.has(name)) || url.searchParams.get("singleEvents") !== "true" || url.searchParams.get("showDeleted") !== "true") return [400, { error: { code: 400, message: "Missing list parameters" } }]
  const scenario = process.env.LIFE_BOARD_E2E_SCENARIO
  const changed = scenario ? JSON.parse(readFileSync(scenario, "utf8")).google === "changed" : false
  const items = [...events.values()]
    .filter(item => !changed || item.id !== REMOVED_EVENT_ID)
    .map(item => changed && item.id === RENAMED_EVENT_ID ? { ...item, summary: RENAMED_TITLE, etag: `"${item.id}-2"` } : item)
  if (url.searchParams.get("pageToken") === "page-2") return [200, { items: items.slice(1) }]
  return [200, { items: items.slice(0, 1), nextPageToken: "page-2" }]
}

function calendarEvents(calendar, request, url, body) {
  const [, calendarId, eventId] = url.pathname.match(EVENTS_PATH).map(part => part && decodeURIComponent(part))
  if (calendarId !== EMAIL && calendarId !== "primary") return [404, { error: { code: 404, message: "Not Found" } }]
  const { events } = calendar
  if (!eventId && request.method === "GET") return listEvents(events, url)
  if (!eventId && request.method === "POST") {
    const id = `synthetic-event-${++calendar.created}`
    const event = { ...JSON.parse(body), id, status: "confirmed", etag: `"${id}-1"`, updated: new Date().toISOString() }
    events.set(id, event)
    return [200, event]
  }
  const event = events.get(eventId)
  if (!event || event.status === "cancelled") return [request.method === "DELETE" ? 410 : 404, { error: { code: 404, message: "Not Found" } }]
  if (request.method === "GET") return [200, event]
  if (request.method === "PATCH") {
    if (eventId === CONFLICT_EVENT_ID) events.set(eventId, { ...event, summary: GOOGLE_TITLE, etag: `"${eventId}-2"`, updated: new Date().toISOString() })
    if (eventId === CONFLICT_EVENT_ID || request.headers["if-match"] !== event.etag) return [412, { error: { code: 412, message: "Precondition Failed", errors: [{ reason: "conditionNotMet" }] } }]
    const version = Number(event.etag.slice(event.etag.lastIndexOf("-") + 1, -1)) + 1
    const patched = { ...event, ...JSON.parse(body), etag: `"${eventId}-${version}"`, updated: new Date().toISOString() }
    events.set(eventId, patched)
    return [200, patched]
  }
  if (request.method === "DELETE") {
    events.set(eventId, { id: eventId, status: "cancelled" })
    return [204, null]
  }
  return null
}

function offline() {
  const scenario = process.env.LIFE_BOARD_E2E_SCENARIO
  return scenario ? JSON.parse(readFileSync(scenario, "utf8")).google === "offline" : false
}

// An unsigned stand-in for the JWT Google sends with the code exchange.
function idToken() {
  const part = value => Buffer.from(JSON.stringify(value)).toString("base64url")
  const now = Math.floor(Date.now() / 1000)
  const claims = { iss: "https://accounts.google.com", aud: CLIENT_ID, azp: CLIENT_ID, sub: "synthetic-google-user", email: EMAIL, email_verified: true, iat: now, exp: now + 3600 }
  return `${part({ alg: "RS256", typ: "JWT" })}.${part(claims)}.synthetic-signature`
}

function safeJson(text) {
  try { return JSON.parse(text) } catch { return undefined }
}

function answer(calendar, request, body) {
  const url = new URL(request.url, "http://127.0.0.1")
  const form = new URLSearchParams(body)
  if (request.method === "POST" && url.pathname === "/token") {
    if (form.get("client_id") !== CLIENT_ID || form.get("client_secret") !== CLIENT_SECRET) return [401, { error: "invalid_client" }]
    const exchange = form.get("grant_type") === "authorization_code" && form.get("code") === CODE && (form.get("code_verifier") ?? "").length >= 43
    const refresh = form.get("grant_type") === "refresh_token" && form.get("refresh_token") === REFRESH_TOKEN
    if (exchange) return [200, { access_token: ACCESS_TOKEN, refresh_token: REFRESH_TOKEN, expires_in: 3599, token_type: "Bearer", scope: GRANTED_SCOPES.join(" "), id_token: idToken() }]
    if (refresh) return [200, { access_token: ACCESS_TOKEN, expires_in: 3599, token_type: "Bearer" }]
    return [400, { error: "invalid_grant" }]
  }
  if (request.method === "POST" && url.pathname === "/revoke") return form.get("token") === REFRESH_TOKEN ? [200, {}] : [400, { error: "invalid_token" }]
  if (request.method === "GET" && url.pathname === "/calendar/v3/calendars/primary") {
    if (request.headers.authorization !== `Bearer ${ACCESS_TOKEN}`) return [401, { error: { code: 401 } }]
    if (!GRANTED_SCOPES.some(scope => CALENDARS_GET_SCOPES.includes(scope))) return [403, { error: { code: 403, message: "Request had insufficient authentication scopes.", errors: [{ reason: "insufficientPermissions" }] } }]
    return [200, { id: EMAIL, summary: EMAIL, timeZone: "America/Sao_Paulo" }]
  }
  if (EVENTS_PATH.test(url.pathname)) {
    return request.headers.authorization === `Bearer ${ACCESS_TOKEN}` ? calendarEvents(calendar, request, url, body) : [401, { error: { code: 401 } }]
  }
  return null
}

module.exports = function startGoogleServer(record) {
  const calendar = { events: seedEvents(), created: 0 }
  const server = createServer(async (request, response) => {
    const chunks = []
    for await (const chunk of request) chunks.push(chunk)
    const url = `https://google.test${request.url}`
    const text = Buffer.concat(chunks).toString()
    record({ kind: "google", dropped: offline() || undefined, url, method: request.method, ifMatch: request.headers["if-match"], body: request.method === "PATCH" || request.method === "POST" ? safeJson(text) : undefined })
    // The scenario "offline" makes Google unreachable: the connection drops without an answer.
    if (offline()) return request.socket.destroy()
    let result
    try { result = answer(calendar, request, text) } catch (error) { result = [400, { error: { code: 400, message: error.message } }] }
    if (!result) {
      record({ kind: "unexpected", url, message: "Unexpected Google request" })
      return response.writeHead(500).end("Unexpected Google request")
    }
    if (result[1] === null) return response.writeHead(result[0]).end()
    response.writeHead(result[0], { "content-type": "application/json" }).end(JSON.stringify(result[1]))
  })
  return new Promise(resolve => server.listen(0, "127.0.0.1", () => resolve(`http://127.0.0.1:${server.address().port}`)))
}

Object.assign(module.exports, { REMOVED_EVENT_ID, RENAMED_EVENT_ID, RENAMED_TITLE, CLIENT_ID, CLIENT_SECRET, CODE, REFRESH_TOKEN, ACCESS_TOKEN, EMAIL, CONFLICT_EVENT_ID, GOOGLE_TITLE })
