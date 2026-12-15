import { PassThrough, Writable } from "node:stream"
import { beforeEach, describe, expect, it, vi } from "vitest"

const mocks = vi.hoisted(() => ({ tryOpenSecretKey: vi.fn() }))
vi.mock("./secret-key-recovery", () => ({ tryOpenSecretKey: mocks.tryOpenSecretKey }))

const { exportSecretKey, ExportExitCode, isSecretKeyExport } = await import("./secret-key-export")

function capture() {
  const output = new PassThrough()
  const chunks: Buffer[] = []
  output.on("data", (chunk: Buffer) => chunks.push(chunk))
  return { output, text: () => Buffer.concat(chunks).toString() }
}

beforeEach(() => {
  vi.clearAllMocks()
})

describe("isSecretKeyExport", () => {
  it("only answers to the exact flag", () => {
    expect(isSecretKeyExport(["/app/life-board-window", "--user-data-dir=/p", "--export-secret-key"])).toBe(true)
    expect(isSecretKeyExport(["/app/life-board-window", "--export-secret-key=1"])).toBe(false)
    expect(isSecretKeyExport(["/app/life-board-window"])).toBe(false)
  })
})

describe("exportSecretKey", () => {
  it("writes exactly one line in the sidecar format and wipes the key", async () => {
    const key = Buffer.alloc(32, 7)
    const base64 = key.toString("base64")
    mocks.tryOpenSecretKey.mockReturnValue({ status: "opened", secretKey: { key, resetSecrets: true } })
    const { output, text } = capture()

    await expect(exportSecretKey("/data", output)).resolves.toBe(ExportExitCode.exported)

    expect(mocks.tryOpenSecretKey).toHaveBeenCalledExactlyOnceWith("/data")
    const lines = text().split("\n")
    expect(lines).toHaveLength(2)
    expect(lines[1]).toBe("")
    expect(JSON.parse(lines[0])).toEqual({ type: "secret-key", key: base64, resetSecrets: true })
    expect(key.equals(Buffer.alloc(32))).toBe(true)
  })

  it.each([
    ["quit", ExportExitCode.quit],
    ["keyring-unavailable", ExportExitCode.keyringUnavailable],
    ["failed", ExportExitCode.failed],
  ] as const)("writes nothing and exits with its own code when the outcome is %s", async (status, code) => {
    mocks.tryOpenSecretKey.mockReturnValue({ status })
    const { output, text } = capture()
    await expect(exportSecretKey("/data", output)).resolves.toBe(code)
    expect(text()).toBe("")
  })

  it("fails when the line cannot be written", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {})
    mocks.tryOpenSecretKey.mockReturnValue({ status: "opened", secretKey: { key: Buffer.alloc(32, 1), resetSecrets: false } })
    const broken = new Writable({ write: (_chunk, _encoding, callback) => callback(new Error("EPIPE")) })
    broken.on("error", () => {})
    await expect(exportSecretKey("/data", broken)).resolves.toBe(ExportExitCode.failed)
    expect(vi.mocked(console.error).mock.calls.flat().join(" ")).not.toContain(Buffer.alloc(32, 1).toString("base64"))
  })

  it("keeps distinct, non-zero codes for the resident process", () => {
    expect(new Set(Object.values(ExportExitCode)).size).toBe(4)
    expect(ExportExitCode).toEqual({ exported: 0, failed: 1, quit: 3, keyringUnavailable: 4 })
  })
})
