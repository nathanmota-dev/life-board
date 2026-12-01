import { execFile } from "node:child_process"

// On Linux, Chromium checks only once, when a Tray is created, whether the desktop's
// tray host (the StatusNotifierWatcher, which GNOME's AppIndicator extension provides)
// is on D-Bus. If the app starts at login before the host, Chromium falls back for good
// to a GTK status icon that GNOME never shows, so the tray is rebuilt once the host appears.

const WATCHER = "org.kde.StatusNotifierWatcher"
const POLL_MS = 500
const TIMEOUT_MS = 30_000

/** True or false when D-Bus answered; null when it can't be asked (no `gdbus`, no bus). */
export function trayHostOnBus(): Promise<boolean | null> {
  return new Promise((resolve) => {
    execFile(
      "gdbus",
      ["call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus",
        "--method", "org.freedesktop.DBus.NameHasOwner", WATCHER],
      { timeout: 2_000 },
      (error, stdout) => resolve(error ? null : String(stdout).includes("true")),
    )
  })
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

/**
 * Resolves true once the tray host is on D-Bus, or false after `TIMEOUT_MS` (a desktop
 * with an older XEmbed tray never gets one) or as soon as D-Bus can't be asked.
 */
export async function waitForTrayHost() {
  const deadline = Date.now() + TIMEOUT_MS
  for (;;) {
    await sleep(POLL_MS)
    const onBus = await trayHostOnBus()
    if (onBus !== false) return onBus === true
    if (Date.now() >= deadline) return false
  }
}
