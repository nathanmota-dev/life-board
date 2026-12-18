import type { ChannelMessage, LineChannel } from "./line-channel"
import { isAllowedRoute } from "./notifications"
import { UpdateFailure } from "./update-state"
import type { UpdateHistory } from "./update-state"
import type { UpdateError } from "../../web/src/types/updates"

// The client of the resident process (`src-tauri/crates/resident`), which owns the API, the
// timer, the tray, the notifications and the sound while no window is open. This process is only
// the window: it talks to the resident one with JSON lines over its own stdin and stdout.
//
// The resident process sends `open`, `open-capture`, `shortcut` and `startup-settings` (the
// answers to a request, with its `id`), `quit` and the pomodoro messages that `pomodoro.ts` reads. This process sends `hello`,
// `opened` (once it has handled an `open`), `set-language`, `notification-show`,
// `startup-settings-get` and `startup-settings-update` (each with an `id`), `focus-refused`, `quit` and the pomodoro requests.
// Update checks and restart requests also use this channel.

/** Bumped with `PROTOCOL_VERSION` in `src-tauri/crates/resident/src/linux/control.rs`. */
export const RESIDENT_PROTOCOL_VERSION = 2

/** A request the resident process leaves unanswered fails after this long. */
export const RESIDENT_REQUEST_TIMEOUT_MS = 10_000
const UPDATE_CHECK_TIMEOUT_MS = 40_000

/** How long a window gets to take the focus after an `open` before the resident process is told. */
export const RESIDENT_FOCUS_TIMEOUT_MS = 1_500

export type OpenRequest = { route?: string; activationToken?: string }

export type UpdateCheck = { history: UpdateHistory; error?: UpdateError }
type Pending = { resolve: (value: ChannelMessage) => void; reject: (error: Error) => void; timer: NodeJS.Timeout }

export type ResidentClient = {
  /** The channel the pomodoro client shares. */
  channel: LineChannel
  send: (message: Record<string, unknown>) => void
  /** Sends a request that carries an `id` and resolves with the `settings` of its answer. */
  requestStartupSettings: (message: Record<string, unknown>) => Promise<unknown>
  checkUpdates: () => Promise<UpdateCheck>
  onUpdatesChecked: (listener: (check: UpdateCheck) => void) => void
  restartAfterUpdate: () => Promise<void>
  getShortcut: () => Promise<string | null>
  /** Runs for each `open`: bring the window to the front, at the route if there is one. */
  onOpen: (listener: (request: OpenRequest) => void) => void
  onOpenCapture: (listener: (activationToken?: string) => boolean) => void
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
  let openCapture: ((activationToken?: string) => boolean) | undefined
  const quitListeners = new Set<() => void>()
  const updateListeners = new Set<(check: UpdateCheck) => void>()
  let nextId = 1

  const take = (id: unknown) => {
    if (typeof id !== "number") return
    const entry = pending.get(id)
    if (!entry) return
    pending.delete(id)
    clearTimeout(entry.timer)
    return entry
  }

  const request = (message: Record<string, unknown>, timeout = RESIDENT_REQUEST_TIMEOUT_MS) => {
    const id = nextId++
    return new Promise<ChannelMessage>((resolve, reject) => {
      const timer = setTimeout(() => take(id)?.reject(new Error("O processo residente não respondeu a tempo.")), timeout)
      pending.set(id, { resolve, reject, timer })
      channel.send({ ...message, id })
    })
  }

  const updateCheck = (message: ChannelMessage): UpdateCheck => {
    if (!message.history || typeof message.history !== "object") throw new UpdateFailure("metadata")
    const error = message.error === "storage" || message.error === "network" || message.error === "metadata" ? message.error : undefined
    return { history: message.history as UpdateHistory, error }
  }

  channel.onMessage((message: ChannelMessage) => {
    if (message.type === "updates-checked" && message.id === undefined) {
      if (message.history && typeof message.history === "object") {
        const checked = updateCheck(message)
        for (const listener of updateListeners) listener(checked)
      }
    } else if (
      message.type === "startup-settings" || message.type === "shortcut"
      || message.type === "updates-checked" || message.type === "restart-failed"
    ) {
      take(message.id)?.resolve(message)
    } else if (message.type === "open-capture") {
      const token = typeof message.activationToken === "string" ? message.activationToken : undefined
      if (openCapture?.(token)) channel.send({ type: "capture-opened" })
    }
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
    for (const id of [...pending.keys()]) take(id)?.reject(new Error("O processo residente encerrou."))
    onLost()
  })
  channel.send({ type: "hello", version: RESIDENT_PROTOCOL_VERSION })

  return {
    channel,
    send: (message) => channel.send(message),
    async requestStartupSettings(message) {
      const outcome = await request(message)
      if (outcome.settings && !outcome.error) return outcome.settings
      throw new Error(typeof outcome.error === "string" ? outcome.error : "O processo residente recusou o pedido.")
    },
    async checkUpdates() {
      return updateCheck(await request({ type: "updates-check" }, UPDATE_CHECK_TIMEOUT_MS))
    },
    onUpdatesChecked: (listener) => { updateListeners.add(listener) },
    async restartAfterUpdate() {
      const outcome = await request({ type: "restart" }).catch(() => { throw new UpdateFailure("installation") })
      throw new UpdateFailure(outcome.error === "storage" ? "storage" : "installation")
    },
    getShortcut: async () => {
      const outcome = await request({ type: "get-shortcut" }).catch(() => null)
      return typeof outcome?.label === "string" ? outcome.label : null
    },
    onOpen: (listener) => { openListeners.add(listener) },
    onOpenCapture: (listener) => { openCapture = listener },
    onQuit: (listener) => { quitListeners.add(listener) },
    expectFocus: (isFocused) => {
      setTimeout(() => {
        if (!isFocused()) channel.send({ type: "focus-refused" })
      }, RESIDENT_FOCUS_TIMEOUT_MS)
    },
    quitApp: () => channel.send({ type: "quit" }),
  }
}
