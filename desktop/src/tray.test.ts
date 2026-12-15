import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { PomodoroState } from "../../web/src/types/pomodoro"

const mocks = vi.hoisted(() => ({
  state: null as unknown as PomodoroState,
  listeners: [] as ((state: PomodoroState) => void)[],
  setToolTip: vi.fn(),
  setContextMenu: vi.fn(),
  setImage: vi.fn(),
  dispatch: vi.fn(),
  trayHostOnBus: vi.fn(),
  waitForTrayHost: vi.fn(),
  created: vi.fn(),
  destroy: vi.fn(),
}))
vi.mock("electron", () => ({
  app: { quit: vi.fn() },
  Menu: { buildFromTemplate: (template: unknown) => template },
  Tray: class {
    constructor() { mocks.created() }
    setToolTip = mocks.setToolTip
    setContextMenu = mocks.setContextMenu
    setImage = mocks.setImage
    destroy = mocks.destroy
    on() {}
  },
}))
vi.mock("./locale", () => ({
  t: (key: string, values?: Record<string, unknown>) => `${key}${values ? JSON.stringify(values) : ""}`,
  onLanguageChange: () => {},
}))
vi.mock("./pomodoro", () => ({
  getPomodoroState: () => mocks.state,
  onPomodoroChange: (listener: (state: PomodoroState) => void) => mocks.listeners.push(listener),
  dispatchPomodoro: mocks.dispatch,
}))
vi.mock("./tray-host", () => ({ trayHostOnBus: mocks.trayHostOnBus, waitForTrayHost: mocks.waitForTrayHost }))
vi.mock("./tray-icon", () => ({ appTrayIcon: () => "app-icon", ringIcon: () => "ring-icon" }))

const now = Date.UTC(2026, 10, 21, 12)
const running = (): PomodoroState => ({
  phase: "focus", status: "running", durationMs: 25 * 60_000, remainingMs: 25 * 60_000, endsAt: now + 15 * 60_000, cycle: 0,
  settings: {} as PomodoroState["settings"], today: { day: "2026-11-21", sessions: 0, focusMinutes: 0 },
})

async function start(platform: NodeJS.Platform) {
  vi.stubGlobal("process", { ...process, platform })
  const { createTray } = await import("./tray")
  mocks.state = running()
  await createTray("/icon.png", vi.fn())
}

beforeEach(() => {
  vi.resetModules()
  vi.clearAllMocks()
  vi.useFakeTimers({ now })
  mocks.listeners.length = 0
  mocks.dispatch.mockResolvedValue(null)
  mocks.trayHostOnBus.mockResolvedValue(true)
  mocks.waitForTrayHost.mockResolvedValue(false)
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe("tray during a running pomodoro", () => {
  it("on Linux, changes the tooltip and menu only once a minute so an open menu doesn't flash", async () => {
    await start("linux")
    expect(mocks.setToolTip).toHaveBeenCalledOnce()
    expect(mocks.setContextMenu).toHaveBeenCalledOnce()

    vi.advanceTimersByTime(59_000)
    expect(mocks.setToolTip).toHaveBeenCalledOnce()
    expect(mocks.setContextMenu).toHaveBeenCalledOnce()

    vi.advanceTimersByTime(1_000)
    expect(mocks.setToolTip).toHaveBeenCalledTimes(2)
    expect(mocks.setToolTip).toHaveBeenLastCalledWith(expect.stringContaining('"minutes":14'))
    expect(mocks.setContextMenu).toHaveBeenCalledTimes(2)
  })

  it("keeps the per-second countdown in the tooltip on Windows", async () => {
    await start("win32")
    vi.advanceTimersByTime(3_000)
    expect(mocks.setToolTip).toHaveBeenCalledTimes(4)
    expect(mocks.setToolTip).toHaveBeenLastCalledWith(expect.stringContaining('"time":"14:57"'))
    expect(mocks.setContextMenu).toHaveBeenCalledOnce()
  })
})

describe("tray and the API's timer", () => {
  type Item = { label: string; click?: () => void }
  const menu = () => mocks.setContextMenu.mock.lastCall?.[0] as Item[]
  const click = (label: string) => menu().find((item) => item.label === label)?.click?.()

  it("waits for the first state before drawing the timer", async () => {
    vi.stubGlobal("process", { ...process, platform: "linux" })
    const { createTray } = await import("./tray")
    mocks.state = null as unknown as typeof mocks.state
    await createTray("/icon.png", vi.fn())
    expect(mocks.setContextMenu).not.toHaveBeenCalled()
    mocks.state = running()
    for (const listener of mocks.listeners) listener(mocks.state)
    expect(mocks.setContextMenu).toHaveBeenCalledOnce()
  })

  it("sends the menu's commands and logs one the API doesn't answer", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {})
    await start("linux")
    click("tray.pause")
    click("tray.skip")
    click("tray.reset")
    expect(mocks.dispatch.mock.calls).toEqual([[{ type: "toggle" }], [{ type: "skip" }], [{ type: "reset" }]])
    mocks.dispatch.mockRejectedValueOnce(new Error("O backend encerrou."))
    click("tray.pause")
    await vi.waitFor(() => expect(error).toHaveBeenCalledWith("O pomodoro não respondeu:", expect.any(Error)))
    error.mockRestore()
  })
})

describe("tray creation", () => {
  it("on Linux, rebuilds the icon when the desktop's tray host shows up after it", async () => {
    mocks.trayHostOnBus.mockResolvedValue(false)
    let hostAppeared = (_appeared: boolean) => {}
    mocks.waitForTrayHost.mockReturnValue(new Promise<boolean>((resolve) => { hostAppeared = resolve }))
    vi.stubGlobal("process", { ...process, platform: "linux" })
    const { createTray } = await import("./tray")
    mocks.state = running()

    const created = createTray("/icon.png", vi.fn())
    await vi.waitFor(() => expect(mocks.created).toHaveBeenCalledOnce())
    expect(mocks.setContextMenu).toHaveBeenCalledOnce()

    hostAppeared(true)
    await created
    expect(mocks.destroy).toHaveBeenCalledOnce()
    expect(mocks.created).toHaveBeenCalledTimes(2)
    expect(mocks.setContextMenu).toHaveBeenCalledTimes(2)
    expect(mocks.setImage).toHaveBeenCalledTimes(2)
  })

  it("on Linux, keeps the first icon when no tray host shows up", async () => {
    mocks.trayHostOnBus.mockResolvedValue(false)
    await start("linux")
    expect(mocks.waitForTrayHost).toHaveBeenCalledOnce()
    expect(mocks.created).toHaveBeenCalledOnce()
    expect(mocks.destroy).not.toHaveBeenCalled()
  })

  it("on Linux, doesn't watch for a tray host that is already there", async () => {
    await start("linux")
    expect(mocks.waitForTrayHost).not.toHaveBeenCalled()
    expect(mocks.created).toHaveBeenCalledOnce()
  })

  it.each(["win32", "darwin"] as const)("on %s, creates the icon without asking D-Bus", async (platform) => {
    await start(platform)
    expect(mocks.trayHostOnBus).not.toHaveBeenCalled()
    expect(mocks.waitForTrayHost).not.toHaveBeenCalled()
    expect(mocks.created).toHaveBeenCalledOnce()
  })
})
