import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { ChannelMessage, LineChannel } from "./line-channel"
import type { PomodoroState } from "../../web/src/types/pomodoro"

const mocks = vi.hoisted(() => ({ handle: vi.fn(), send: vi.fn(), notify: vi.fn() }))
vi.mock("electron", () => ({
  BrowserWindow: { getAllWindows: () => [{ webContents: { send: mocks.send } }] },
  ipcMain: { handle: mocks.handle },
}))
vi.mock("./locale", () => ({ t: (key: string, values?: object) => `${key}${values ? JSON.stringify(values) : ""}` }))
vi.mock("./notifications", () => ({ showNotification: mocks.notify }))

type Pomodoro = typeof import("./pomodoro")

class FakeChannel implements LineChannel {
  sent: Record<string, unknown>[] = []
  private messageListeners: ((message: ChannelMessage) => void)[] = []
  private closeListeners: (() => void)[] = []
  send = (message: Record<string, unknown>) => { this.sent.push(message) }
  onMessage = (listener: (message: ChannelMessage) => void) => { this.messageListeners.push(listener) }
  onClose = (listener: () => void) => { this.closeListeners.push(listener) }
  receive(message: ChannelMessage) { for (const listener of this.messageListeners) listener(message) }
  close() { for (const listener of this.closeListeners) listener() }
}

const state = (extra: Partial<PomodoroState> = {}): PomodoroState => ({
  phase: "focus", status: "idle", durationMs: 25 * 60_000, remainingMs: 25 * 60_000, endsAt: null, cycle: 0,
  settings: { focusMinutes: 25, shortBreakMinutes: 5, longBreakMinutes: 15, longBreakEvery: 4, dailyGoal: 8, breaksEnabled: true, autoStart: false, sound: true },
  today: { day: "2026-10-21", sessions: 0, focusMinutes: 0 },
  ...extra,
})

let pomodoro: Pomodoro
let channel: FakeChannel

async function register(notify = true) {
  pomodoro = await import("./pomodoro")
  channel = new FakeChannel()
  pomodoro.registerPomodoro(channel, { notify })
}

function ipc(name: string, ...args: unknown[]) {
  const handler = mocks.handle.mock.calls.find(([channel]) => channel === name)?.[1]
  return handler({}, ...args) as Promise<PomodoroState>
}

beforeEach(() => {
  vi.resetModules()
  vi.clearAllMocks()
})
afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe("pomodoro client", () => {
  it("keeps the last state, relays it to the windows and listeners, and answers reads with it", async () => {
    await register()
    const listener = vi.fn()
    pomodoro.onPomodoroChange(listener)
    expect(pomodoro.getPomodoroState()).toBeNull()
    expect(pomodoro.isPomodoroActive()).toBe(false)
    const first = ipc("pomodoro:get-state")

    channel.receive({ type: "pomodoro-state", state: state() })
    await expect(first).resolves.toEqual(state())
    channel.receive({ type: "pomodoro-state", state: state({ status: "paused" }) })
    expect(pomodoro.getPomodoroState()).toEqual(state({ status: "paused" }))
    expect(pomodoro.isPomodoroActive()).toBe(true)
    expect(await ipc("pomodoro:get-state")).toMatchObject({ status: "paused" })
    expect(listener).toHaveBeenCalledTimes(2)
    expect(mocks.send).toHaveBeenLastCalledWith("pomodoro:state", state({ status: "paused" }))
    channel.receive({ type: "pomodoro-state" })
    expect(listener).toHaveBeenCalledTimes(2)
  })

  it("matches each reply to its request by id", async () => {
    await register()
    const started = pomodoro.dispatchPomodoro({ type: "start" })
    const settings = ipc("pomodoro:update-settings", { dailyGoal: 3 })
    const invalid = ipc("pomodoro:dispatch", { type: "explode" })
    expect(channel.sent).toEqual([
      { type: "pomodoro-dispatch", command: { type: "start" }, id: 1 },
      { type: "pomodoro-update-settings", patch: { dailyGoal: 3 }, id: 2 },
      { type: "pomodoro-dispatch", command: { type: "explode" }, id: 3 },
    ])
    channel.receive({ type: "pomodoro-reply", id: 3, state: state() })
    channel.receive({ type: "pomodoro-reply", id: 99, state: state() })
    channel.receive({ type: "pomodoro-reply", id: "1", state: state() })
    channel.receive({ type: "pomodoro-reply", id: 1, state: state({ status: "running" }) })
    channel.receive({ type: "pomodoro-reply", id: 2, error: "the pomodoro service stopped" })
    await expect(invalid).resolves.toEqual(state())
    await expect(started).resolves.toMatchObject({ status: "running" })
    await expect(settings).rejects.toThrow("the pomodoro service stopped")
  })

  it("fails a request that gets no answer, or an answer without a state", async () => {
    vi.useFakeTimers()
    await register()
    const silent = pomodoro.dispatchPomodoro({ type: "skip" })
    const settled = expect(silent).rejects.toThrow("não respondeu a tempo")
    await vi.advanceTimersByTimeAsync(pomodoro.POMODORO_REQUEST_TIMEOUT_MS)
    await settled
    const empty = pomodoro.dispatchPomodoro({ type: "reset" })
    channel.receive({ type: "pomodoro-reply", id: 2 })
    await expect(empty).rejects.toThrow("recusou")
  })

  it("fails pending and later requests once the API exits", async () => {
    await register()
    const first = ipc("pomodoro:get-state")
    const pending = pomodoro.dispatchPomodoro({ type: "start" })
    channel.close()
    await expect(pending).rejects.toThrow("O backend encerrou.")
    await expect(first).rejects.toThrow("O backend encerrou.")
    await expect(pomodoro.dispatchPomodoro({ type: "start" })).rejects.toThrow("não está disponível")
    expect(channel.sent).toHaveLength(1)
  })

  it("asks the API to keep the timer for an update and to drop it again", async () => {
    await register()
    const preserved = pomodoro.preservePomodoroForUpdate()
    const cancelled = pomodoro.cancelPomodoroUpdate()
    expect(channel.sent.map(({ type }) => type)).toEqual(["pomodoro-preserve-update", "pomodoro-cancel-update"])
    channel.receive({ type: "pomodoro-reply", id: 1, error: "storage: denied" })
    channel.receive({ type: "pomodoro-reply", id: 2, state: state() })
    await expect(preserved).rejects.toThrow("storage: denied")
    await expect(cancelled).resolves.toBeUndefined()
  })

  it.each([
    ["focus", state({ phase: "shortBreak", durationMs: 5 * 60_000 }), "notify.focusDone", 'notify.takeBreak{"minutes":5,"phase":"phase.shortbreak"}'],
    ["focus", state({ status: "running", endsAt: 1 }), "notify.focusDone", "notify.noBreak notify.autoStarted"],
    ["longBreak", state({ durationMs: 50 * 60_000 }), "notify.breakDone", 'notify.backToFocus{"minutes":50}'],
  ] as const)("relays a finished %s and notifies about the next phase", async (phase, next, title, body) => {
    await register()
    channel.receive({ type: "pomodoro-state", state: next })
    channel.receive({ type: "pomodoro-completed", phase, next: next.phase, sound: false })
    expect(mocks.send).toHaveBeenLastCalledWith("pomodoro:completed", { phase, next: next.phase, sound: false })
    expect(mocks.notify).toHaveBeenCalledExactlyOnceWith({ title, body, route: "/pomodoro" })
  })

  it("leaves the notification to the resident process", async () => {
    await register(false)
    channel.receive({ type: "pomodoro-state", state: state() })
    channel.receive({ type: "pomodoro-completed", phase: "focus", next: "focus", sound: true })
    expect(mocks.send).toHaveBeenLastCalledWith("pomodoro:completed", { phase: "focus", next: "focus", sound: true })
    expect(mocks.notify).not.toHaveBeenCalled()
  })

  it("refuses requests before it is registered", async () => {
    pomodoro = await import("./pomodoro")
    await expect(pomodoro.dispatchPomodoro({ type: "start" })).rejects.toThrow("não está disponível")
  })
})
