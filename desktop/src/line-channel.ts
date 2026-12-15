import { createInterface } from "node:readline"
import type { Readable, Writable } from "node:stream"

export type ChannelMessage = { type?: unknown } & Record<string, unknown>

/** JSON lines in both directions: the sidecar's stdin and stdout, or the resident process's. */
export type LineChannel = {
  send: (message: Record<string, unknown>) => void
  onMessage: (listener: (message: ChannelMessage) => void) => void
  /** Runs once the input ends, or right away when it already has. */
  onClose: (listener: () => void) => void
}

/** Lines that aren't JSON objects (logs, partial output) are ignored. */
export function createLineChannel(input: Readable, output: Writable): LineChannel {
  const messageListeners = new Set<(message: ChannelMessage) => void>()
  const closeListeners = new Set<() => void>()
  let closed = false
  // A peer that died closes the pipe; `close` below reports that.
  output.on("error", () => {})
  createInterface({ input })
    .on("line", (line) => {
      const message = parse(line)
      if (message) for (const listener of messageListeners) listener(message)
    })
    .on("close", () => {
      closed = true
      for (const listener of closeListeners) listener()
    })
  return {
    send: (message) => {
      if (!closed && output.writable) output.write(`${JSON.stringify(message)}\n`)
    },
    onMessage: (listener) => { messageListeners.add(listener) },
    onClose: (listener) => {
      if (closed) listener()
      else closeListeners.add(listener)
    },
  }
}

function parse(line: string): ChannelMessage | null {
  try {
    const value: unknown = JSON.parse(line)
    return value && typeof value === "object" && !Array.isArray(value) ? value as ChannelMessage : null
  } catch {
    return null
  }
}
