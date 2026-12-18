import { beforeEach, describe, expect, it, vi } from "vitest"

const mocks = vi.hoisted(() => ({ on: vi.fn(), getLocale: vi.fn(() => "en-US") }))
vi.mock("electron", () => ({ app: { getLocale: mocks.getLocale }, ipcMain: { on: mocks.on } }))

type Locale = typeof import("./locale")
let locale: Locale
beforeEach(async () => {
  vi.resetModules()
  vi.clearAllMocks()
  locale = await import("./locale")
})

const report = (language: unknown) => mocks.on.mock.calls.find(([channel]) => channel === "app:set-language")?.[1]({}, language)

describe("language", () => {
  it("follows the system until Settings reports one", () => {
    mocks.getLocale.mockReturnValue("pt-BR")
    expect(locale.t("tray.start")).toBe("Iniciar")
    mocks.getLocale.mockReturnValue("en-US")
    expect(locale.t("tray.start")).toBe("Start")
    expect(locale.t("tray.menuRunning", { phase: "Focus", minutes: 3 })).toBe("Focus — 3 min left")
  })

  it("uses the language of Settings, tells the listeners and ignores repeats and nonsense", () => {
    const changed = vi.fn()
    locale.onLanguageChange(changed)
    locale.registerLocale()
    for (const value of ["fr", 3, undefined]) report(value)
    report("pt")
    report("pt")
    expect(locale.t("tray.quit")).toBe("Sair")
    expect(changed).toHaveBeenCalledOnce()
  })

  it("also tells the resident process, once per change", () => {
    const resident = { send: vi.fn() }
    locale.registerLocale(resident)
    report("fr")
    report("pt")
    report("pt")
    report("en")
    expect(resident.send.mock.calls.map(([message]) => message)).toEqual([
      { type: "set-language", language: "pt" },
      { type: "set-language", language: "en" },
    ])
  })
})
