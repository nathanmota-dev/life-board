import { EventEmitter } from "node:events"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

const mocks = vi.hoisted(() => ({
  requestSingleInstanceLock: vi.fn(), whenReady: vi.fn(), quit: vi.fn(),
  handle: vi.fn(), startBackend: vi.fn(), loadRenderer: vi.fn(), openSecretKey: vi.fn(), confirmSecretsReset: vi.fn(),
  isHiddenStartup: vi.fn(), keepInBackground: vi.fn(), isPomodoroActive: vi.fn(),
  registerLocale: vi.fn(), registerNotifications: vi.fn(), registerPomodoro: vi.fn(),
  registerStartupSettings: vi.fn(), registerCaptureShortcut: vi.fn(), unregisterCaptureShortcut: vi.fn(),
  openCaptureWindow: vi.fn(), focusCaptureWindow: vi.fn(), registerCaptureIpc: vi.fn(),
  registerUpdates: vi.fn(), registerDirectoryPicker: vi.fn(), registerGpuRelease: vi.fn(),
  createTray: vi.fn(), loadWindowState: vi.fn(), applyChromiumSwitches: vi.fn(), createLineChannel: vi.fn(),
  isSecretKeyExport: vi.fn(), exportSecretKey: vi.fn(), exit: vi.fn(),
  connectResident: vi.fn(), routeFromArguments: vi.fn(), showErrorBox: vi.fn(),
}))

class MockWindow extends EventEmitter {
  isDestroyed = vi.fn(() => false)
  isMinimized = vi.fn(() => false)
  isFocused = vi.fn(() => true)
  restore = vi.fn()
  show = vi.fn()
  hide = vi.fn()
  focus = vi.fn()
  maximize = vi.fn()
  setFullScreen = vi.fn()
  webContents = { send: vi.fn() }
}

const windows: MockWindow[] = []
const createWindow = vi.fn(function () {
  const window = new MockWindow()
  windows.push(window)
  return window
})
const backend = { url: Promise.resolve("http://127.0.0.1:1234"), stop: vi.fn(), channel: { name: "sidecar" } }
const app = Object.assign(new EventEmitter(), {
  requestSingleInstanceLock: mocks.requestSingleInstanceLock,
  whenReady: mocks.whenReady, quit: mocks.quit, exit: mocks.exit,
  getPath: vi.fn(() => "/tmp/life-board-test"), getAppPath: vi.fn(() => "/app"),
  getVersion: vi.fn(() => "1.0.0"), isPackaged: false,
  dock: { setIcon: vi.fn() }, setAppUserModelId: vi.fn(),
})

vi.mock("electron", () => ({
  app, BrowserWindow: createWindow,
  ipcMain: { handle: mocks.handle },
  shell: { openExternal: vi.fn() },
  dialog: { showErrorBox: mocks.showErrorBox },
}))
vi.mock("./backend", () => ({ startBackend: mocks.startBackend }))
vi.mock("./line-channel", () => ({ createLineChannel: mocks.createLineChannel }))
vi.mock("./chromium-switches", () => ({ applyChromiumSwitches: mocks.applyChromiumSwitches }))
vi.mock("../resources/icon.png?asset", () => ({ default: "/icon.png" }))
vi.mock("./capture-window", () => ({
  openCaptureWindow: mocks.openCaptureWindow,
  focusCaptureWindow: mocks.focusCaptureWindow,
  registerCaptureIpc: mocks.registerCaptureIpc,
  registerCaptureShortcut: mocks.registerCaptureShortcut,
  unregisterCaptureShortcut: mocks.unregisterCaptureShortcut,
}))
vi.mock("./directory-picker", () => ({ registerDirectoryPicker: mocks.registerDirectoryPicker }))
vi.mock("./gpu-release", () => ({ registerGpuRelease: mocks.registerGpuRelease }))
vi.mock("./locale", () => ({ registerLocale: mocks.registerLocale, t: (key: string) => key }))
vi.mock("./resident", () => ({ connectResident: mocks.connectResident, routeFromArguments: mocks.routeFromArguments }))
vi.mock("./login-item", () => ({ isHiddenStartup: mocks.isHiddenStartup }))
vi.mock("./notifications", () => ({ registerNotifications: mocks.registerNotifications }))
vi.mock("./pomodoro", () => ({ registerPomodoro: mocks.registerPomodoro, isPomodoroActive: mocks.isPomodoroActive }))
vi.mock("./renderer", () => ({ loadRenderer: mocks.loadRenderer, secureWebPreferences: {} }))
vi.mock("./secret-key", () => ({ confirmSecretsReset: mocks.confirmSecretsReset }))
vi.mock("./secret-key-recovery", () => ({ openSecretKey: mocks.openSecretKey }))
vi.mock("./secret-key-export", () => ({
  isSecretKeyExport: mocks.isSecretKeyExport, exportSecretKey: mocks.exportSecretKey, ExportExitCode: { failed: 1 },
}))
vi.mock("./startup-settings", () => ({
  registerStartupSettings: mocks.registerStartupSettings, keepInBackground: mocks.keepInBackground,
}))
vi.mock("./register-updates", () => ({ registerUpdates: mocks.registerUpdates }))
vi.mock("./tray", () => ({ createTray: mocks.createTray }))
vi.mock("./window-state", () => ({
  loadWindowState: mocks.loadWindowState,
  defaultBounds: () => ({ x: 0, y: 0, width: 1200, height: 800 }), trackWindowState: vi.fn(),
}))

let finishReady: () => void
beforeEach(() => {
  vi.resetModules()
  vi.clearAllMocks()
  windows.length = 0
  const ready = new Promise<void>((resolve) => { finishReady = resolve })
  mocks.whenReady.mockReturnValue(ready)
  mocks.requestSingleInstanceLock.mockReturnValue(true)
  mocks.isHiddenStartup.mockReturnValue(false)
  mocks.keepInBackground.mockReturnValue(true)
  mocks.isPomodoroActive.mockReturnValue(false)
  mocks.loadWindowState.mockReturnValue({ maximized: false, fullScreen: false })
  backend.url = Promise.resolve("http://127.0.0.1:1234")
  mocks.startBackend.mockImplementation(() => backend)
  mocks.loadRenderer.mockResolvedValue(undefined)
  mocks.openSecretKey.mockImplementation(() => ({ key: Buffer.alloc(32), resetSecrets: false }))
  mocks.isSecretKeyExport.mockReturnValue(false)
})
afterEach(() => {
  app.removeAllListeners()
  vi.unstubAllEnvs()
  vi.unstubAllGlobals()
})

function launchAgain(args: string[] = []) {
  app.emit("second-instance", {}, ["/app/life-board", ...args], "/app")
}

async function ready() {
  finishReady()
  await Promise.resolve()
}

describe("single-instance startup", () => {
  it("applies the Chromium switches before the app is ready", async () => {
    await import("./main")
    expect(mocks.applyChromiumSwitches).toHaveBeenCalledOnce()
    expect(mocks.applyChromiumSwitches.mock.invocationCallOrder[0])
      .toBeLessThan(mocks.whenReady.mock.invocationCallOrder[0])
  })

  it("drives the pomodoro of the API it started, and notifies on completion", async () => {
    await import("./main")
    await ready()
    expect(mocks.registerPomodoro).toHaveBeenCalledExactlyOnceWith(backend.channel, { notify: true })
    expect(mocks.createLineChannel).not.toHaveBeenCalled()
  })

  it("releases the GPU process in the tray once the app is ready", async () => {
    await import("./main")
    expect(mocks.registerGpuRelease).not.toHaveBeenCalled()
    await ready()
    expect(mocks.registerGpuRelease).toHaveBeenCalledExactlyOnceWith()
  })

  it("exits a secondary process before initializing any application resources", async () => {
    mocks.requestSingleInstanceLock.mockReturnValue(false)
    await import("./main")
    await ready()
    expect(mocks.quit).toHaveBeenCalledOnce()
    expect(mocks.whenReady).not.toHaveBeenCalled()
    for (const initialize of [
      mocks.handle, mocks.openSecretKey, mocks.startBackend, createWindow, mocks.createTray,
      mocks.registerLocale, mocks.registerNotifications, mocks.registerPomodoro,
      mocks.registerStartupSettings, mocks.registerCaptureShortcut, mocks.registerUpdates,
      mocks.registerDirectoryPicker, mocks.registerGpuRelease,
    ]) expect(initialize).not.toHaveBeenCalled()
    expect(app.listenerCount("second-instance")).toBe(0)
    expect(app.listenerCount("will-quit")).toBe(0)
  })

  it("reopens the same hidden window without reloading or navigating during a pomodoro", async () => {
    mocks.isPomodoroActive.mockReturnValue(true)
    await import("./main")
    await ready()
    const window = windows[0]
    window.emit("ready-to-show")
    const close = { preventDefault: vi.fn() }
    window.emit("close", close)
    expect(close.preventDefault).toHaveBeenCalledOnce()
    expect(window.hide).toHaveBeenCalledOnce()
    window.show.mockClear()

    launchAgain()

    expect(window.show).toHaveBeenCalledOnce()
    expect(window.focus).toHaveBeenCalledOnce()
    expect(window.webContents.send).not.toHaveBeenCalled()
    expect(mocks.loadRenderer).toHaveBeenCalledOnce()
    expect(createWindow).toHaveBeenCalledOnce()
    expect(mocks.startBackend).toHaveBeenCalledOnce()
    expect(mocks.createTray).toHaveBeenCalledOnce()
    expect(mocks.registerUpdates).toHaveBeenCalledOnce()
  })

  it.each([false, true])("focuses the existing visible window (minimized=%s)", async (minimized) => {
    await import("./main")
    await ready()
    const window = windows[0]
    window.isMinimized.mockReturnValue(minimized)
    launchAgain()
    expect(window.restore).toHaveBeenCalledTimes(minimized ? 1 : 0)
    expect(window.show).toHaveBeenCalledOnce()
    expect(window.focus).toHaveBeenCalledOnce()
    expect(createWindow).toHaveBeenCalledOnce()
    expect(mocks.loadRenderer).toHaveBeenCalledOnce()
    expect(window.webContents.send).not.toHaveBeenCalled()
  })

  it.each([false, true])("coalesces launches during startup (hidden=%s)", async (hidden) => {
    mocks.isHiddenStartup.mockReturnValue(hidden)
    await import("./main")
    launchAgain()
    launchAgain()
    expect(createWindow).not.toHaveBeenCalled()
    expect(mocks.startBackend).not.toHaveBeenCalled()
    await ready()
    launchAgain()
    launchAgain()
    expect(createWindow).toHaveBeenCalledOnce()
    expect(mocks.loadRenderer).toHaveBeenCalledOnce()
    expect(mocks.startBackend).toHaveBeenCalledOnce()
    expect(mocks.createTray).toHaveBeenCalledOnce()
    expect(mocks.registerUpdates).toHaveBeenCalledOnce()
    expect(windows[0].webContents.send).not.toHaveBeenCalled()
  })

  it("creates a main window on demand after a hidden startup", async () => {
    mocks.isHiddenStartup.mockReturnValue(true)
    await import("./main")
    await ready()
    expect(createWindow).not.toHaveBeenCalled()
    launchAgain()
    launchAgain()
    expect(createWindow).toHaveBeenCalledOnce()
    expect(mocks.startBackend).toHaveBeenCalledOnce()
    expect(mocks.createTray).toHaveBeenCalledOnce()
    expect(mocks.registerUpdates).toHaveBeenCalledOnce()
  })

  it.each([false, true])("ignores hidden secondary launches before and after startup (hidden=%s)", async (hidden) => {
    mocks.isHiddenStartup.mockReturnValue(hidden)
    await import("./main")
    launchAgain(["--hidden", "--no-sandbox"])
    await ready()
    launchAgain(["--hidden"])
    expect(createWindow).toHaveBeenCalledTimes(hidden ? 0 : 1)
    if (!hidden) {
      expect(windows[0].show).not.toHaveBeenCalled()
      expect(windows[0].focus).not.toHaveBeenCalled()
    }
  })

  it("opens Updates from a native notification after hidden startup", async () => {
    mocks.isHiddenStartup.mockReturnValue(true)
    await import("./main")
    await ready()
    const openRoute = mocks.registerNotifications.mock.calls[0][1] as (route: string) => void
    openRoute("/settings?tab=updates")
    expect(mocks.loadRenderer).toHaveBeenCalledWith(windows[0], "/settings?tab=updates")
    openRoute("/settings?tab=updates")
    expect(windows[0].webContents.send).toHaveBeenCalledWith("app:navigate", "/settings?tab=updates")
    expect(mocks.registerUpdates).toHaveBeenCalledOnce()
  })

  it("recreates a destroyed main window without restarting background resources", async () => {
    await import("./main")
    await ready()
    windows[0].isDestroyed.mockReturnValue(true)
    launchAgain()
    launchAgain()
    expect(createWindow).toHaveBeenCalledTimes(2)
    expect(mocks.startBackend).toHaveBeenCalledOnce()
    expect(mocks.createTray).toHaveBeenCalledOnce()
    expect(mocks.registerUpdates).toHaveBeenCalledOnce()
  })

  it.each([undefined, "/pomodoro"])("recreates a window destroyed by a tray close at route %s", async (route) => {
    await import("./main")
    await ready()
    const closing = { preventDefault: vi.fn() }
    windows[0].emit("close", closing)
    expect(closing.preventDefault).not.toHaveBeenCalled()
    expect(windows[0].hide).not.toHaveBeenCalled()
    expect(mocks.quit).not.toHaveBeenCalled()
    windows[0].emit("closed")
    const openRoute = mocks.createTray.mock.calls[0][1] as (route?: string) => void
    openRoute(route)
    expect(createWindow).toHaveBeenCalledTimes(2)
    expect(mocks.loadRenderer).toHaveBeenLastCalledWith(windows[1], route)
    expect(windows[1].webContents.send).not.toHaveBeenCalled()
    expect(windows[0].show).not.toHaveBeenCalled()
    expect(mocks.startBackend).toHaveBeenCalledOnce()
    expect(mocks.createTray).toHaveBeenCalledOnce()
  })

  it.each([[true, false], [false, true]])("restores a recreated window as maximized=%s, fullScreen=%s", async (maximized, fullScreen) => {
    await import("./main")
    await ready()
    windows[0].emit("closed")
    mocks.loadWindowState.mockReturnValue({ maximized, fullScreen })
    launchAgain()
    windows[1].emit("ready-to-show")
    expect(windows[1].maximize).toHaveBeenCalledTimes(maximized ? 1 : 0)
    expect(windows[1].setFullScreen).toHaveBeenCalledTimes(fullScreen ? 1 : 0)
    expect(windows[1].show).toHaveBeenCalledOnce()
  })

  it("stays in the tray when closing the window aborts its load", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {})
    let abortLoad!: (error: Error) => void
    mocks.loadRenderer.mockReturnValueOnce(new Promise((_resolve, reject) => { abortLoad = reject }))
    await import("./main")
    await ready()
    windows[0].emit("close", { preventDefault: vi.fn() })
    abortLoad(new Error("ERR_FAILED"))
    await new Promise((resolve) => setTimeout(resolve))
    expect(mocks.quit).not.toHaveBeenCalled()
    expect(error).not.toHaveBeenCalled()
    error.mockRestore()
  })

  it("quits when a live window cannot load the interface", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {})
    mocks.loadRenderer.mockRejectedValueOnce(new Error("ERR_FILE_NOT_FOUND"))
    await import("./main")
    await ready()
    await new Promise((resolve) => setTimeout(resolve))
    expect(mocks.quit).toHaveBeenCalledOnce()
    expect(error).toHaveBeenCalledOnce()
    error.mockRestore()
  })

  it("keeps tray navigation, activation and Quit working after reopening", async () => {
    await import("./main")
    await ready()
    launchAgain()
    const openRoute = mocks.createTray.mock.calls[0][1] as (route?: string) => void
    openRoute("/pomodoro")
    expect(windows[0].webContents.send).toHaveBeenCalledExactlyOnceWith("app:navigate", "/pomodoro")
    app.emit("activate")
    expect(createWindow).toHaveBeenCalledOnce()
    app.emit("before-quit")
    const close = { preventDefault: vi.fn() }
    windows[0].emit("close", close)
    expect(close.preventDefault).not.toHaveBeenCalled()
    expect(backend.stop).toHaveBeenCalledOnce()
    app.emit("will-quit")
    expect(mocks.unregisterCaptureShortcut).toHaveBeenCalledOnce()
  })

  it("does not open a pending window if initialization fails", async () => {
    mocks.openSecretKey.mockReturnValue(null)
    await import("./main")
    launchAgain()
    await ready()
    launchAgain()
    expect(mocks.openSecretKey).toHaveBeenCalledWith("/tmp/life-board-test")
    expect(mocks.quit).toHaveBeenCalledOnce()
    expect(createWindow).not.toHaveBeenCalled()
    expect(mocks.startBackend).not.toHaveBeenCalled()
  })

  it.each([false, true])("confirms a secrets reset only after the backend is ready (reset=%s)", async (resetSecrets) => {
    const key = Buffer.alloc(32, 5)
    let finish!: (url: string) => void
    backend.url = new Promise<string>((resolve) => { finish = resolve })
    mocks.openSecretKey.mockReturnValue({ key, resetSecrets })
    await import("./main")
    await ready()
    expect(mocks.startBackend).toHaveBeenCalledWith(expect.objectContaining({ key, resetSecrets, dataDir: "/tmp/life-board-test" }))
    expect(mocks.confirmSecretsReset).not.toHaveBeenCalled()
    finish("http://127.0.0.1:1234")
    await new Promise((resolve) => setTimeout(resolve))
    expect(mocks.confirmSecretsReset).toHaveBeenCalledTimes(resetSecrets ? 1 : 0)
  })

  it("keeps the reset pending when the backend exits before it is ready", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {})
    mocks.startBackend.mockImplementation(() => ({ url: Promise.reject(new Error("exited")), stop: vi.fn() }))
    mocks.openSecretKey.mockReturnValue({ key: Buffer.alloc(32), resetSecrets: true })
    await import("./main")
    await ready()
    await new Promise((resolve) => setTimeout(resolve))
    expect(mocks.confirmSecretsReset).not.toHaveBeenCalled()
  })
})

describe("secret key export", () => {
  const settle = () => new Promise((resolve) => setTimeout(resolve))

  it.each([0, 3, 4])("exits with the export's code %i and starts nothing else", async (code) => {
    mocks.isSecretKeyExport.mockReturnValue(true)
    mocks.exportSecretKey.mockResolvedValue(code)
    await import("./main")
    expect(mocks.exportSecretKey).not.toHaveBeenCalled()
    await ready()
    await settle()
    expect(mocks.exportSecretKey).toHaveBeenCalledExactlyOnceWith("/tmp/life-board-test")
    expect(mocks.exit).toHaveBeenCalledExactlyOnceWith(code)
    for (const initialize of [
      mocks.requestSingleInstanceLock, mocks.handle, mocks.openSecretKey, mocks.startBackend, createWindow,
      mocks.createTray, mocks.registerNotifications, mocks.registerPomodoro, mocks.registerCaptureShortcut,
      mocks.registerUpdates, mocks.registerGpuRelease, mocks.quit,
    ]) expect(initialize).not.toHaveBeenCalled()
    expect(app.listenerCount("second-instance")).toBe(0)
  })

  it("exits with the failure code when the export throws", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {})
    mocks.isSecretKeyExport.mockReturnValue(true)
    mocks.exportSecretKey.mockRejectedValue(new Error("disk full"))
    await import("./main")
    await ready()
    await settle()
    expect(mocks.exit).toHaveBeenCalledExactlyOnceWith(1)
  })
})

function fakeResident() {
  const client = {
    channel: { name: "resident" }, send: vi.fn(), requestStartupSettings: vi.fn(), onOpen: vi.fn(), onQuit: vi.fn(),
    getShortcut: vi.fn().mockResolvedValue(null), onOpenCapture: vi.fn(),
    expectFocus: vi.fn(), quitApp: vi.fn(),
  }
  mocks.connectResident.mockReturnValue(client)
  mocks.createLineChannel.mockReturnValue({ name: "stdio" })
  return client
}

describe("window of the resident process", () => {
  beforeEach(() => vi.stubEnv("LIFE_BOARD_RESIDENT_URL", "http://127.0.0.1:4321"))

  it("uses its API and leaves the key, backend, tray and shortcut to it", async () => {
    const resident = fakeResident()
    await import("./main")
    await ready()
    const invoke = (channel: string) => mocks.handle.mock.calls.find(([name]) => name === channel)?.[1]({})
    await expect(invoke("api:get-base-url")).resolves.toBe("http://127.0.0.1:4321")
    expect(mocks.registerCaptureIpc).toHaveBeenCalledExactlyOnceWith(resident.getShortcut)
    expect(createWindow).toHaveBeenCalledOnce()
    for (const owned of [
      mocks.openSecretKey, mocks.startBackend, mocks.createTray, mocks.registerCaptureShortcut, mocks.registerGpuRelease,
    ]) expect(owned).not.toHaveBeenCalled()
    // The resident process owns the timer, the notifications, the language and the startup options.
    expect(mocks.createLineChannel).toHaveBeenCalledExactlyOnceWith(process.stdin, process.stdout)
    expect(mocks.connectResident).toHaveBeenCalledExactlyOnceWith({ name: "stdio" }, expect.any(Function))
    expect(mocks.registerPomodoro).toHaveBeenCalledExactlyOnceWith(resident.channel, { notify: false })
    expect(mocks.registerLocale).toHaveBeenCalledExactlyOnceWith(resident)
    expect(mocks.registerNotifications).toHaveBeenCalledExactlyOnceWith("/icon.png", expect.any(Function), resident)
    expect(mocks.registerStartupSettings).toHaveBeenCalledExactlyOnceWith("/tmp/life-board-test", resident)
    expect(mocks.registerUpdates).toHaveBeenCalledExactlyOnceWith(resident)
  })

  it("starts with just capture and can open the main window afterwards", async () => {
    vi.stubGlobal("process", Object.create(process, { argv: { value: [...process.argv, "--capture-only"] } }))
    const resident = fakeResident()
    await import("./main")
    await ready()
    expect(createWindow).not.toHaveBeenCalled()
    const [openCapture] = resident.onOpenCapture.mock.calls[0] as [(token?: string) => boolean]
    expect(openCapture("test-token")).toBe(true)
    expect(mocks.openCaptureWindow).toHaveBeenCalledExactlyOnceWith("/icon.png", "test-token", expect.any(Function))
    const [,, closed] = mocks.openCaptureWindow.mock.calls[0] as [string, string, () => void]
    closed()
    expect(resident.send).toHaveBeenCalledWith({ type: "capture-closed" })
    expect(createWindow).not.toHaveBeenCalled()
    launchAgain(["--capture-activation-helper"])
    expect(mocks.focusCaptureWindow).toHaveBeenCalledOnce()
    expect(createWindow).not.toHaveBeenCalled()
    launchAgain()
    expect(createWindow).toHaveBeenCalledOnce()
    expect(resident.send).toHaveBeenCalledWith({ type: "main-window-opened" })
  })

  it("opens the first window on the route the resident process asked for", async () => {
    fakeResident()
    mocks.routeFromArguments.mockReturnValue("/pomodoro")
    await import("./main")
    await ready()
    expect(mocks.loadRenderer).toHaveBeenCalledExactlyOnceWith(windows[0], "/pomodoro")
  })

  it("brings the window to the front on request, and reports a focus the shell refused", async () => {
    const resident = fakeResident()
    await import("./main")
    await ready()
    const window = windows[0]
    const [onOpen] = resident.onOpen.mock.calls[0] as [(request: { route?: string; activationToken?: string }) => void]
    onOpen({ route: "/pomodoro", activationToken: "focus-token" })
    expect(process.env.XDG_ACTIVATION_TOKEN).toBe("focus-token")
    expect(window.show).toHaveBeenCalledOnce()
    expect(window.focus).toHaveBeenCalledOnce()
    expect(window.webContents.send).toHaveBeenCalledExactlyOnceWith("app:navigate", "/pomodoro")
    const [isFocused] = resident.expectFocus.mock.calls[0] as [() => boolean]
    expect(isFocused()).toBe(true)
    window.isFocused.mockReturnValue(false)
    expect(isFocused()).toBe(false)

    delete process.env.XDG_ACTIVATION_TOKEN
    onOpen({})
    expect(process.env.XDG_ACTIVATION_TOKEN).toBeUndefined()
    expect(resident.expectFocus).toHaveBeenCalledTimes(2)
  })

  it("quits when the resident process asks it to", async () => {
    const resident = fakeResident()
    await import("./main")
    await ready()
    const [onQuit] = resident.onQuit.mock.calls[0] as [() => void]
    onQuit()
    expect(mocks.quit).toHaveBeenCalledOnce()
  })

  it("shows a message and exits when the resident process is gone, unless it was quitting", async () => {
    fakeResident()
    await import("./main")
    await ready()
    const [, lost] = mocks.connectResident.mock.calls[0] as [unknown, () => void]
    vi.spyOn(console, "error").mockImplementation(() => {})
    lost()
    expect(mocks.showErrorBox).toHaveBeenCalledExactlyOnceWith("resident.lost", "resident.lostDetail")
    expect(mocks.exit).toHaveBeenCalledExactlyOnceWith(1)

    mocks.showErrorBox.mockClear()
    mocks.exit.mockClear()
    app.emit("before-quit")
    lost()
    expect(mocks.showErrorBox).not.toHaveBeenCalled()
    expect(mocks.exit).not.toHaveBeenCalled()
  })

  it("ignores the route argument outside the resident process", async () => {
    vi.unstubAllEnvs()
    await import("./main")
    await ready()
    expect(mocks.routeFromArguments).not.toHaveBeenCalled()
    expect(mocks.connectResident).not.toHaveBeenCalled()
    expect(mocks.loadRenderer).toHaveBeenCalledExactlyOnceWith(windows[0], undefined)
  })
})

describe("app:open-external", () => {
  it("opens only allow-listed links in the default browser", async () => {
    await import("./main")
    await ready()
    const { shell } = await import("electron")
    const handler = mocks.handle.mock.calls.find(([channel]) => channel === "app:open-external")?.[1] as
      (event: unknown, url: unknown) => unknown

    const allowed = [
      "https://accounts.google.com/o/oauth2/v2/auth?state=s", "https://github.com/me",
      "https://www.google.com/calendar/event?eid=abc", "https://calendar.google.com/calendar/u/0/r",
    ]
    for (const url of allowed) handler({}, url)
    for (const url of [
      "https://accounts.google.com.evil.example/o/oauth2/", "https://example.com/", 7, "https://console.cloud.google.com/apis",
      "https://www.google.com.evil.example/calendar/", "https://calendar.google.com.evil.example/", "https://www.google.com/search?q=calendar",
      "http://calendar.google.com/", "https://evil.example/https://calendar.google.com/",
    ]) handler({}, url)

    expect(vi.mocked(shell.openExternal).mock.calls.map(([url]) => url)).toEqual(allowed)
  })
})
