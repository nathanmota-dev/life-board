import { app, BrowserWindow, dialog, ipcMain, shell } from "electron"
import icon from "../resources/icon.png?asset"
import { isClosingToTray, isQuitting, registerAppLifecycle, residentUrl, trackMainWindowClose } from "./app-lifecycle"
import { startBackend } from "./backend"
import type { Backend } from "./backend"
import { applyChromiumSwitches } from "./chromium-switches"
import { createLineChannel } from "./line-channel"
import { focusCaptureWindow, openCaptureWindow, registerCaptureIpc, registerCaptureShortcut, unregisterCaptureShortcut } from "./capture-window"
import { CAPTURE_ACTIVATION_HELPER, forwardCaptureActivation } from "./capture-activation"
import { registerDirectoryPicker } from "./directory-picker"
import { isAllowedExternalLink } from "./external-links"
import { registerGpuRelease } from "./gpu-release"
import { registerLocale, t } from "./locale"
import { isHiddenStartup } from "./login-item"
import { registerNotifications } from "./notifications"
import { registerUpdates } from "./register-updates"
import { registerPomodoro } from "./pomodoro"
import { loadRenderer, secureWebPreferences } from "./renderer"
import { connectResident, routeFromArguments } from "./resident"
import type { ResidentClient } from "./resident"
import { confirmSecretsReset } from "./secret-key"
import type { SecretKey } from "./secret-key"
import { exportSecretKey, ExportExitCode, isSecretKeyExport } from "./secret-key-export"
import { openSecretKey } from "./secret-key-recovery"
import { registerStartupSettings } from "./startup-settings"
import { createTray } from "./tray"
import { defaultBounds, loadWindowState, trackWindowState } from "./window-state"

applyChromiumSwitches()

let backend: Backend | null = null
let apiBaseUrl: Promise<string> | null = null
let mainWindow: BrowserWindow | null = null
let resident: ResidentClient | null = null

function createWindow(route?: string) {
  const dataDir = app.getPath("userData")
  const state = loadWindowState(dataDir)
  const window = new BrowserWindow({
    title: "Life Board",
    icon,
    ...(state.bounds ?? defaultBounds()),
    minWidth: 640,
    minHeight: 480,
    show: false,
    autoHideMenuBar: true,
    backgroundColor: "#ffffff",
    webPreferences: secureWebPreferences,
  })
  mainWindow = window
  resident?.send({ type: "main-window-opened" })
  trackMainWindowClose(window)
  window.on("closed", () => {
    if (mainWindow === window) mainWindow = null
  })

  window.once("ready-to-show", () => {
    if (state.fullScreen) window.setFullScreen(true)
    else if (state.maximized) window.maximize()
    window.show()
    trackWindowState(window, dataDir)
  })
  void loadRenderer(window, route).catch((error: unknown) => {
    // The load rejects before the window reports being destroyed.
    if (isClosingToTray(window)) return
    console.error("Não foi possível carregar a interface:", error)
    app.quit()
  })
}

/** Brings the main window to the front (reopening it if it was closed), optionally at `route`. */
function showMainWindow(route?: string) {
  if (!mainWindow || mainWindow.isDestroyed()) return createWindow(route)
  if (mainWindow.isMinimized()) mainWindow.restore()
  mainWindow.show()
  mainWindow.focus()
  if (route) mainWindow.webContents.send("app:navigate", route)
}

function launchBackend({ key, resetSecrets }: SecretKey) {
  backend = startBackend({
    isPackaged: app.isPackaged, appPath: app.getAppPath(), resourcesPath: process.resourcesPath, platform: process.platform,
    dataDir: app.getPath("userData"), key, resetSecrets,
  })
  return backend.url
}

/** The resident process is gone with the API, so there is nothing left for this window to show. */
function residentLost() {
  if (isQuitting()) return
  console.error("O processo residente encerrou; a janela também vai encerrar.")
  dialog.showErrorBox(t("resident.lost"), t("resident.lostDetail"))
  app.exit(1)
}

if (residentUrl && process.argv.includes(CAPTURE_ACTIVATION_HELPER)) {
  forwardCaptureActivation()
} else if (isSecretKeyExport()) {
  // Only hands the key to the resident process: no lock, window, tray, backend or updater.
  void app.whenReady()
    .then(() => exportSecretKey(app.getPath("userData")))
    .then((code) => app.exit(code), (error: unknown) => {
      console.error("Não foi possível exportar a chave dos segredos:", error)
      app.exit(ExportExitCode.failed)
    })
} else if (!app.requestSingleInstanceLock()) {
  app.quit()
} else {
  let initialized = false
  let openRequested = false

  app.on("second-instance", (_event, argv) => {
    if (residentUrl && argv.includes(CAPTURE_ACTIVATION_HELPER)) {
      focusCaptureWindow()
      return
    }
    if (argv.includes("--hidden")) return
    if (initialized) showMainWindow()
    else openRequested = true
  })

  void app.whenReady().then(() => {
    if (process.platform === "darwin") app.dock?.setIcon(icon)
    if (process.platform === "win32") app.setAppUserModelId("dev.nathanmota.lifeboard")

    ipcMain.handle("app:get-version", () => app.getVersion())

    // The resident process owns the API, the timer, the tray and the notifications: this is a window.
    if (residentUrl) resident = connectResident(createLineChannel(process.stdin, process.stdout), residentLost)
    resident?.onQuit(() => app.quit())
    resident?.onOpenCapture((token) => {
      if (isQuitting()) return false
      openCaptureWindow(icon, token, () => {
        if (!mainWindow || mainWindow.isDestroyed()) resident?.send({ type: "capture-closed" })
      })
      return true
    })
    resident?.onOpen(({ route, activationToken }) => {
      // Lets the shell give the window the focus on Wayland.
      if (activationToken) process.env.XDG_ACTIVATION_TOKEN = activationToken
      showMainWindow(route)
      resident?.expectFocus(() => mainWindow?.isFocused() ?? false)
    })

    ipcMain.handle("api:get-base-url", () => apiBaseUrl)
    // Only allow-listed links leave the app (see `external-links.ts`); everything else is refused.
    ipcMain.handle("app:open-external", (_event, url: unknown) => {
      if (isAllowedExternalLink(url)) return shell.openExternal(url)
    })
    if (residentUrl) {
      apiBaseUrl = Promise.resolve(residentUrl)
    } else {
      const secretKey = openSecretKey(app.getPath("userData"))
      if (!secretKey) {
        app.quit()
        return
      }
      apiBaseUrl = launchBackend(secretKey)
      apiBaseUrl.then(
        () => { if (secretKey.resetSecrets) confirmSecretsReset(app.getPath("userData")) },
        (error: unknown) => console.error(error),
      )
    }

    registerLocale(resident)
    registerNotifications(icon, showMainWindow, resident)
    // The timer runs in the API either way. The resident process shows its notification and plays its sound.
    const timerChannel = resident ? resident.channel : backend?.channel
    if (timerChannel) registerPomodoro(timerChannel, { notify: !resident })
    registerStartupSettings(app.getPath("userData"), resident)
    registerDirectoryPicker()
    registerAppLifecycle()
    registerUpdates(resident)
    const getShortcut = resident ? resident.getShortcut : registerCaptureShortcut(icon)
    registerCaptureIpc(getShortcut)
    if (!residentUrl) {
      registerGpuRelease()
      void createTray(icon, showMainWindow)
      app.on("will-quit", unregisterCaptureShortcut)
    }
    const captureOnly = resident && process.argv.includes("--capture-only")
    if (openRequested || (!captureOnly && !isHiddenStartup())) {
      showMainWindow(resident ? routeFromArguments(process.argv) : undefined)
    }
    initialized = true

    app.on("activate", () => {
      showMainWindow()
    })
  })

  app.on("before-quit", () => {
    backend?.stop()
    backend = null
  })

}
