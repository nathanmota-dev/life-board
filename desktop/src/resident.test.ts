import { afterEach, beforeEach, describe, expect, it, vi } from "vitest"
import type { Mock } from "vitest"
import type { ChannelMessage, LineChannel } from "./line-channel"
import { emptyHistory } from "./update-state"
import {
  RESIDENT_FOCUS_TIMEOUT_MS, RESIDENT_PROTOCOL_VERSION, RESIDENT_REQUEST_TIMEOUT_MS, connectResident, routeFromArguments,
} from "./resident"

vi.mock("electron", () => ({ ipcMain: { handle: vi.fn() }, Notification: class {} }))

class FakeChannel implements LineChannel {
  sent: Record<string, unknown>[] = []
  private messageListeners: ((message: ChannelMessage) => void)[] = []
  private closeListeners: (() => void)[] = []
  send = (message: Record<string, unknown>) => { this.sent.push(message) }
  onMessage = (listener: (message: ChannelMessage) => void) => { this.messageListeners.push(listener) }
  onClose = (listener: () => void) => { this.closeListeners.push(listener) }
  receive(message: ChannelMessage) { for (const listener of this.messageListeners) listener(message) }
  close() { for (const listener of this.closeListeners) listener() }
}

let channel: FakeChannel
let lost: () => void
let lostCalls: Mock<() => void>
beforeEach(() => {
  vi.useFakeTimers()
  channel = new FakeChannel()
  lostCalls = vi.fn<() => void>()
  lost = () => lostCalls()
})
afterEach(() => { vi.useRealTimers() })

describe("resident client", () => {
  it("says which version of the channel it speaks as soon as it connects", () => {
    connectResident(channel, lost)
    expect(channel.sent).toEqual([{ type: "hello", version: RESIDENT_PROTOCOL_VERSION }])
  })

  it("keeps the version of the Rust side", async () => {
    const { readFileSync } = await import("node:fs")
    const source = readFileSync("src-tauri/crates/resident/src/linux/control.rs", "utf8")
    expect(source).toContain(`pub const PROTOCOL_VERSION: u32 = ${RESIDENT_PROTOCOL_VERSION};`)
  })

  it("hands each open request to the window, keeping only routes the window may open", () => {
    const client = connectResident(channel, lost)
    const listener = vi.fn()
    client.onOpen(listener)
    channel.receive({ type: "open", route: "/pomodoro", activationToken: "token" })
    channel.receive({ type: "open", route: "/settings?tab=updates" })
    channel.receive({ type: "open", route: "https://evil.example", activationToken: 7 })
    channel.receive({ type: "open" })
    // Each one is confirmed, after the window has handled it.
    expect(channel.sent.slice(1)).toEqual(Array(4).fill({ type: "opened" }))
    expect(listener.mock.calls.map(([request]) => request)).toEqual([
      { route: "/pomodoro", activationToken: "token" },
      { route: "/settings?tab=updates", activationToken: undefined },
      { route: undefined, activationToken: undefined },
      { route: undefined, activationToken: undefined },
    ])
  })

  it("quits when the resident process says so, and ignores messages it doesn't know", () => {
    const client = connectResident(channel, lost)
    const quit = vi.fn()
    client.onQuit(quit)
    channel.receive({ type: "pomodoro-state" })
    channel.receive({ type: "unknown" })
    expect(quit).not.toHaveBeenCalled()
    channel.receive({ type: "quit" })
    expect(quit).toHaveBeenCalledOnce()
  })

  it("acknowledges capture only when the window handles it", () => {
    const client = connectResident(channel, lost)
    const capture = vi.fn().mockReturnValueOnce(true).mockReturnValueOnce(false)
    client.onOpenCapture(capture)
    channel.receive({ type: "open-capture", activationToken: "activation" })
    channel.receive({ type: "open-capture", activationToken: 42 })
    expect(capture.mock.calls).toEqual([["activation"], [undefined]])
    expect(channel.sent.slice(1)).toEqual([{ type: "capture-opened" }])
  })

  it("gets the real shortcut label or null", async () => {
    const client = connectResident(channel, lost)
    const label = client.getShortcut()
    const unavailable = client.getShortcut()
    expect(channel.sent.slice(1)).toEqual([{ type: "get-shortcut", id: 1 }, { type: "get-shortcut", id: 2 }])
    channel.receive({ type: "shortcut", id: 2, label: null })
    channel.receive({ type: "shortcut", id: 1, label: "⇧+Ctrl+Space" })
    await expect(label).resolves.toBe("⇧+Ctrl+Space")
    await expect(unavailable).resolves.toBeNull()
  })

  it("matches each answer about the startup options to its request by id", async () => {
    const client = connectResident(channel, lost)
    const first = client.requestStartupSettings({ type: "startup-settings-get" })
    const second = client.requestStartupSettings({ type: "startup-settings-update", patch: { keepInBackground: true } })
    expect(channel.sent.slice(1)).toEqual([
      { type: "startup-settings-get", id: 1 },
      { type: "startup-settings-update", patch: { keepInBackground: true }, id: 2 },
    ])
    channel.receive({ type: "startup-settings", id: 2, settings: { startOnLogin: false, keepInBackground: true } })
    channel.receive({ type: "startup-settings", id: 1, settings: { startOnLogin: false, keepInBackground: false } })
    await expect(second).resolves.toEqual({ startOnLogin: false, keepInBackground: true })
    await expect(first).resolves.toEqual({ startOnLogin: false, keepInBackground: false })
    channel.receive({ type: "startup-settings", id: 99, settings: {} })
    channel.receive({ type: "startup-settings", settings: {} })
  })

  it("rejects a refused request, an unanswered one and the ones pending when the channel closes", async () => {
    const client = connectResident(channel, lost)
    const refused = client.requestStartupSettings({ type: "startup-settings-get" })
    channel.receive({ type: "startup-settings", id: 1, error: "denied" })
    await expect(refused).rejects.toThrow("denied")
    const empty = client.requestStartupSettings({ type: "startup-settings-get" })
    channel.receive({ type: "startup-settings", id: 2 })
    await expect(empty).rejects.toThrow("recusou")

    const slow = client.requestStartupSettings({ type: "startup-settings-get" })
    const assertion = expect(slow).rejects.toThrow("a tempo")
    await vi.advanceTimersByTimeAsync(RESIDENT_REQUEST_TIMEOUT_MS)
    await assertion

    const pending = client.requestStartupSettings({ type: "startup-settings-get" })
    const closed = expect(pending).rejects.toThrow("encerrou")
    channel.close()
    await closed
    expect(lostCalls).toHaveBeenCalledOnce()
  })

  it("tells the resident process when the window did not get the focus", () => {
    const client = connectResident(channel, lost)
    client.expectFocus(() => true)
    client.expectFocus(() => false)
    vi.advanceTimersByTime(RESIDENT_FOCUS_TIMEOUT_MS - 1)
    expect(channel.sent).toHaveLength(1)
    vi.advanceTimersByTime(1)
    expect(channel.sent.slice(1)).toEqual([{ type: "focus-refused" }])
  })

  it("routes manual and scheduled update results and reports a failed restart", async () => {
    const client = connectResident(channel, lost)
    const notify = vi.fn()
    client.onUpdatesChecked(notify)
    const check = client.checkUpdates()
    const restart = client.restartAfterUpdate()
    expect(channel.sent.slice(1)).toEqual([{ type: "updates-check", id: 1 }, { type: "restart", id: 2 }])
    const history = { ...emptyHistory(), lastAttempt: 10, lastSuccess: 20 }
    channel.receive({ type: "updates-checked", history: null })
    channel.receive({ type: "updates-checked", history })
    channel.receive({ type: "updates-checked", id: 1, history, error: "network" })
    channel.receive({ type: "restart-failed", id: 2, error: "storage" })
    await expect(check).resolves.toEqual({ history, error: "network" })
    await expect(restart).rejects.toMatchObject({ kind: "storage" })
    expect(notify).toHaveBeenCalledExactlyOnceWith({ history, error: undefined })
  })

  it("sends what the window has to say, and asks to quit the whole app", () => {
    const client = connectResident(channel, lost)
    client.send({ type: "set-language", language: "pt" })
    client.quitApp()
    expect(channel.sent.slice(1)).toEqual([{ type: "set-language", language: "pt" }, { type: "quit" }])
    expect(client.channel).toBe(channel)
  })
})

describe("route argument", () => {
  it("reads only a route the window may open", () => {
    expect(routeFromArguments(["--no-sandbox", "--open-route=/pomodoro"])).toBe("/pomodoro")
    expect(routeFromArguments(["--open-route=/settings?tab=updates"])).toBe("/settings?tab=updates")
    for (const argv of [[], ["--open-route="], ["--open-route=https://evil.example"], ["--open-route=pomodoro"], ["--open-route=/a b"]]) {
      expect(routeFromArguments(argv)).toBeUndefined()
    }
  })
})
