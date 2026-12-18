import { spawn } from "node:child_process"
import { createInterface } from "node:readline"
import type { Readable } from "node:stream"
import { app } from "electron"

export const CAPTURE_ACTIVATION_HELPER = "--capture-activation-helper"
const TOKEN_SWITCH = "xdg-activation-token"

/**
 * Electron 44 hands a token from a second instance to Chromium's next window activation.
 * The helper reads it from stdin and sets Chromium's in-memory switch for that handoff.
 */
export function forwardCaptureActivation(stdin: Readable = process.stdin) {
  const input = createInterface({ input: stdin })
  input.once("line", (line) => {
    const token: unknown = parseToken(line)
    if (typeof token === "string" && token && !token.includes("\0")) {
      app.commandLine.appendSwitch(TOKEN_SWITCH, token)
      app.requestSingleInstanceLock()
      app.commandLine.removeSwitch(TOKEN_SWITCH)
    }
    input.close()
  })
  input.once("close", () => app.exit(0))
}

function parseToken(line: string): unknown {
  try {
    return JSON.parse(line)
  } catch {
    return null
  }
}

/** The secondary launch adds no window. Use a regular focus request if the handoff fails. */
export function requestCaptureActivation(token: string, fallback: () => void) {
  const child = spawn(process.execPath, [...process.argv.slice(1), CAPTURE_ACTIVATION_HELPER], {
    stdio: ["pipe", "ignore", "ignore"],
    env: { ...process.env, XDG_ACTIVATION_TOKEN: undefined, DESKTOP_STARTUP_ID: undefined },
  })
  const timer = setTimeout(() => {
    child.kill()
    finish()
  }, 1_500)
  let finished = false
  function finish() {
    if (finished) return
    finished = true
    clearTimeout(timer)
    fallback()
  }
  child.once("error", finish)
  child.once("exit", finish)
  child.stdin.on("error", () => {})
  child.stdin.end(JSON.stringify(token) + "\n")
}
