import { EventEmitter } from "node:events"
import { beforeEach, describe, expect, it, vi } from "vitest"
import type { BrowserWindow } from "electron"

const mocks = vi.hoisted(() => ({
  windows: [] as FakeWindow[],
  ipc: new Map<string, (event: { sender: unknown }) => void>(),
  loadRenderer: vi.fn().mockResolvedValue(undefined),
}))

class FakeWindow extends EventEmitter {
  static getAllWindows() { return mocks.windows }

  isDestroyed = vi.fn(() => false)
  isFocused = vi.fn(() => false)
  show = vi.fn()
  focus = vi.fn()
  destroy = vi.fn()
  setAlwaysOnTop = vi.fn()
  setVisibleOnAllWorkspaces = vi.fn()
  webContents = { send: vi.fn() }

  constructor() {
    super()
    mocks.windows.push(this)
  }

  close = vi.fn(() => {
    mocks.windows.splice(mocks.windows.indexOf(this), 1)
    this.emit("closed")
  })
}

vi.mock("electron", () => ({
  BrowserWindow: FakeWindow,
  ipcMain: { handle: vi.fn(), on: (event: string, handler: never) => mocks.ipc.set(event, handler) },
  globalShortcut: { register: vi.fn(() => true), unregisterAll: vi.fn() },
}))
vi.mock("./renderer", () => ({ loadRenderer: mocks.loadRenderer, secureWebPreferences: {} }))
vi.mock("./capture-activation", () => ({ requestCaptureActivation: vi.fn() }))

function captureEvent(event: string, window: FakeWindow) {
  mocks.ipc.get(event)?.({ sender: window.webContents })
}

describe("capture window", () => {
  beforeEach(() => {
    for (const window of [...mocks.windows]) window.close()
    mocks.ipc.clear()
    vi.clearAllMocks()
  })

  it("reuses a capture even if the shortcut fires twice during startup", async () => {
    const { openCaptureWindow, isCaptureWindow } = await import("./capture-window")
    openCaptureWindow("/icon.png", undefined, vi.fn())
    openCaptureWindow("/icon.png", undefined, vi.fn())
    expect(mocks.windows).toHaveLength(1)
    const [window] = mocks.windows
    expect(isCaptureWindow(window as unknown as BrowserWindow)).toBe(true)
    expect(mocks.loadRenderer).toHaveBeenCalledExactlyOnceWith(window, "/capture")
    expect(window.show).not.toHaveBeenCalled()
    window.emit("ready-to-show")
    expect(window.focus).toHaveBeenCalledOnce()
  })

  it("sends a save from capture to the main window and closes only capture", async () => {
    const { openCaptureWindow, registerCaptureIpc } = await import("./capture-window")
    const main = new FakeWindow()
    registerCaptureIpc(() => null)
    openCaptureWindow("/icon.png", undefined, vi.fn())
    const capture = mocks.windows[1]
    captureEvent("capture:saved", main)
    captureEvent("capture:close", main)
    expect(capture.close).not.toHaveBeenCalled()
    captureEvent("capture:saved", capture)
    captureEvent("capture:close", capture)
    expect(main.webContents.send).toHaveBeenCalledExactlyOnceWith("capture:saved")
    expect(capture.webContents.send).not.toHaveBeenCalled()
    expect(mocks.windows).toEqual([main])
  })

  it("can close the only capture window and open a fresh one", async () => {
    const { openCaptureWindow, registerCaptureIpc } = await import("./capture-window")
    registerCaptureIpc(() => null)
    openCaptureWindow("/icon.png", undefined, vi.fn())
    const [first] = mocks.windows
    captureEvent("capture:close", first)
    expect(mocks.windows).toHaveLength(0)
    openCaptureWindow("/icon.png", undefined, vi.fn())
    expect(mocks.windows).toHaveLength(1)
    expect(mocks.windows[0]).not.toBe(first)
  })
})
