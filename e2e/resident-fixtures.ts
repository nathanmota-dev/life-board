import { test as base, expect, chromium, request, type APIRequestContext, type Browser, type Page } from "@playwright/test"
import { spawn, type ChildProcess } from "node:child_process"
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs"
import { createRequire } from "node:module"
import { createConnection, createServer } from "node:net"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { DAY, EPOCH } from "./fixtures"

const requireFromFixture = createRequire(__filename)

export { expect }

export type ResidentStatus = {
  ok: true
  apiUrl: string
  windowPid: number | null
  windowGeneration: number
  shortcut: string | null
  menu: { label: string; enabled: boolean }[]
  notifications: { id: number; title: string; body: string; route: string | null; silent: boolean }[]
}

function findFreePort(): Promise<number> {
  return new Promise((resolvePort, reject) => {
    const server = createServer()
    server.once("error", reject)
    server.listen(0, "127.0.0.1", () => {
      const address = server.address()
      const port = typeof address === "object" && address ? address.port : 0
      server.close(() => resolvePort(port))
    })
  })
}

export function isProcessAlive(pid: number): boolean {
  try {
    process.kill(pid, 0)
    return true
  } catch {
    return false
  }
}

export class ResidentWorkspace {
  readonly home = mkdtempSync(join(process.env.LIFE_BOARD_E2E_SESSION ?? tmpdir(), "life-board-resident-e2e-"))
  readonly appDir = join(this.home, "app")
  readonly launchDir = join(this.home, "launch")
  readonly profile = join(this.home, "profile")
  readonly configDir = join(this.home, "config")
  readonly runtimeDir = join(this.home, "runtime")
  readonly controlSocket = join(this.runtimeDir, "e2e-control.sock")
  readonly binary = join(this.appDir, "life-board-app")
  readonly logs: string[] = []
  readonly errors: string[] = []
  readonly env: Record<string, string>
  cdpPort = 0
  resident: ChildProcess | null = null
  browser: Browser | null = null
  page: Page | null = null
  api: APIRequestContext | null = null
  offset = 0
  private readonly trackedPages = new WeakSet<Page>()

  constructor() {
    for (const dir of [this.appDir, join(this.appDir, "resources"), this.launchDir, this.profile, this.configDir, join(this.home, "data"), join(this.home, "cache")]) {
      mkdirSync(dir, { recursive: true })
    }
    mkdirSync(this.runtimeDir, { mode: 0o700 })

    const residentSource = resolve("target/e2e/debug/life-board-app")
    if (!existsSync(residentSource)) {
      throw new Error(`Missing resident E2E binary at ${residentSource}. Run cargo build -p life-board-resident --features e2e --target-dir target/e2e first.`)
    }
    copyFileSync(residentSource, this.binary)
    chmodSync(this.binary, 0o755)

    const electronBin = requireFromFixture("electron") as string
    const windowScript = join(this.appDir, "life-board-window")
    writeFileSync(windowScript, '#!/bin/sh\nexec "$LIFE_BOARD_E2E_ELECTRON" "$LIFE_BOARD_E2E_LAUNCH" "$@"\n', { mode: 0o755 })

    const metadata = JSON.parse(readFileSync("package.json", "utf8")) as { name: string; version: string }
    writeFileSync(join(this.launchDir, "package.json"), JSON.stringify({
      name: metadata.name,
      version: metadata.version,
      main: resolve("e2e/support/resident-window.cjs"),
    }))
    writeFileSync(join(this.appDir, "resources", "package-type"), "deb\n")
    writeFileSync(join(this.appDir, "resources", "resident-version"), `${metadata.version}\n`)
    writeFileSync(join(this.appDir, "resources", "app-update.yml"), "provider: generic\nurl: https://127.0.0.1:1\n")
    writeFileSync(join(this.profile, "updates.json"), JSON.stringify({ nextCheck: 6_000_000_000_000 }))
    writeFileSync(join(this.home, "clock"), "0")

    this.env = Object.fromEntries(Object.entries({
      ...process.env,
      TZ: "UTC",
      LANG: "pt_BR.UTF-8",
      LC_ALL: "pt_BR.UTF-8",
      XDG_CONFIG_HOME: this.configDir,
      XDG_DATA_HOME: join(this.home, "data"),
      XDG_CACHE_HOME: join(this.home, "cache"),
      XDG_RUNTIME_DIR: this.runtimeDir,
      XDG_SESSION_TYPE: "x11",
      LIFE_BOARD_E2E_ROOT: resolve("."),
      LIFE_BOARD_E2E_ELECTRON: electronBin,
      LIFE_BOARD_E2E_LAUNCH: this.launchDir,
      LIFE_BOARD_E2E_CONTROL: this.controlSocket,
      LIFE_BOARD_E2E_EPOCH: String(EPOCH),
      LIFE_BOARD_E2E_CLOCK: join(this.home, "clock"),
      LIFE_BOARD_E2E_GOOGLE_SYNC: "off",
    }).filter((entry): entry is [string, string] => typeof entry[1] === "string"))
    for (const key of ["ELECTRON_RUN_AS_NODE", "ELECTRON_RENDERER_URL", "APPIMAGE", "SNAP", "FLATPAK_ID"]) delete this.env[key]
  }

  private launchArgs(hidden: boolean): string[] {
    return [
      "--no-sandbox",
      "--password-store=gnome-libsecret",
      ...(this.env.LIFE_BOARD_XVFB_ACTIVE === "1" ? ["--ozone-platform=x11"] : []),
      `--remote-debugging-port=${this.cdpPort}`,
      `--user-data-dir=${this.profile}`,
      ...(hidden ? ["--hidden"] : []),
    ]
  }

  async start(hidden = false) {
    if (!this.cdpPort) this.cdpPort = await findFreePort()
    const child = spawn(this.binary, this.launchArgs(hidden), { env: this.env, stdio: ["ignore", "pipe", "pipe"] })
    this.resident = child
    child.stdout?.on("data", value => this.logs.push(String(value)))
    child.stderr?.on("data", value => this.logs.push(String(value)))
    await expect.poll(async () => {
      try {
        const current = await this.status()
        return current.ok
      } catch {
        return false
      }
    }, { timeout: 30_000 }).toBe(true)
    const current = await this.status()
    await this.api?.dispose()
    this.api = await request.newContext({ baseURL: `${current.apiUrl}/api/` })
    await expect.poll(async () => (await this.api!.get("health")).ok()).toBe(true)
    if (!hidden) await this.connectWindow()
  }

  command<T extends { ok: boolean; error?: string }>(payload: Record<string, unknown>): Promise<T> {
    return new Promise((resolveReply, reject) => {
      const socket = createConnection(this.controlSocket)
      let buffer = ""
      const timer = setTimeout(() => {
        socket.destroy()
        reject(new Error(`Timed out waiting for resident E2E command ${String(payload.type)}`))
      }, 15_000)
      socket.once("error", error => {
        clearTimeout(timer)
        reject(error)
      })
      socket.on("data", chunk => {
        buffer += String(chunk)
        const end = buffer.indexOf("\n")
        if (end === -1) return
        clearTimeout(timer)
        const line = buffer.slice(0, end)
        socket.end()
        try {
          resolveReply(JSON.parse(line) as T)
        } catch (error) {
          reject(error)
        }
      })
      socket.once("connect", () => {
        socket.write(`${JSON.stringify(payload)}\n`)
      })
    })
  }

  async status(): Promise<ResidentStatus> {
    const reply = await this.command<ResidentStatus>({ type: "status" })
    if (!reply.ok) throw new Error("Failed to fetch resident status")
    return reply
  }

  async menu(label: string) {
    const reply = await this.command<{ ok: boolean; error?: string }>({ type: "menu-click", label })
    if (!reply.ok) throw new Error(reply.error ?? `Menu click failed: ${label}`)
  }

  async clickNotification(id: number) {
    const reply = await this.command<{ ok: boolean; error?: string }>({ type: "notification-click", id })
    if (!reply.ok) throw new Error(reply.error ?? `Notification click failed: ${id}`)
  }

  async triggerShortcut() {
    const reply = await this.command<{ ok: boolean; error?: string }>({ type: "shortcut-trigger" })
    if (!reply.ok) throw new Error(reply.error ?? "Shortcut trigger failed")
  }

  async advance(ms: number) {
    this.offset += ms
    writeFileSync(join(this.home, "clock.tmp"), String(this.offset))
    renameSync(join(this.home, "clock.tmp"), join(this.home, "clock"))
    const reply = await this.command<{ ok: boolean; error?: string }>({ type: "clock-advance" })
    if (!reply.ok) throw new Error(reply.error ?? "Clock advance failed")
  }

  async triggerRestart() {
    const reply = await this.command<{ ok: boolean; error?: string }>({ type: "restart" })
    if (!reply.ok) throw new Error(reply.error ?? "Resident restart failed")
  }

  async disconnectBrowser() {
    if (this.browser) {
      await this.browser.close().catch(() => {})
      this.browser = null
      this.page = null
    }
  }

  async connectWindow(urlMatch?: RegExp): Promise<Page> {
    await this.disconnectBrowser()
    await expect.poll(async () => {
      try {
        const response = await fetch(`http://127.0.0.1:${this.cdpPort}/json`, { signal: AbortSignal.timeout(1000) })
        if (!response.ok) return false
        const targets = await response.json() as { type: string; url: string }[]
        return targets.some(target => target.type === "page" && (!urlMatch || urlMatch.test(target.url)))
      } catch {
        return false
      }
    }, { timeout: 20_000 }).toBe(true)

    const browser = await chromium.connectOverCDP(`http://127.0.0.1:${this.cdpPort}`)
    this.browser = browser
    const context = browser.contexts()[0]
    context.setDefaultTimeout(10_000)
    await context.route(/^https?:\/\/(?!127\.0\.0\.1[:/]|localhost[:/])/, async route => {
      const url = route.request().url()
      if (url.includes("ipwho.is") || url.includes("ipapi.co")) {
        return route.fulfill({ json: { city: "Synthetic City", region: "Test", country_code: "BR", latitude: -23.55, longitude: -46.63 } })
      }
      if (url.includes("api.open-meteo.com")) {
        return route.fulfill({
          json: {
            current: { time: `${DAY}T12:00`, temperature_2m: 24, apparent_temperature: 25, relative_humidity_2m: 60, wind_speed_10m: 8, weather_code: 0, is_day: 1 },
            hourly: { time: [`${DAY}T12:00`, `${DAY}T13:00`], temperature_2m: [24, 25], weather_code: [0, 1] },
            daily: { temperature_2m_max: [28], temperature_2m_min: [18], sunrise: [`${DAY}T06:00`], sunset: [`${DAY}T18:00`], precipitation_probability_max: [10], uv_index_max: [5] },
          },
        })
      }
      if (url.includes("avatars.githubusercontent.com")) return route.fulfill({ status: 404, body: "" })
      this.errors.push(`Unexpected external renderer request: ${url}`)
      return route.abort()
    })

    let page: Page | undefined
    await expect.poll(() => {
      const pages = context.pages().filter(candidate => !candidate.isClosed())
      page = urlMatch ? pages.find(candidate => urlMatch.test(candidate.url())) : pages[0]
      return Boolean(page)
    }, { timeout: 15_000 }).toBe(true)

    this.page = page!
    this.trackPage(this.page)
    await this.page.waitForLoadState("load")
    return this.page
  }

  private trackPage(page: Page) {
    if (this.trackedPages.has(page)) return
    this.trackedPages.add(page)
    page.on("pageerror", error => this.errors.push(error.message))
    page.on("crash", () => this.errors.push("Renderer crashed"))
    page.on("console", message => { if (message.type() === "error") this.logs.push(`[renderer] ${message.text()}\n`) })
  }

  async ready(title: string) {
    const page = this.page!
    await expect(page.getByRole("heading", { name: title, exact: true, level: 1 })).toBeVisible()
    await expect(page.getByLabel("Carregando", { exact: true })).toHaveCount(0)
  }

  async go(title: string) {
    const page = this.page!
    const link = page.locator('[data-sidebar="sidebar"]').getByRole("link", { name: title, exact: true })
    await expect(async () => {
      const trigger = page.locator('[data-sidebar="trigger"]:visible').first()
      if (!await link.isVisible() && await trigger.isVisible()) await trigger.click({ timeout: 500 })
      await link.click({ timeout: 1000 })
    }).toPass({ timeout: 10_000 })
    await this.ready(title)
  }

  async closeWindow(expectResidentAlive = true) {
    const before = await this.status()
    const windowPid = before.windowPid
    if (this.page && !this.page.isClosed()) {
      await this.page.evaluate(() => window.close()).catch(() => {})
    }
    await this.disconnectBrowser()
    if (windowPid !== null) {
      await expect.poll(() => isProcessAlive(windowPid), { timeout: 15_000 }).toBe(false)
    }
    if (expectResidentAlive) {
      await expect.poll(async () => (await this.status()).windowPid, { timeout: 15_000 }).toBeNull()
    }
  }

  async launchSecond(hidden = false): Promise<number | null> {
    const child = spawn(this.binary, this.launchArgs(hidden), { env: this.env, stdio: "ignore" })
    return new Promise((resolveCode, reject) => {
      child.once("error", reject)
      child.once("exit", code => resolveCode(code))
    })
  }

  async waitForResidentExit(pid?: number) {
    const targetPid = pid ?? this.resident?.pid
    if (!targetPid) return
    await expect.poll(() => isProcessAlive(targetPid), { timeout: 15_000 }).toBe(false)
  }

  async stop() {
    await this.disconnectBrowser()
    await this.api?.dispose()
    this.api = null
    try {
      const current = await this.status()
      const quit = current.menu.find(item => item.label === "Sair" || item.label === "Quit")
      if (quit) await this.menu(quit.label)
    } catch {
      // Resident may already have exited.
    }
    if (this.resident?.pid && isProcessAlive(this.resident.pid)) {
      await new Promise(resolveWait => setTimeout(resolveWait, 300))
      if (isProcessAlive(this.resident.pid)) {
        try { process.kill(this.resident.pid, "SIGTERM") } catch { /* exited */ }
      }
      await expect.poll(() => !this.resident?.pid || !isProcessAlive(this.resident.pid), { timeout: 10_000 }).toBe(true).catch(() => {
        if (this.resident?.pid) {
          try { process.kill(this.resident.pid, "SIGKILL") } catch { /* exited */ }
        }
      })
    }
    this.resident = null
  }
}

export const test = base.extend<{ resident: ResidentWorkspace }>({
  resident: async ({ browserName: _browserName }, use, info) => {
    const workspace = new ResidentWorkspace()
    let completed = false
    try {
      await use(workspace)
      expect(workspace.errors, "Unexpected renderer errors").toEqual([])
      completed = true
    } finally {
      const failed = !completed || info.status !== info.expectedStatus || workspace.errors.length > 0
      try {
        if (failed && workspace.page && !workspace.page.isClosed()) {
          await info.attach("screenshot", { body: await workspace.page.screenshot(), contentType: "image/png" }).catch(() => {})
        }
        if (failed) {
          await info.attach("resident.log", { body: workspace.logs.join("") + workspace.errors.join("\n"), contentType: "text/plain" })
        }
      } finally {
        try { await workspace.stop() }
        finally { rmSync(workspace.home, { recursive: true, force: true }) }
      }
    }
  },
})
