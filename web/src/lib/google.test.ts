import { describe, expect, it } from "vitest"
import { GOOGLE_POLL_INTERVAL_MS, googleStatusInterval, googleSyncProblem, hasPendingSync } from "@/lib/google"
import type { GoogleStatus } from "@/types/google"

describe("googleStatusInterval", () => {
  it("polls only while a login is pending", () => {
    expect(googleStatusInterval(true)).toBe(GOOGLE_POLL_INTERVAL_MS)
    expect(googleStatusInterval(false)).toBe(false)
    expect(googleStatusInterval(undefined)).toBe(false)
  })
})

describe("googleSyncProblem", () => {
  const status: GoogleStatus = {
    connected: true, email: "me@gmail.com", available: true, pending: false, reauthRequired: false, lastSyncAt: null, lastSyncError: null,
    pendingChanges: 0, lastConflict: null,
  }

  it("tells a refused authorization from a failed sync", () => {
    expect(googleSyncProblem({ ...status, connected: false, reauthRequired: true })).toBe("reauth")
    expect(googleSyncProblem({ ...status, lastSyncError: "Google Calendar could not be reached" })).toBe("error")
  })

  it("has nothing to say while the sync is fine or not in use", () => {
    expect(googleSyncProblem(status)).toBeNull()
    expect(googleSyncProblem(undefined)).toBeNull()
    expect(googleSyncProblem({ ...status, connected: false, lastSyncError: "left over" })).toBeNull()
  })
})

describe("hasPendingSync", () => {
  it("is true while some event waits for Google", () => {
    expect(hasPendingSync([{ syncState: null }, { syncState: "pending_update" }])).toBe(true)
    expect(hasPendingSync([{ syncState: null }])).toBe(false)
    expect(hasPendingSync(undefined)).toBe(false)
  })
})
