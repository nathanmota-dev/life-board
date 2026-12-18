import { beforeEach, describe, expect, it, vi } from "vitest"

const mocks = vi.hoisted(() => ({ handle: vi.fn(), isSupported: vi.fn(() => true), shown: vi.fn(), clicks: [] as (() => void)[] }))
vi.mock("electron", () => ({
  ipcMain: { handle: mocks.handle },
  Notification: Object.assign(
    class {
      on(event: string, listener: () => void) { if (event === "click") mocks.clicks.push(listener) }
      show() { mocks.shown() }
    },
    { isSupported: mocks.isSupported },
  ),
}))

type Notifications = typeof import("./notifications")
let notifications: Notifications
beforeEach(async () => {
  vi.resetModules()
  vi.clearAllMocks()
  mocks.clicks.length = 0
  notifications = await import("./notifications")
})

const invoke = (value: unknown) => mocks.handle.mock.calls.find(([channel]) => channel === "notification:show")?.[1]({}, value)

describe("allowed routes", () => {
  it("accepts the screens of the window and the updates tab only", () => {
    for (const route of ["/", "/pomodoro", "/files/board-1", "/settings?tab=updates"]) expect(notifications.isAllowedRoute(route)).toBe(true)
    for (const route of ["", "pomodoro", "/Pomodoro", "/a b", "/settings?tab=other", "https://evil.example", 7, null]) {
      expect(notifications.isAllowedRoute(route)).toBe(false)
    }
  })
})

describe("native notifications", () => {
  it("shows a notification that opens its route when clicked", () => {
    const open = vi.fn()
    notifications.registerNotifications("/icon.png", open)
    expect(invoke({ title: "Done", body: "Well done", route: "/pomodoro" })).toBe(true)
    expect(mocks.shown).toHaveBeenCalledOnce()
    mocks.clicks[0]()
    expect(open).toHaveBeenCalledExactlyOnceWith("/pomodoro")
  })

  it("reports that the system has no notifications", () => {
    mocks.isSupported.mockReturnValue(false)
    notifications.registerNotifications("/icon.png", vi.fn())
    expect(invoke({ title: "Done" })).toBe(false)
    expect(mocks.shown).not.toHaveBeenCalled()
  })

  it("refuses what is not a notification, and cuts what is too long", () => {
    const resident = { send: vi.fn() }
    notifications.registerNotifications("/icon.png", vi.fn(), resident)
    for (const value of [null, "text", {}, { title: "  " }, { title: 3 }]) expect(invoke(value)).toBe(false)
    expect(resident.send).not.toHaveBeenCalled()
    invoke({ title: "t".repeat(300), body: "b".repeat(900), route: "https://evil.example", silent: "yes" })
    expect(resident.send).toHaveBeenCalledExactlyOnceWith({
      type: "notification-show", title: "t".repeat(120), body: "b".repeat(400), route: undefined, silent: false,
    })
  })
})

describe("notifications of the resident process", () => {
  it("hands them over instead of showing them, from the window and from this process", () => {
    const resident = { send: vi.fn() }
    notifications.registerNotifications("/icon.png", vi.fn(), resident)
    expect(invoke({ title: "Done", body: "Well done", route: "/pomodoro", silent: true })).toBe(true)
    expect(notifications.showNotification({ title: "Update", route: "/settings?tab=updates" })).toBe(true)
    expect(resident.send.mock.calls.map(([message]) => message)).toEqual([
      { type: "notification-show", title: "Done", body: "Well done", route: "/pomodoro", silent: true },
      { type: "notification-show", title: "Update", body: undefined, route: "/settings?tab=updates", silent: false },
    ])
    expect(mocks.shown).not.toHaveBeenCalled()
    expect(mocks.isSupported).not.toHaveBeenCalled()
  })
})
