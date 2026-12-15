const { readFileSync, appendFileSync } = require("node:fs")
const { basename, join } = require("node:path")
const { EventEmitter } = require("node:events")
const electron = require("electron")
const { app, Tray, globalShortcut, shell } = electron
const root = process.env.LIFE_BOARD_E2E_ROOT
const scenario = JSON.parse(readFileSync(process.env.LIFE_BOARD_E2E_SCENARIO, "utf8"))
// Playwright's Electron loader appends password-store=basic after CLI arguments.
// Restore libsecret before ready so the production key handling is exercised.
app.commandLine.removeSwitch("password-store")
app.commandLine.appendSwitch("password-store", "gnome-libsecret")
app.commandLine.removeSwitch("use-mock-keychain")
app.setAppPath(root)
app.setPath("userData", join(process.env.LIFE_BOARD_E2E_HOME, "electron"))
require("./clock.cjs")()
const state = globalThis.e2e = { external: [], notifications: [], shortcuts: {}, menu: null, relaunch: [], pomodoroSettled: async () => {} }
electron.dialog.showErrorBox = (title, message) => { console.error(`${title}: ${message}`); app.exit(1) }
const record = value => appendFileSync(process.env.LIFE_BOARD_E2E_CALLS, JSON.stringify(value) + "\n")
shell.openExternal = async url => { state.external.push(url); record({ kind: "external", url }) }
const register = globalShortcut.register.bind(globalShortcut)
globalShortcut.register = (accelerator, callback) => {
  const registered = register(accelerator, callback)
  if (registered) state.shortcuts[accelerator] = callback
  return registered
}
const setContextMenu = Tray.prototype.setContextMenu
Tray.prototype.setContextMenu = function (menu) { state.menu = menu; return setContextMenu.call(this, menu) }
class SyntheticNotification extends EventEmitter {
  static isSupported() { return true }
  constructor(options) { super(); this.options = options; state.notifications.push(this) }
  show() { record({ kind: "notification", ...this.options }) }
  close() { this.emit("close") }
}
const Module = require("node:module")
const load = Module._load
const native = new Proxy(electron, { get: (target, key) => key === "Notification" ? SyntheticNotification : Reflect.get(target, key) })
Module._load = function (id, ...args) { return id === "electron" ? native : load.call(this, id, ...args) }
// The sidecar built with the `e2e` feature follows the test clock and talks to
// the synthetic GitHub and Google below; the feature never reaches a packaged binary.
const childProcess = require("node:child_process")
const spawn = childProcess.spawn
let githubUrl
let googleUrl
childProcess.spawn = (file, args, options) => {
  // The AppImage restart is launched by a detached shell; record it instead of running it.
  if (scenario.updates && args?.[2] === "life-board-relaunch") {
    const relaunch = { execPath: args[4], args: args.slice(5) }
    state.relaunch.push(relaunch); record({ kind: "relaunch", options: relaunch })
    return { unref() {} }
  }
  if (!basename(file).startsWith("life-board-api")) return spawn(file, args, options)
  const { CLIENT_ID, CLIENT_SECRET } = require("./google-server.cjs")
  // The sidecar's built-in OAuth client: the same synthetic one the fake Google accepts.
  const google = { LIFE_BOARD_E2E_GOOGLE_URL: googleUrl, LIFE_BOARD_E2E_GOOGLE_CLIENT_ID: CLIENT_ID, LIFE_BOARD_E2E_GOOGLE_CLIENT_SECRET: CLIENT_SECRET }
  const child = spawn(join(root, "target/e2e/debug/life-board-api"), args, { ...options, env: { ...options.env, LIFE_BOARD_E2E_GITHUB_URL: githubUrl, ...google } })
  trackPomodoroRequests(child)
  return child
}
// Commands from the tray reach the API's timer asynchronously. `advance` waits for their
// replies, so a test never moves the clock before the API has applied a command it sent.
const pendingRequests = new Set()
state.pomodoroSettled = () => new Promise(resolve => {
  const check = () => pendingRequests.size ? setTimeout(check, 10) : resolve()
  check()
})
function trackPomodoroRequests(child) {
  const ids = text => text.split("\n").flatMap(line => {
    try { const message = JSON.parse(line); return typeof message.id === "number" ? [[message.type, message.id]] : [] } catch { return [] }
  })
  const write = child.stdin.write.bind(child.stdin)
  child.stdin.write = (chunk, ...rest) => {
    for (const [, id] of ids(String(chunk))) pendingRequests.add(id)
    return write(chunk, ...rest)
  }
  let buffered = ""
  child.stdout.on("data", chunk => {
    const lines = (buffered + chunk).split("\n")
    buffered = lines.pop()
    for (const [type, id] of ids(lines.join("\n"))) if (type === "pomodoro-reply") pendingRequests.delete(id)
  })
  child.once("exit", () => pendingRequests.clear())
}
if (scenario.updates) {
  // Only the test bootstrap emulates distribution detection. All resources and
  // the inert replacement artifact live in this test's temporary directory.
  Object.defineProperty(app, "isPackaged", { get: () => true })
  Object.defineProperty(process, "resourcesPath", { value: join(process.env.LIFE_BOARD_E2E_HOME, "resources") })
  process.env.APPIMAGE = join(process.env.LIFE_BOARD_E2E_HOME, "installed.AppImage")
  app.relaunch = options => { state.relaunch.push(options); record({ kind: "relaunch", options }) }
  require("./updates.cjs")()
}
Promise.all([require("./github-server.cjs")(record), require("./google-server.cjs")(record)]).then(([github, google]) => {
  githubUrl = github
  googleUrl = google
  require(join(root, "out/main/index.js"))
})
