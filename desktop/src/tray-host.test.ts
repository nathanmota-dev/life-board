import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"

type Callback = (error: Error | null, stdout: string) => void
const mocks = vi.hoisted(() => ({ execFile: vi.fn() }))
vi.mock("node:child_process", () => ({ execFile: mocks.execFile }))

/** Makes each `gdbus` call answer with the next reply (the last one repeats); null fails the call. */
function answer(...replies: (string | null)[]) {
  mocks.execFile.mockImplementation((_command: string, _args: string[], _options: unknown, callback: Callback) => {
    const reply = replies.length > 1 ? replies.shift()! : replies[0]
    if (reply === null) callback(new Error("spawn gdbus ENOENT"), "")
    else callback(null, reply)
  })
}

async function startWaiting(...replies: (string | null)[]) {
  answer(...replies)
  const { waitForTrayHost } = await import("./tray-host")
  let result: boolean | undefined
  const waiting = waitForTrayHost().then((appeared) => { result = appeared })
  return { waiting, result: () => result }
}

beforeEach(() => {
  vi.resetModules()
  mocks.execFile.mockReset()
  vi.useFakeTimers()
})
afterEach(() => vi.useRealTimers())

describe("trayHostOnBus", () => {
  it("asks the session bus whether the StatusNotifierWatcher has an owner", async () => {
    answer("(true,)\n")
    const { trayHostOnBus } = await import("./tray-host")
    await expect(trayHostOnBus()).resolves.toBe(true)
    expect(mocks.execFile).toHaveBeenCalledWith("gdbus", expect.arrayContaining([
      "--session", "org.freedesktop.DBus.NameHasOwner", "org.kde.StatusNotifierWatcher",
    ]), expect.anything(), expect.any(Function))
  })

  it("answers false when the watcher isn't there and null when D-Bus can't be asked", async () => {
    const { trayHostOnBus } = await import("./tray-host")
    answer("(false,)\n")
    await expect(trayHostOnBus()).resolves.toBe(false)
    answer(null)
    await expect(trayHostOnBus()).resolves.toBeNull()
  })
})

describe("waitForTrayHost", () => {
  it("polls every half second until the tray host appears", async () => {
    const { waiting, result } = await startWaiting("(false,)\n", "(true,)\n")
    await vi.advanceTimersByTimeAsync(500)
    expect(result()).toBeUndefined()
    await vi.advanceTimersByTimeAsync(500)
    await waiting
    expect(result()).toBe(true)
    expect(mocks.execFile).toHaveBeenCalledTimes(2)
  })

  it("gives up after 30 seconds when no tray host ever appears", async () => {
    const { waiting, result } = await startWaiting("(false,)\n")
    await vi.advanceTimersByTimeAsync(29_500)
    expect(result()).toBeUndefined()
    await vi.advanceTimersByTimeAsync(500)
    await waiting
    expect(result()).toBe(false)
  })

  it("stops as soon as D-Bus can't be asked", async () => {
    const { waiting, result } = await startWaiting(null)
    await vi.advanceTimersByTimeAsync(500)
    await waiting
    expect(result()).toBe(false)
    expect(mocks.execFile).toHaveBeenCalledOnce()
  })
})
