import type { ChannelMessage, LineChannel } from "./line-channel"
import { isAllowedRoute } from "./notifications"

// The client of the resident process (`src-tauri/crates/resident`), which owns the API, the
// timer, the tray, the notifications and the sound while no window is open. This process is only
// the window: it talks to the resident one with JSON lines over its own stdin and stdout.
//
// The resident process sends `open`, `startup-settings` (the answer to a request, with its `id`),
// `quit` and the pomodoro messages that `pomodoro.ts` reads. This process sends `hello`,
// `opened` (once it has handled an `open`), `set-language`, `notification-show`,
// `startup-settings-get` and `startup-settings-update` (each with an `id`), `focus-refused`, `quit` and the pomodoro requests.

/** Bumped with `PROTOCOL_VERSION` in `src-tauri/crates/resident/src/linux/control.rs`. */
export const RESIDENT_PROTOCOL_VERSION = 1

/** A request the resident process leaves unanswered fails after this long. */
export const RESIDENT_REQUEST_TIMEOUT_MS = 10_000

/** How long a window gets to take the focus after an `open` before the resident process is told. */
export const RESIDENT_FOCUS_TIMEOUT_MS = 1_500

export type OpenRequest = { route?: string; activationToken?: string }

type Pending = { resolve: (value: unknown) => void; reject: (error: Error) => void; timer: NodeJS.Timeout }

export type ResidentClient = {
  /** The channel the pomodoro client shares. */
  channel: LineChannel
  send: (message: Record<string, unknown>) => void
  /** Sends a request that carries an `id` and resolves with the `settings` of its answer. */
  requestStartupSettings: (message: Record<string, unknown>) => Promise<unknown>
  /** Runs for each `open`: bring the window to the front, at the route if there is one. */
  onOpen: (listener: (request: OpenRequest) => void) => void
  /** Runs when the resident process asks this window to quit. */
  onQuit: (listener: () => void) => void
  /** Tells the resident process if the window did not get the focus, so it asks the shell again. */
  expectFocus: (isFocused: () => boolean) => void
  /** Asks the resident process to end the whole app, not only this window. */
  quitApp: () => void
}

/** The route of `--open-route=<route>`, if it is one that the window may open. */
export function routeFromArguments(argv: readonly string[]) {
  const route = argv.find((argument) => argument.startsWith("--open-route="))?.slice("--open-route=".length)
  return route && isAllowedRoute(route) ? route : undefined
}

/** Connects to the resident process; `onLost` runs if its end of the channel closes. */
export function connectResident(channel: LineChannel, onLost: () => void): ResidentClient {
  const pending = new Map<number, Pending>()
  const openListeners = new Set<(request: OpenRequest) => void>()
  const quitListeners = new Set<() => void>()
  let nextId = 1

  const settle = (id: unknown, outcome: Record<string, unknown>) => {
    const entry = typeof id === "number" ? pending.get(id) : undefined
    if (!entry) return
    pending.delete(id as number)
    clearTimeout(entry.timer)
    if (outcome.settings && !outcome.error) entry.resolve(outcome.settings)
    else entry.reject(new Error(typeof outcome.error === "string" ? outcome.error : "O processo residente recusou o pedido."))
  }

  channel.onMessage((message: ChannelMessage) => {
    if (message.type === "startup-settings") settle(message.id, message)
    else if (message.type === "quit") for (const listener of quitListeners) listener()
    else if (message.type === "open") {
      const route = typeof message.route === "string" && isAllowedRoute(message.route) ? message.route : undefined
      const activationToken = typeof message.activationToken === "string" ? message.activationToken : undefined
      for (const listener of openListeners) listener({ route, activationToken })
      // Without this, the resident process starts another window for the request.
      channel.send({ type: "opened" })
    }
  })
  channel.onClose(() => {
    for (const id of [...pending.keys()]) settle(id, { error: "O processo residente encerrou." })
    onLost()
  })
  channel.send({ type: "hello", version: RESIDENT_PROTOCOL_VERSION })

  return {
    channel,
    send: (message) => channel.send(message),
    requestStartupSettings: (message) => {
      const id = nextId++
      return new Promise((resolve, reject) => {
        const timer = setTimeout(() => settle(id, { error: "O processo residente não respondeu a tempo." }), RESIDENT_REQUEST_TIMEOUT_MS)
        pending.set(id, { resolve, reject, timer })
        channel.send({ ...message, id })
      })
    },
    onOpen: (listener) => { openListeners.add(listener) },
    onQuit: (listener) => { quitListeners.add(listener) },
    expectFocus: (isFocused) => {
      setTimeout(() => {
        if (!isFocused()) channel.send({ type: "focus-refused" })
      }, RESIDENT_FOCUS_TIMEOUT_MS)
    },
    quitApp: () => channel.send({ type: "quit" }),
  }
}
