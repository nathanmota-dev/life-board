import { BrowserWindow, globalShortcut, ipcMain } from "electron"
import { requestCaptureActivation } from "./capture-activation"
import { loadRenderer, secureWebPreferences } from "./renderer"

const ACCELERATOR = "CommandOrControl+Shift+Space"

let capture: { window: BrowserWindow; ready: boolean; token?: string; activating: boolean } | null = null

export function focusCaptureWindow() {
  if (capture?.ready && !capture.window.isDestroyed()) {
    capture.window.show()
    capture.window.focus()
  }
}

function activateCapture() {
  const current = capture
  if (!current?.ready || current.activating) return
  const token = current.token
  current.token = undefined
  if (token) {
    current.activating = true
    requestCaptureActivation(token, () => {
      current.activating = false
      if (capture === current && !current.window.isFocused()) focusCaptureWindow()
    })
  } else {
    focusCaptureWindow()
  }
}

export function openCaptureWindow(icon: string, token?: string, onClosed?: () => void) {
  if (capture && !capture.window.isDestroyed()) {
    if (token && !capture.activating) capture.token = token
    activateCapture()
    return
  }

  const normalWindow = Boolean(onClosed) && process.env.XDG_SESSION_TYPE === "wayland"
  const window = new BrowserWindow({
    title: "Life Board",
    icon,
    width: 560,
    height: 200,
    useContentSize: normalWindow,
    autoHideMenuBar: true,
    show: false,
    frame: normalWindow,
    resizable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    skipTaskbar: !normalWindow,
    alwaysOnTop: !normalWindow,
    backgroundColor: "#ffffff",
    webPreferences: secureWebPreferences,
  })
  const current = { window, ready: false, token, activating: false }
  capture = current
  if (!normalWindow) {
    window.setAlwaysOnTop(true, "floating")
    window.setVisibleOnAllWorkspaces(true)
  }
  window.once("ready-to-show", () => {
    current.ready = true
    activateCapture()
  })
  window.once("closed", () => {
    if (capture === current) capture = null
    onClosed?.()
  })

  void loadRenderer(window, "/capture").catch((error: unknown) => {
    if (window.isDestroyed()) return
    console.error("Não foi possível abrir a janela de captura:", error)
    window.destroy()
  })
}

export function registerCaptureIpc(getShortcut: () => string | null | Promise<string | null>) {
  ipcMain.handle("capture:get-shortcut", getShortcut)
  ipcMain.on("capture:close", (event) => {
    if (capture && event.sender === capture.window.webContents) capture.window.close()
  })
  ipcMain.on("capture:saved", (event) => {
    if (event.sender !== capture?.window.webContents) return
    for (const window of BrowserWindow.getAllWindows()) {
      if (window !== capture.window) window.webContents.send("capture:saved")
    }
  })
}

/** The standalone Electron shell still owns its global shortcut. */
export function registerCaptureShortcut(icon: string) {
  let label: string | null = null
  try {
    if (globalShortcut.register(ACCELERATOR, () => openCaptureWindow(icon))) {
      label = process.platform === "darwin" ? "Cmd+Shift+Space" : "Ctrl+Shift+Space"
    } else {
      console.error(`Não foi possível registrar o atalho ${ACCELERATOR}; ele pode estar em uso por outro aplicativo.`)
    }
  } catch (error) {
    console.error(`Não foi possível registrar o atalho ${ACCELERATOR}:`, error)
  }
  return () => label
}

export function unregisterCaptureShortcut() {
  globalShortcut.unregisterAll()
}

export function isCaptureWindow(window: BrowserWindow) {
  return window === capture?.window
}
