import { EventEmitter } from "node:events"
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { ResidentClient, UpdateCheck } from "./resident"
import { DAY, emptyHistory } from "./update-state"
const mocks = vi.hoisted(() => ({ spawn: vi.fn(() => ({ unref: vi.fn() })), handle: vi.fn(), removeHandler: vi.fn(), createUpdateDriver: vi.fn(), preserve: vi.fn(), cancel: vi.fn(), notify: vi.fn() }))
const app = Object.assign(new EventEmitter(), { isPackaged: true, getVersion: () => "1.0.0", getPath: () => directory, relaunch: vi.fn(), quit: vi.fn() })
const sender = { mainFrame: {} }
const event = { sender, senderFrame: sender.mainFrame }
const window = { isDestroyed: () => false, webContents: { send: vi.fn() } }
vi.mock("electron", () => ({ app, ipcMain: { handle: mocks.handle, removeHandler: mocks.removeHandler },
  BrowserWindow: { getAllWindows: () => [window], fromWebContents: (value: unknown) => value === sender ? window : null } }))
vi.mock("node:child_process", () => ({ spawn: mocks.spawn }))
vi.mock("./update-driver", () => ({ createUpdateDriver: mocks.createUpdateDriver }))
vi.mock("./pomodoro", () => ({ preservePomodoroForUpdate: mocks.preserve, cancelPomodoroUpdate: mocks.cancel }))
vi.mock("./locale", () => ({ t: (key: string) => key }))
vi.mock("./notifications", () => ({ showNotification: mocks.notify }))
let directory: string
const driver = { check: vi.fn(), download: vi.fn(), install: vi.fn(), dispose: vi.fn() }
beforeEach(() => {
  vi.resetModules(); vi.clearAllMocks(); vi.useFakeTimers()
  directory = mkdtempSync(join(tmpdir(), "life-board-register-updates-"))
  // Linux is the baseline fixture; native platform cases override it below.
  vi.stubGlobal("process", { ...process, platform: "linux", arch: "x64", resourcesPath: directory })
  app.isPackaged = true
  vi.stubEnv("APPIMAGE", "/stable/life-board.AppImage")
  mocks.createUpdateDriver.mockReturnValue(driver)
  mocks.preserve.mockResolvedValue(undefined)
  mocks.cancel.mockResolvedValue(undefined)
  driver.check.mockResolvedValue({ version: "1.1.0", notes: null, releaseDate: null, url: "https://github.com/nathanmota-dev/life-board/releases/tag/v1.1.0" })
})
afterEach(() => {
  app.emit("will-quit"); app.removeAllListeners(); vi.useRealTimers(); vi.unstubAllEnvs(); vi.unstubAllGlobals()
  rmSync(directory, { recursive: true, force: true })
})

describe("updater main wiring", () => {
  it("loads resident history and forwards checks without scheduling, writing or notifying", async () => {
    const { registerUpdates } = await import("./register-updates")
    const release = await driver.check()
    driver.check.mockClear()
    const history = { ...emptyHistory(), release, lastSuccess: 1000 }
    const saved = JSON.stringify(history)
    const path = join(directory, "updates.json")
    writeFileSync(path, saved)
    const client = {
      checkUpdates: vi.fn().mockResolvedValue({ history: { ...history, lastAttempt: 1234 }, error: "network" }),
      onUpdatesChecked: vi.fn<(listener: (checked: UpdateCheck) => void) => void>(),
    }
    const updates = registerUpdates(client as unknown as ResidentClient)
    expect(updates.getState()).toMatchObject({ status: "available", release, lastSuccess: 1000 })
    await vi.advanceTimersByTimeAsync(DAY)
    expect(client.checkUpdates).not.toHaveBeenCalled()
    await expect(updates.check()).resolves.toMatchObject({ status: "error", error: "network", lastAttempt: 1234, release })
    expect(client.checkUpdates).toHaveBeenCalledOnce()
    expect(driver.check).not.toHaveBeenCalled()
    expect(readFileSync(path, "utf8")).toBe(saved)
    expect(mocks.notify).not.toHaveBeenCalled()

    const [deliver] = client.onUpdatesChecked.mock.calls[0]
    deliver({ history: { ...history, release: null, lastSuccess: 1235 } })
    expect(updates.getState()).toMatchObject({ status: "up-to-date", lastSuccess: 1235 })
  })

  it("delegates restart and keeps the normal update error if the resident cannot quit", async () => {
    const { registerUpdates } = await import("./register-updates")
    const restartAfterUpdate = vi.fn().mockRejectedValue({ kind: "installation" })
    registerUpdates({ onUpdatesChecked: vi.fn(), restartAfterUpdate } as unknown as ResidentClient)
    const lifecycle = mocks.createUpdateDriver.mock.calls[0][2]
    await lifecycle.prepare()
    await expect(lifecycle.restart()).rejects.toMatchObject({ kind: "installation" })
    expect(restartAfterUpdate).toHaveBeenCalledOnce()
    expect(mocks.preserve).not.toHaveBeenCalled()
    expect(mocks.spawn).not.toHaveBeenCalled()
    expect(app.relaunch).not.toHaveBeenCalled()
    expect(app.quit).not.toHaveBeenCalled()
  })
  it("registers parameterless actions, validates senders and disposes handlers on quit", async () => {
    const { registerUpdates } = await import("./register-updates")
    registerUpdates()
    const handlers = Object.fromEntries(mocks.handle.mock.calls)
    expect(Object.keys(handlers)).toEqual(["updates:get-state", "updates:check", "updates:download", "updates:install"])
    expect(() => handlers["updates:install"]({ sender: {}, senderFrame: {} })).toThrow("Untrusted")
    expect(() => handlers["updates:check"]({ sender, senderFrame: {} })).toThrow("Untrusted")
    await handlers["updates:check"](event)
    expect(window.webContents.send).toHaveBeenCalledWith("updates:state", expect.objectContaining({ status: "available" }))
    expect(mocks.notify).toHaveBeenCalledWith(expect.objectContaining({ route: "/settings?tab=updates" }))
    expect(app.relaunch).not.toHaveBeenCalled()
    app.emit("will-quit")
    expect(mocks.removeHandler).toHaveBeenCalledTimes(4)
    expect(driver.dispose).toHaveBeenCalledOnce()
  })

  it.each([
    ["win32", "x64", "nsis"], ["darwin", "x64", "mac"], ["darwin", "arm64", "mac"],
    ["win32", "arm64", null], ["win32", "ia32", null], ["freebsd", "x64", null],
  ] as const)("detects installed %s %s as %s", async (platform, arch, format) => {
    const resourcesPath = join(directory, "Life Board.app/Contents/Resources")
    mkdirSync(resourcesPath, { recursive: true })
    writeFileSync(join(resourcesPath, "app-update.yml"), "provider: github")
    writeFileSync(join(directory, "Uninstall Life Board.exe"), "")
    vi.stubGlobal("process", { ...process, platform, arch, resourcesPath, execPath: join(directory, "Life Board.exe") })
    const { installedFormat, registerUpdates } = await import("./register-updates")
    expect(installedFormat()).toBe(format)
    const updates = registerUpdates()
    expect(updates.getState().format).toBe(format)
    expect(mocks.createUpdateDriver).toHaveBeenCalledTimes(format ? 1 : 0)
  })

  it.each(["development", "portable", "store", "unpacked"])("disables %s Windows builds", async (kind) => {
    writeFileSync(join(directory, "app-update.yml"), "provider: github")
    if (kind !== "unpacked") writeFileSync(join(directory, "Uninstall Life Board.exe"), "")
    app.isPackaged = kind !== "development"
    if (kind === "portable") vi.stubEnv("PORTABLE_EXECUTABLE_DIR", directory)
    vi.stubGlobal("process", { ...process, platform: "win32", arch: "x64", windowsStore: kind === "store",
      resourcesPath: directory, execPath: join(directory, "Life Board.exe") })
    const { installedFormat } = await import("./register-updates")
    expect(installedFormat()).toBeNull()
  })

  it("disables store apps and apps without a packaged macOS feed", async () => {
    const resourcesPath = join(directory, "Life Board.app/Contents/Resources")
    mkdirSync(resourcesPath, { recursive: true })
    vi.stubGlobal("process", { ...process, platform: "darwin", arch: "arm64", resourcesPath })
    const { installedFormat } = await import("./register-updates")
    expect(installedFormat()).toBeNull()
    writeFileSync(join(resourcesPath, "app-update.yml"), "provider: github")
    vi.stubGlobal("process", { ...process, mas: true })
    expect(installedFormat()).toBeNull()
  })

  it.each(["SNAP", "FLATPAK_ID"])("keeps %s packages unavailable", async (variable) => {
    vi.stubEnv(variable, "test")
    const { installedFormat } = await import("./register-updates")
    expect(installedFormat()).toBeNull()
  })

  it("detects the Linux DEB package-type without changing the legacy contract", async () => {
    vi.stubEnv("APPIMAGE", "")
    vi.stubGlobal("process", { ...process, resourcesPath: directory })
    const { installedFormat } = await import("./register-updates")
    expect(installedFormat()).toBeNull()
    writeFileSync(join(directory, "package-type"), "deb\n")
    expect(installedFormat()).toBe("deb")
    writeFileSync(join(directory, "package-type"), "rpm\n")
    expect(installedFormat()).toBeNull()
  })
  it("preserves the timer then relaunches exactly once through the normal quit lifecycle", async () => {
    const { registerUpdates } = await import("./register-updates")
    registerUpdates()
    const lifecycle = mocks.createUpdateDriver.mock.calls[0][2]
    await lifecycle.prepare()
    lifecycle.restart("/stable/life-board.AppImage")
    expect(mocks.preserve).toHaveBeenCalledOnce()
    // Electron's relauncher sets no_new_privs, which blocks the setuid fusermount the AppImage needs.
    expect(app.relaunch).not.toHaveBeenCalled()
    expect(mocks.spawn).toHaveBeenCalledExactlyOnceWith("/bin/sh", ["-c",
      'pid=$1; shift; while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done; exec "$@" </dev/null', "life-board-relaunch", String(process.pid),
      "/stable/life-board.AppImage", ...process.argv.slice(1).filter((arg) => arg !== "--hidden")], { detached: true, stdio: "ignore" })
    expect(mocks.spawn.mock.results[0].value.unref).toHaveBeenCalledOnce()
    expect(app.quit).toHaveBeenCalledOnce()
    expect(mocks.preserve.mock.invocationCallOrder[0]).toBeLessThan(app.quit.mock.invocationCallOrder[0])
  })
  it("fails the update with storage when the timer snapshot cannot be written", async () => {
    const { registerUpdates } = await import("./register-updates")
    registerUpdates()
    const lifecycle = mocks.createUpdateDriver.mock.calls[0][2]
    mocks.preserve.mockRejectedValueOnce(new Error("storage: denied"))
    await expect(lifecycle.prepare()).rejects.toMatchObject({ kind: "storage" })
  })
  it("drops the timer snapshot when a native handoff is cancelled, logging a failure", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {})
    const { registerUpdates } = await import("./register-updates")
    registerUpdates()
    const lifecycle = mocks.createUpdateDriver.mock.calls[0][2]
    lifecycle.cancel()
    expect(mocks.cancel).toHaveBeenCalledOnce()
    mocks.cancel.mockRejectedValueOnce(new Error("O backend encerrou."))
    lifecycle.cancel()
    await vi.waitFor(() => expect(error).toHaveBeenCalledWith(expect.stringContaining("pomodoro"), expect.any(Error)))
    error.mockRestore()
  })
  it("relaunches the deb install through Electron", async () => {
    const { registerUpdates } = await import("./register-updates")
    registerUpdates()
    const lifecycle = mocks.createUpdateDriver.mock.calls[0][2]
    lifecycle.restart()
    expect(mocks.spawn).not.toHaveBeenCalled()
    expect(app.relaunch).toHaveBeenCalledExactlyOnceWith({ args: process.argv.slice(1).filter((arg) => arg !== "--hidden") })
    expect(app.quit).toHaveBeenCalledOnce()
  })
})
