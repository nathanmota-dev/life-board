import { spawn } from "node:child_process"
import { join } from "node:path"
import { createLineChannel } from "./line-channel"
import type { LineChannel } from "./line-channel"

/** Migrations run before the API listens, so a large profile needs room. */
export const BACKEND_READY_TIMEOUT_MS = 60_000

export type BackendLocation = { isPackaged: boolean; appPath: string; resourcesPath: string; platform: NodeJS.Platform }

export type BackendOptions = BackendLocation & { dataDir: string; key: Buffer; resetSecrets: boolean; timeoutMs?: number }

/** `channel` carries every stdout line after `ready`, such as the pomodoro messages. */
export type Backend = { url: Promise<string>; stop: () => void; channel: LineChannel }

/** The sidecar ships in `resources/bin`; in dev it comes from the Cargo build. */
export function backendBinaryPath({ isPackaged, appPath, resourcesPath, platform }: BackendLocation) {
  const name = platform === "win32" ? "life-board-api.exe" : "life-board-api"
  return isPackaged ? join(resourcesPath, "bin", name) : join(appPath, "target", "debug", name)
}

/** Starts the Rust API. `url` settles with the `ready` line, or rejects if the process fails first. */
export function startBackend({ dataDir, key, resetSecrets, timeoutMs = BACKEND_READY_TIMEOUT_MS, ...location }: BackendOptions): Backend {
  const child = spawn(backendBinaryPath(location), [], {
    env: { ...process.env, LIFE_BOARD_DATA_DIR: dataDir },
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  })
  child.stderr.on("data", (chunk: Buffer) => process.stderr.write(chunk))
  // Stdin stays open: the sidecar exits when it closes, so it never outlives Electron.
  const channel = createLineChannel(child.stdout, child.stdin)
  channel.send({ type: "secret-key", key: key.toString("base64"), resetSecrets })

  const url = new Promise<string>((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error("O backend não ficou pronto a tempo."))
      child.kill()
    }, timeoutMs)
    channel.onMessage((message) => {
      if (message.type !== "ready" || typeof message.url !== "string") return
      clearTimeout(timer)
      console.log(`[backend] API ouvindo em ${message.url}`)
      resolve(message.url)
    })
    child.once("error", (error) => {
      clearTimeout(timer)
      reject(error)
    })
    child.once("exit", (code) => {
      clearTimeout(timer)
      if (code !== 0) console.error(`O backend encerrou com código ${code}.`)
      reject(new Error("O backend encerrou antes de ficar pronto."))
    })
  })
  return { url, stop: () => void child.kill(), channel }
}
