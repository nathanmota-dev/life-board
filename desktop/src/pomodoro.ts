import { BrowserWindow, ipcMain } from "electron"
import type { ChannelMessage, LineChannel } from "./line-channel"
import { t } from "./locale"
import { showNotification } from "./notifications"
import type { PomodoroCommand, PomodoroCompletion, PomodoroPhase, PomodoroState } from "../../web/src/types/pomodoro"

// The timer runs in the Rust API (`services/pomodoro`), so it keeps counting with no window.
// This module is its client: it keeps the last state for synchronous reads (tray, window
// rules), forwards commands over the control channel and relays changes to the windows.

/** A request the API leaves unanswered fails after this long. */
export const POMODORO_REQUEST_TIMEOUT_MS = 10_000

type Pending = { resolve: (state: PomodoroState) => void; reject: (error: Error) => void; timer: NodeJS.Timeout }

let channel: LineChannel | null = null
let notify = true
let state: PomodoroState | null = null
let nextId = 1
const pending = new Map<number, Pending>()
const listeners = new Set<(state: PomodoroState) => void>()
let firstState = waitForState()

function waitForState() {
  let resolve!: (state: PomodoroState) => void
  let reject!: (error: Error) => void
  const promise = new Promise<PomodoroState>((onState, onError) => { resolve = onState; reject = onError })
  promise.catch(() => {})
  return { promise, resolve, reject }
}

function request(message: Record<string, unknown>): Promise<PomodoroState> {
  const target = channel
  if (!target) return Promise.reject(new Error("O pomodoro não está disponível."))
  const id = nextId++
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => settle(id, { error: "O pomodoro não respondeu a tempo." }), POMODORO_REQUEST_TIMEOUT_MS)
    pending.set(id, { resolve, reject, timer })
    target.send({ ...message, id })
  })
}

function settle(id: unknown, reply: Record<string, unknown>) {
  const entry = typeof id === "number" ? pending.get(id) : undefined
  if (!entry) return
  pending.delete(id as number)
  clearTimeout(entry.timer)
  if (reply.state && !reply.error) entry.resolve(reply.state as PomodoroState)
  else entry.reject(new Error(typeof reply.error === "string" ? reply.error : "O pomodoro recusou o pedido."))
}

function update(next: PomodoroState) {
  state = next
  firstState.resolve(next)
  for (const window of BrowserWindow.getAllWindows()) window.webContents.send("pomodoro:state", next)
  for (const listener of listeners) listener(next)
}

function completionMessage(finished: PomodoroPhase, next: PomodoroState) {
  const minutes = Math.round(next.durationMs / 60_000)
  const autoStarted = next.status === "running" ? ` ${t("notify.autoStarted")}` : ""
  if (finished !== "focus") return { title: t("notify.breakDone"), body: t("notify.backToFocus", { minutes }) + autoStarted }
  const body = next.phase === "focus" ? t("notify.noBreak") : t("notify.takeBreak", { minutes, phase: t(`phase.${next.phase}`).toLowerCase() })
  return { title: t("notify.focusDone"), body: body + autoStarted }
}

// The API sends the new state right before the completion, so `state` is already the next phase.
function complete({ phase, next, sound }: PomodoroCompletion) {
  for (const window of BrowserWindow.getAllWindows()) window.webContents.send("pomodoro:completed", { phase, next, sound })
  if (notify && state) showNotification({ ...completionMessage(phase, state), route: "/pomodoro" })
}

function receive(message: ChannelMessage) {
  if (message.type === "pomodoro-reply") settle(message.id, message)
  else if (message.type === "pomodoro-state" && message.state) update(message.state as PomodoroState)
  else if (message.type === "pomodoro-completed") complete(message as unknown as PomodoroCompletion)
}

function close() {
  channel = null
  for (const id of [...pending.keys()]) settle(id, { error: "O backend encerrou." })
  firstState.reject(new Error("O backend encerrou."))
}

/** The last state the API sent; `null` until the first one arrives. */
export function getPomodoroState() {
  return state
}

export function dispatchPomodoro(command: PomodoroCommand) {
  return request({ type: "pomodoro-dispatch", command })
}

export function onPomodoroChange(listener: (state: PomodoroState) => void) {
  listeners.add(listener)
}

/** True while a session is running or paused, so closing the window shouldn't quit the app. */
export function isPomodoroActive() {
  return state !== null && state.status !== "idle"
}

/** Rejects when the API cannot write the snapshot, so the update doesn't restart without it. */
export async function preservePomodoroForUpdate() {
  await request({ type: "pomodoro-preserve-update" })
}

/** A failed native handoff must not resume an obsolete timer on an ordinary launch. */
export async function cancelPomodoroUpdate() {
  await request({ type: "pomodoro-cancel-update" })
}

/** `notify` is off when the resident process shows the notification itself. */
export function registerPomodoro(source: LineChannel, options: { notify: boolean }) {
  channel = source
  notify = options.notify
  state = null
  firstState = waitForState()
  source.onMessage(receive)
  source.onClose(close)

  ipcMain.handle("pomodoro:get-state", () => state ?? firstState.promise)
  ipcMain.handle("pomodoro:dispatch", (_event, command: unknown) => request({ type: "pomodoro-dispatch", command }))
  ipcMain.handle("pomodoro:update-settings", (_event, patch: unknown) => request({ type: "pomodoro-update-settings", patch }))
}
