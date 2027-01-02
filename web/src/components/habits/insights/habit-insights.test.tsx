import { fireEvent, screen, within } from "@testing-library/react"
import { afterEach, expect, it } from "vitest"
import { HabitInsights } from "@/components/habits/insights/habit-insights"
import { toDayKey } from "@/lib/dates"
import { HabitsPage } from "@/routes/habits"
import { mockApi, resetApiMock } from "@/test/mock-api"
import { renderWithProviders } from "@/test/render-with-providers"

afterEach(() => {
  resetApiMock()
  localStorage.clear()
})

it("filters the preview and keeps the selected range when switching habits", async () => {
  mockApi({
    "GET /habits": () => ({ items: [] }),
    "GET /habits/logs": () => ({ items: [] }),
  })
  renderWithProviders(<HabitsPage />)
  fireEvent.click(await screen.findByRole("tab", { name: "Insights" }))
  const filters = within(screen.getByRole("group", { name: "Habits to compare" }))
  const water = filters.getByRole("button", { name: /Drink water/ })
  fireEvent.click(water)
  expect(screen.queryByLabelText("Open insights for Drink water")).toBeNull()
  fireEvent.click(water)
  fireEvent.click(screen.getByLabelText("Open insights for Drink water"))
  const select = screen.getByLabelText("Switch habit")
  expect(select).toHaveValue("mock-water")
  fireEvent.click(screen.getByRole("tab", { name: "12 months" }))
  fireEvent.change(select, { target: { value: "mock-read" } })
  expect(select).toHaveValue("mock-read")
  fireEvent.click(screen.getByLabelText("Back"))
  expect(screen.getByRole("tab", { name: "12 months", selected: true })).toBeInTheDocument()
})

it("keeps the last habit visible and shows no streak for a new habit", async () => {
  const habit = { id: "read", name: "Read", emoji: "📖", unit: "pages", target: 5, startDay: toDayKey() }
  renderWithProviders(<HabitInsights data={{ habits: [habit], logs: new Map() }} />)
  const chip = within(await screen.findByRole("group", { name: "Habits to compare" })).getByRole("button")
  fireEvent.click(chip)
  expect(chip).toHaveAttribute("aria-pressed", "true")
  fireEvent.click(screen.getByText("—%"))
  expect(screen.getByText("No streaks in the last year yet.")).toBeInTheDocument()
})
