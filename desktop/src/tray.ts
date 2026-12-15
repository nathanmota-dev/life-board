import { app, Menu, Tray } from "electron"
import { onLanguageChange, t } from "./locale"
import { dispatchPomodoro, getPomodoroState, onPomodoroChange } from "./pomodoro"
import type { PomodoroCommand, PomodoroState } from "../../web/src/types/pomodoro"
import { trayHostOnBus, waitForTrayHost } from "./tray-host"
import { appTrayIcon, ringIcon } from "./tray-icon"

// The top-bar icon: shows the pomodoro's progress as a ring, its time left on
// hover, and quick controls in its menu.

const FOCUS_COLOR = "#FF892B"
const BREAK_COLOR = "#34C759"
// The ring redraws in steps rather than every second; Linux re-sends the icon over D-Bus.
const RING_STEPS = 60

let tray: Tray | null = null
let ticker: NodeJS.Timeout | undefined
let iconKey = ""
let menuKey = ""
let toolTip = ""

function remainingAt(state: PomodoroState, now: number) {
  return state.status === "running" && state.endsAt !== null ? Math.max(0, state.endsAt - now) : state.remainingMs
}

function send(command: PomodoroCommand) {
  dispatchPomodoro(command).catch((error: unknown) => console.error("O pomodoro não respondeu:", error))
}

function formatTime(ms: number) {
  const total = Math.ceil(ms / 1000)
  const minutes = Math.floor(total / 60)
  return `${String(minutes).padStart(2, "0")}:${String(total % 60).padStart(2, "0")}`
}

function statusLabel(state: PomodoroState, remaining: number, forMenu: boolean) {
  const phase = t(`phase.${state.phase}`)
  const time = formatTime(remaining)
  if (state.status === "idle") return t("tray.idle", { time })
  if (state.status === "paused") return t("tray.paused", { phase, time })
  return forMenu ? t("tray.menuRunning", { phase, minutes: Math.ceil(remaining / 60_000) }) : t("tray.running", { phase, time })
}

function updateIcon(state: PomodoroState, remaining: number, iconPath: string) {
  const progress = state.durationMs ? 1 - remaining / state.durationMs : 0
  const step = Math.floor(progress * RING_STEPS)
  const key = state.status === "idle" ? "idle" : `${state.phase}:${state.status}:${step}`
  if (!tray || key === iconKey) return
  iconKey = key
  tray.setImage(
    state.status === "idle"
      ? appTrayIcon(iconPath)
      : ringIcon(step / RING_STEPS, state.phase === "focus" ? FOCUS_COLOR : BREAK_COLOR, state.status === "paused"),
  )
}

// On Linux every tooltip change also republishes the whole menu over D-Bus, which
// makes an open menu flash. There the tooltip uses the menu's minutes, so both
// change together once a minute instead of every second.
function updateToolTip(text: string) {
  if (!tray || text === toolTip) return
  toolTip = text
  tray.setToolTip(text)
}

// Linux only picks up menu changes through a new menu, so it's rebuilt when its text changes.
function updateMenu(state: PomodoroState, remaining: number, openRoute: (route?: string) => void) {
  const status = statusLabel(state, remaining, true)
  const key = `${status}:${state.status}`
  if (!tray || key === menuKey) return
  menuKey = key
  const toggleLabel = state.status === "running" ? t("tray.pause") : state.status === "paused" ? t("tray.resume") : t("tray.start")

  tray.setContextMenu(
    Menu.buildFromTemplate([
      { label: status, enabled: false },
      { type: "separator" },
      { label: toggleLabel, click: () => send({ type: "toggle" }) },
      { label: t("tray.skip"), click: () => send({ type: "skip" }) },
      { label: t("tray.reset"), enabled: state.status !== "idle", click: () => send({ type: "reset" }) },
      { type: "separator" },
      { label: t("tray.openPomodoro"), click: () => openRoute("/pomodoro") },
      { label: t("tray.open"), click: () => openRoute() },
      { type: "separator" },
      { label: t("tray.quit"), click: () => app.quit() },
    ]),
  )
}

export async function createTray(iconPath: string, openRoute: (route?: string) => void) {
  // Asked before the Tray exists, so a host that Chromium misses was also missed here.
  const hostOnBus = process.platform === "linux" ? await trayHostOnBus() : null

  const render = () => {
    const state = getPomodoroState()
    if (!state) return // The menu and icon appear with the API's first state.
    const remaining = remainingAt(state, Date.now())
    updateToolTip(state.status === "idle" ? "Life Board" : statusLabel(state, remaining, process.platform === "linux"))
    updateIcon(state, remaining, iconPath)
    updateMenu(state, remaining, openRoute)
  }

  const build = () => {
    tray?.destroy()
    tray = new Tray(appTrayIcon(iconPath))
    iconKey = ""
    menuKey = ""
    toolTip = ""
    // Windows opens the app on a click; Linux and macOS show the menu instead.
    if (process.platform === "win32") tray.on("click", () => openRoute("/pomodoro"))
  }

  const sync = (state: PomodoroState) => {
    clearInterval(ticker)
    if (state.status === "running") ticker = setInterval(render, 1000)
    render()
  }

  build()
  onPomodoroChange(sync)
  onLanguageChange(() => {
    menuKey = ""
    toolTip = ""
    render()
  })
  const current = getPomodoroState()
  if (current) sync(current)

  if (hostOnBus === false && await waitForTrayHost()) {
    build()
    render()
  }
}
