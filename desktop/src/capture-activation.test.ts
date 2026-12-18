import { EventEmitter } from "node:events"
import { PassThrough } from "node:stream"
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import { forwardCaptureActivation, requestCaptureActivation } from "./capture-activation"

const mocks = vi.hoisted(() => ({
  spawn: vi.fn(),
  appendSwitch: vi.fn(),
  removeSwitch: vi.fn(),
  requestSingleInstanceLock: vi.fn(),
  exit: vi.fn(),
}))

vi.mock("node:child_process", () => ({ spawn: mocks.spawn }))
vi.mock("electron", () => ({
  app: {
    commandLine: { appendSwitch: mocks.appendSwitch, removeSwitch: mocks.removeSwitch },
    requestSingleInstanceLock: mocks.requestSingleInstanceLock,
    exit: mocks.exit,
  },
}))

describe("activation handoff on Electron 44", () => {
  beforeEach(() => vi.clearAllMocks())
  afterEach(() => vi.useRealTimers())

  it("uses Chromium's in-memory switch while handing the token to the primary instance", async () => {
    const input = new PassThrough()
    forwardCaptureActivation(input)
    input.end('"test-token"\n')
    await vi.waitFor(() => expect(mocks.exit).toHaveBeenCalledOnce())
    expect(mocks.appendSwitch).toHaveBeenCalledExactlyOnceWith("xdg-activation-token", "test-token")
    expect(mocks.requestSingleInstanceLock).toHaveBeenCalledOnce()
    expect(mocks.removeSwitch).toHaveBeenCalledExactlyOnceWith("xdg-activation-token")
    expect(mocks.appendSwitch).toHaveBeenCalledBefore(mocks.requestSingleInstanceLock)
    expect(mocks.requestSingleInstanceLock).toHaveBeenCalledBefore(mocks.removeSwitch)
  })

  it("exits without the handoff if stdin has no token", async () => {
    const input = new PassThrough()
    forwardCaptureActivation(input)
    input.end('invalid json\n')
    await vi.waitFor(() => expect(mocks.exit).toHaveBeenCalledOnce())
    expect(mocks.requestSingleInstanceLock).not.toHaveBeenCalled()
  })

  it.each(["exit", "error", "timeout"])("sends the token only over stdin and finishes on %s", (outcome) => {
    vi.useFakeTimers()
    const child = Object.assign(new EventEmitter(), { stdin: new PassThrough(), kill: vi.fn() })
    const chunks: string[] = []
    child.stdin.on("data", (data) => chunks.push(String(data)))
    mocks.spawn.mockReturnValue(child)
    const fallback = vi.fn()
    requestCaptureActivation("test-token", fallback)
    const [binary, args, options] = mocks.spawn.mock.calls[0]
    expect(binary).toBe(process.execPath)
    expect(args).toContain("--capture-activation-helper")
    expect(args.join(" ")).not.toContain("test-token")
    expect(options.env.XDG_ACTIVATION_TOKEN).toBeUndefined()
    expect(chunks).toEqual(['"test-token"\n'])
    if (outcome !== "timeout") child.emit(outcome)
    vi.advanceTimersByTime(2_000)
    expect(fallback).toHaveBeenCalledOnce()
    expect(child.kill).toHaveBeenCalledTimes(outcome === "timeout" ? 1 : 0)
  })
})
