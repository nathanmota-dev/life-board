import { PassThrough } from "node:stream"
import { describe, expect, it, vi } from "vitest"
import { createLineChannel } from "./line-channel"

const tick = () => new Promise((resolve) => setImmediate(resolve))

function pipes() {
  const input = new PassThrough()
  const output = new PassThrough()
  let written = ""
  output.on("data", (chunk: Buffer) => { written += chunk.toString() })
  return { input, output, written: () => written }
}

describe("createLineChannel", () => {
  it("sends one JSON object per line", () => {
    const { input, output, written } = pipes()
    const channel = createLineChannel(input, output)
    channel.send({ type: "pomodoro-dispatch", id: 1 })
    channel.send({ type: "other" })
    expect(written()).toBe('{"type":"pomodoro-dispatch","id":1}\n{"type":"other"}\n')
  })

  it("delivers JSON objects split across chunks and skips anything else", async () => {
    const { input, output } = pipes()
    const channel = createLineChannel(input, output)
    const received: unknown[] = []
    channel.onMessage((message) => received.push(message))
    input.write('log line\n[1, 2]\nnull\n"text"\n{"type":"pomodoro-state",')
    input.write('"state":{"status":"idle"}}\n')
    await tick()
    expect(received).toEqual([{ type: "pomodoro-state", state: { status: "idle" } }])
  })

  it("reports the end of the input once, also to late listeners, and stops sending", async () => {
    const { input, output, written } = pipes()
    const channel = createLineChannel(input, output)
    const early = vi.fn()
    channel.onClose(early)
    input.end()
    await tick()
    expect(early).toHaveBeenCalledOnce()
    const late = vi.fn()
    channel.onClose(late)
    expect(late).toHaveBeenCalledOnce()
    channel.send({ type: "ignored" })
    expect(written()).toBe("")
  })

  it("survives a peer that closed its end", () => {
    const { input, output } = pipes()
    const channel = createLineChannel(input, output)
    expect(() => output.emit("error", new Error("EPIPE"))).not.toThrow()
    output.destroy()
    expect(() => channel.send({ type: "after" })).not.toThrow()
  })
})
