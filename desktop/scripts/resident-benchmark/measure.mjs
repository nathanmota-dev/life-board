// measure.mjs <label> <AppImage> <profile template> <work dir> [--fast]
// Runs inside session.sh. The same steps for both versions; results go to <work>/<label>.json.
import { execFileSync, spawn } from "node:child_process"
import { cpSync, existsSync, readdirSync, readFileSync, readlinkSync, rmSync, writeFileSync } from "node:fs"
import { dirname, join } from "node:path"

const [label, image, template, work, mode] = process.argv.slice(2)
const fast = mode === "--fast"
const here = import.meta.dirname
const PORT = 9379
const MARK = `SPIKE_RUN=${label}-${process.pid}`
const results = { label, samples: {}, notes: [] }
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms))
const read = (path) => { try { return readFileSync(path, "utf8") } catch { return "" } }
const record = (name, value) => {
  (results.samples[name] ??= []).push(value)
  console.log(`[${label}] ${name}:`, JSON.stringify(value))
  writeFileSync(join(work, `${label}.json`), JSON.stringify(results, null, 2))
}
async function until(what, check, timeout = 30_000, step = 10) {
  const deadline = Date.now() + timeout
  for (;;) {
    const value = await check()
    if (value) return value
    if (Date.now() > deadline) throw new Error(`timeout: ${what}`)
    await sleep(step)
  }
}

/**
 * Every process of the app: the one launched, those marked in their environment (the AppImage's
 * mount helper; Chromium overwrites its own environment) and all their descendants.
 */
function processes() {
  const all = readdirSync("/proc").filter((name) => /^\d+$/.test(name)).map((pid) => {
    const stat = read(`/proc/${pid}/stat`)
    const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ")
    return { pid, state: fields[0], parent: fields[1], cpu: Number(fields[11]) + Number(fields[12]) }
  })
  const own = new Set(all.filter(({ pid }) => read(`/proc/${pid}/environ`).split("\0").includes(MARK)).map(({ pid }) => pid))
  if (app && app.child.exitCode === null && app.child.signalCode === null) own.add(String(app.child.pid))
  for (let size = -1; size !== own.size;) {
    size = own.size
    for (const { pid, parent } of all) if (own.has(parent)) own.add(pid)
  }
  return all.filter(({ pid, state }) => own.has(pid) && state !== "Z")
}
function memory() {
  const parts = {}
  let total = 0
  const pids = new Set()
  for (const { pid } of processes()) {
    const pss = Number(read(`/proc/${pid}/smaps_rollup`).match(/^Pss:\s+(\d+)/m)?.[1] ?? 0) / 1024
    const name = read(`/proc/${pid}/cmdline`).match(/--type=([a-z-]+)/)?.[1] ?? read(`/proc/${pid}/comm`).trim()
    parts[name] = Math.round(((parts[name] ?? 0) + pss) * 10) / 10
    total += pss
    pids.add(pid)
  }
  const gpu = execFileSync("nvidia-smi", ["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"], { encoding: "utf8" })
    .split("\n").map((line) => line.split(",").map((value) => value.trim())).filter(([pid]) => pids.has(pid))
    .reduce((sum, [, value]) => sum + (Number(value) || 0), 0)
  return { total: Math.round(total * 10) / 10, gpu, parts }
}
const cpuTicks = () => new Map(processes().map(({ pid, cpu }) => [pid, cpu]))

const tray = (...args) => execFileSync("python3", [join(here, "tray.py"), ...args], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim()
const click = (names) => Number(tray("click", names).split("\n")[0])
const OPEN = "Open Life Board|Abrir Life Board"
const START = "Start|Iniciar"
const RESET = "Reset timer|Reiniciar timer"
const QUIT = "Quit|Sair"

async function pageTarget() {
  try {
    const targets = await (await fetch(`http://127.0.0.1:${PORT}/json`, { signal: AbortSignal.timeout(1000) })).json()
    return targets.find(({ type }) => type === "page")
  } catch { return undefined }
}
async function connect(target) {
  const socket = new WebSocket(target.webSocketDebuggerUrl)
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject })
  let id = 0
  const waiting = new Map()
  socket.onmessage = ({ data }) => { const message = JSON.parse(data); waiting.get(message.id)?.(message) }
  const evaluate = (expression) => new Promise((resolve) => {
    waiting.set(++id, (message) => resolve(message.result?.result?.value))
    setTimeout(resolve, 15_000)
    socket.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, returnByValue: true, awaitPromise: true } }))
  })
  return { evaluate, close: () => socket.close() }
}
/** Resolves with the time of the first frame that shows a screen's title. */
async function visible() {
  const page = await connect(await until("page", pageTarget))
  const at = await until("title", () => page.evaluate(
    "document.querySelector('h1') ? new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(Date.now())))) : 0"))
  return { page, at }
}
async function closeWindow(page) {
  void page.evaluate("window.close()")
  await until("window closed", async () => !(await pageTarget()), 15_000, 50)
  page.close()
}
/** Closes the window as the user would. `window.close()` skips the current version's rule that hides it. */
async function closeFromMain() {
  const main = processes().find(({ pid }) => {
    const command = read(`/proc/${pid}/cmdline`)
    return command.includes("--remote-debugging-port") && !command.includes("--type=") && command.includes("/.mount_") && !isResident(pid)
  })
  process.kill(Number(main.pid), "SIGUSR1") // Opens Node's inspector in the main process.
  const target = await until("inspector", async () => {
    try { return (await (await fetch("http://127.0.0.1:9229/json")).json())[0] } catch { return undefined }
  })
  const inspector = await connect(target)
  void inspector.evaluate("process.mainModule.require('electron').BrowserWindow.getAllWindows()[0].close()")
  await sleep(1000)
  inspector.close()
}
const isResident = (pid) => {
  try {
    const exe = readlinkSync(`/proc/${pid}/exe`)
    return exe.endsWith("/life-board-app") && existsSync(join(dirname(exe), "life-board-window"))
  } catch { return true }
}

async function visitScreens(page) {
  const links = await page.evaluate("[...new Set([...document.querySelectorAll('a[href]')].map(a => a.getAttribute('href')).filter(h => h.includes('#/')))]")
  for (const link of links) {
    await page.evaluate(`document.querySelector('a[href=${JSON.stringify(link)}]')?.click()`)
    await sleep(1200)
  }
  return links.length
}

let app
let trayEntries = 0
const trayLog = () => read(process.env.SPIKE_TRAY_LOG).trim().split("\n").filter(Boolean)
const freshProfile = () => {
  const profile = join(work, `profile-${label}`)
  rmSync(profile, { recursive: true, force: true })
  cpSync(template, profile, { recursive: true })
  return profile
}
function launch(profile, hidden) {
  trayEntries = trayLog().length
  const [name, value] = MARK.split("=")
  const child = spawn(image, ["--no-sandbox", "--password-store=gnome-libsecret", `--user-data-dir=${profile}`, `--remote-debugging-port=${PORT}`, ...(hidden ? ["--hidden"] : [])],
    { env: { ...process.env, [name]: value }, stdio: ["ignore", "pipe", "pipe"] })
  app = { child, at: Date.now(), apiAt: 0 }
  const current = app
  const watch = (data) => { if (!current.apiAt && /API ouvindo|api ready/.test(String(data))) current.apiAt = Date.now() }
  child.stdout.on("data", watch)
  child.stderr.on("data", watch)
}
async function ready() {
  await until("api", () => app.apiAt)
  const entry = await until("tray", () => trayLog()[trayEntries])
  return { api: app.apiAt - app.at, tray: Number(entry.split(" ")[0]) - app.at }
}
async function quit() {
  click(QUIT)
  await until("every process gone", () => processes().length === 0, 15_000, 50)
}
const drop = (...paths) => execFileSync("python3", [join(here, "drop_cache.py"), ...paths])
/** The folder the AppImage is mounted on while it runs. */
function mountDir() {
  for (const { pid } of processes()) {
    try { const path = readlinkSync(`/proc/${pid}/exe`); if (path.includes("/.mount_")) return dirname(path) } catch { /* gone */ }
  }
  throw new Error("no mount")
}

const profile = freshProfile()
launch(profile, true) // First run: migrations, keyring and caches don't count.
await ready()
click(OPEN)
await closeWindow((await visible()).page)
await quit()

const repeat = async (count, run) => { for (let index = 0; index < count; index++) await run(index) }

await repeat(fast ? 1 : 10, async (index) => {
  launch(profile, true)
  record("start hidden, warm (ms)", await ready())
  if (index < 3) {
    await sleep(fast ? 5_000 : 60_000)
    record("memory never opened (MB)", memory())
  } else await sleep(1500)
  await quit()
})
await repeat(fast ? 1 : 5, async () => {
  drop(image)
  launch(profile, true)
  record("start hidden, cold (ms)", await ready())
  await sleep(1500)
  await quit()
})
await repeat(fast ? 1 : 10, async (index) => {
  launch(profile, false)
  const { page, at } = await visible()
  record("open from icon, warm (ms)", at - app.at)
  if (index < 3) {
    results.screens = await visitScreens(page)
    await sleep(5000)
    record("memory window open (MB)", memory())
    await closeWindow(page)
    await sleep(fast ? 12_000 : 60_000)
    record("memory 1 min after closing (MB)", memory())
  } else await closeWindow(page)
  await sleep(500)
  await quit()
})
await repeat(fast ? 1 : 5, async () => {
  drop(image)
  launch(profile, false)
  const { page, at } = await visible()
  record("open from icon, cold (ms)", at - app.at)
  await closeWindow(page)
  await quit()
})

launch(profile, true)
await ready()
await sleep(2000)
const cycles = fast ? 2 : 20
await repeat(cycles, async (index) => {
  const clicked = click(OPEN)
  const { page, at } = await visible()
  if (index < 10) record("open from tray, warm (ms)", at - clicked)
  await sleep(1000)
  await closeWindow(page)
  await sleep(2000)
  if (index === 0 || index === cycles - 1) {
    await sleep(fast ? 1000 : 30_000)
    record(`memory after ${index + 1} cycles (MB)`, memory())
  }
})
await repeat(fast ? 1 : 5, async () => {
  drop(image, mountDir())
  const clicked = click(OPEN)
  const { page, at } = await visible()
  record("open from tray, cold (ms)", at - clicked)
  await sleep(1000)
  await closeWindow(page)
  await sleep(2000)
})

const idle = fast ? 5_000 : 300_000
const cpu = async (name) => {
  const before = cpuTicks()
  await sleep(idle)
  let ticks = 0
  for (const [pid, value] of cpuTicks()) ticks += value - (before.get(pid) ?? 0)
  record(name, Math.round(ticks * 10 / (idle / 1000) * 1000) / 1000) // A tick is 10 ms.
}
await sleep(idle)
await cpu("cpu idle (ms per second)")
record("memory 10 min after closing (MB)", memory())
click(START)
await cpu("cpu timer running (ms per second)")
record("memory timer running (MB)", memory())
{
  click(OPEN)
  const { page } = await visible()
  await sleep(2000)
  page.close()
  console.log(`[${label}] tray:`, tray("list"))
  await closeFromMain()
  await sleep(fast ? 3000 : 60_000)
  record("memory window closed during a pomodoro (MB)", memory())
  console.log(`[${label}] tray:`, tray("list"))
}
click(RESET)
await sleep(1000)
await quit()
results.done = true
record("finished", new Date().toISOString())
