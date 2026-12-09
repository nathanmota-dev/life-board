import { describe, expect, it } from "vitest"
import { capitalize, errorMessage, humanize } from "@/lib/format"
import { i18n } from "@/lib/i18n"
import { ApiError } from "@/services/api-client"

describe("humanize", () => {
  it("turns a snake_case code into a sentence", () => {
    expect(humanize("review_requested")).toBe("Review requested")
  })

  it("keeps an empty value empty", () => {
    expect(capitalize("")).toBe("")
  })
})

describe("errorMessage", () => {
  it("translates the Google client errors", () => {
    expect(errorMessage(new ApiError(400, "missing_credentials", "raw"))).toBe("Google Calendar isn't available in this build of Life Board.")
    expect(errorMessage(new ApiError(400, "invalid_credentials", "raw"))).toBe(i18n.t("errors.invalid_credentials"))
  })

  it("falls back to the server message for an unknown code", () => {
    expect(errorMessage(new ApiError(500, "teapot", "Server said no"))).toBe("Server said no")
  })

  it("explains a network failure", () => {
    expect(errorMessage(new TypeError("Failed to fetch"))).toBe(i18n.t("errors.network"))
  })

  it("has a generic message for anything that is not an error", () => {
    expect(errorMessage("boom")).toBe(i18n.t("common.unexpectedError"))
  })
})
