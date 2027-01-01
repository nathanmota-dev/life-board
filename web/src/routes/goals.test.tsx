import { fireEvent, screen, waitFor, within } from "@testing-library/react"
import { afterEach, describe, expect, it } from "vitest"
import { GOAL_LAYOUT_STORAGE_KEY } from "@/lib/goals"
import { GoalsPage } from "@/routes/goals"
import { goalFixture } from "@/test/goal-fixtures"
import { mockApi, resetApiMock } from "@/test/mock-api"
import { renderWithProviders } from "@/test/render-with-providers"
import { calendarDay, chooseDay, openDatePicker, pickDay } from "@/test/pick-day"
import { fromDateInput } from "@/lib/dates"
import type { Goal, Milestone } from "@/types/goal"
import type { Habit } from "@/types/habit"

const now = Date.now()
const day = 24 * 60 * 60 * 1000
const marathon = goalFixture({
  startAt: new Date(now - 30 * day).toISOString(),
  targetAt: new Date(now + 30 * day).toISOString(),
  risk: "at_risk",
  expectedProgress: 50,
  milestoneMarkers: [{ id: "m1", title: "Half marathon", dueAt: new Date(now + 10 * day).toISOString(), completedAt: null }],
})
const promotion = goalFixture({ id: "g2", title: "Get promoted", domain: "career", progress: 80, risk: "overdue", targetAt: new Date(now - day).toISOString(), breakdown: { milestones: null, tasks: null, habits: null } })
const journal = goalFixture({ id: "g3", title: "Keep a journal", domain: "personal", targetAt: null, progressMode: "manual", progress: 35, risk: null, expectedProgress: null })
const water: Habit = { id: "h1", name: "Drink water", unit: "ml", target: 2000, step: 250, emoji: "💧", todayCount: 0, doneToday: false, streak: 0, createdAt: "2026-09-01T00:00:00.000Z" }
const milestone: Milestone = { id: "m1", goalId: "g1", title: "Half marathon", dueAt: null, completedAt: null, order: 0 }

const routes = (goals: Goal[], extra: Record<string, Parameters<typeof mockApi>[0][string]> = {}) =>
  mockApi({
    "GET /goals": () => ({ items: goals }),
    "GET /habits": () => ({ items: [water] }),
    "GET /tasks": () => ({ items: [], nextCursor: null }),
    "POST /links/resolve": () => ({ items: [] }),
    ...extra,
  })

afterEach(() => {
  resetApiMock()
  localStorage.clear()
})

describe("GoalsPage", () => {
  it("lists goals under every area, with the priority and overdue state", async () => {
    routes([marathon, { ...promotion, priority: "high" }, { ...journal, status: "paused" }])
    renderWithProviders(<GoalsPage />)

    const career = await screen.findByRole("region", { name: "Career" })
    expect(await within(career).findByRole("button", { name: "Get promoted" })).toBeInTheDocument()
    expect(within(career).getByText("Overdue")).toBeInTheDocument()
    expect(within(career).getByRole("button", { name: "Get promoted priority: High" })).toBeInTheDocument()
    expect(screen.getByRole("region", { name: "Health" })).toHaveTextContent("Run a marathon")
    expect(screen.getByRole("region", { name: "Personal" })).toHaveTextContent("Paused")
    expect(within(screen.getByRole("region", { name: "Learning" })).getByLabelText("Add a goal to Learning…")).toBeInTheDocument()
  })

  it("completes, reopens and hides completed goals", async () => {
    const { calls } = routes([marathon, { ...journal, status: "completed", completedAt: new Date(now).toISOString() }], {
      "PATCH /goals/g1": ({ body }) => ({ ...marathon, ...(body as object) }),
      "PATCH /goals/g3": ({ body }) => ({ ...journal, ...(body as object) }),
    })
    renderWithProviders(<GoalsPage />)

    fireEvent.click(await screen.findByRole("checkbox", { name: "Complete Run a marathon" }))
    fireEvent.click(screen.getByRole("checkbox", { name: "Reopen Keep a journal" }))
    await waitFor(() => expect(calls.filter((call) => call.method === "PATCH").map((call) => [call.path, call.body])).toEqual([["/goals/g1", { status: "completed" }], ["/goals/g3", { status: "active" }]]))

    fireEvent.click(screen.getByRole("button", { name: "Hide completed" }))
    expect(screen.queryByText("Keep a journal")).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole("button", { name: "Show completed" }))
    expect(screen.getByText("Keep a journal")).toBeInTheDocument()
  })

  it("adds a goal to an area and keeps the title when it fails", async () => {
    let fail = true
    const { calls } = routes([], { "POST /goals": ({ body }) => (fail ? [500, { error: "internal", message: "Broken." }] : { goal: { ...marathon, ...(body as object) }, milestonesCreated: 0 }) })
    renderWithProviders(<GoalsPage />)

    const input = await screen.findByLabelText("Add a goal to Career…")
    const submit = () => fireEvent.submit(input.closest("form") as HTMLFormElement)
    submit()
    fireEvent.change(input, { target: { value: " New job " } })
    submit()
    expect(await screen.findByRole("alert")).toHaveTextContent("Broken.")
    expect(input).toHaveValue(" New job ")

    fail = false
    submit()
    await waitFor(() => expect(input).toHaveValue(""))
    expect(calls.filter((call) => call.method === "POST").map((call) => call.body)).toEqual([{ title: "New job", domain: "career" }, { title: "New job", domain: "career" }])
  })

  it("changes the priority and the status from the row", async () => {
    const { calls } = routes([marathon], {
      "PATCH /goals/g1": ({ body }) => ({ ...marathon, ...(body as object) }),
      "DELETE /goals/g1": () => ({ ok: true }),
    })
    renderWithProviders(<GoalsPage />)
    const open = (name: string) => fireEvent.keyDown(screen.getByRole("button", { name }), { key: "Enter" })
    const patches = () => calls.filter((call) => call.method === "PATCH").map((call) => call.body)

    await screen.findByRole("button", { name: "Run a marathon" })
    open("Run a marathon priority: No priority")
    fireEvent.click(await screen.findByRole("menuitemradio", { name: "High" }))
    await waitFor(() => expect(patches()).toEqual([{ priority: "high" }]))

    open("Run a marathon actions")
    fireEvent.click(await screen.findByRole("menuitem", { name: "Pause" }))
    await waitFor(() => expect(patches().at(-1)).toEqual({ status: "paused" }))
    open("Run a marathon actions")
    fireEvent.click(await screen.findByRole("menuitem", { name: "Abandon" }))
    await waitFor(() => expect(patches().at(-1)).toEqual({ status: "abandoned" }))

    open("Run a marathon actions")
    fireEvent.click(await screen.findByRole("menuitem", { name: "Edit" }))
    expect(await screen.findByLabelText("Goal")).toHaveValue("Run a marathon")
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }))

    open("Run a marathon actions")
    fireEvent.click(await screen.findByRole("menuitem", { name: "Delete" }))
    await waitFor(() => expect(calls.some((call) => call.method === "DELETE" && call.path === "/goals/g1")).toBe(true))
  })

  it("resumes an abandoned goal", async () => {
    const { calls } = routes([{ ...marathon, status: "abandoned" }], { "PATCH /goals/g1": ({ body }) => ({ ...marathon, ...(body as object) }) })
    renderWithProviders(<GoalsPage />)

    expect(await screen.findByText("Abandoned")).toBeInTheDocument()
    fireEvent.keyDown(screen.getByRole("button", { name: "Run a marathon actions" }), { key: "Enter" })
    fireEvent.click(await screen.findByRole("menuitem", { name: "Resume" }))
    await waitFor(() => expect(calls.find((call) => call.method === "PATCH")?.body).toEqual({ status: "active" }))
  })

  it("checks off milestones inside the list", async () => {
    const { calls } = routes([marathon], {
      "GET /goals/g1": () => ({ goal: marathon, milestones: [milestone, { ...milestone, id: "m2", title: "10k race", completedAt: new Date(now).toISOString() }] }),
      "PATCH /goals/g1/milestones/m1": ({ body }) => ({ ...milestone, ...(body as object) }),
      "PATCH /goals/g1/milestones/m2": ({ body }) => ({ ...milestone, ...(body as object) }),
    })
    renderWithProviders(<GoalsPage />)

    fireEvent.click(await screen.findByRole("button", { name: "Run a marathon milestones" }))
    fireEvent.click(await screen.findByRole("checkbox", { name: "Half marathon" }))
    fireEvent.click(screen.getByRole("checkbox", { name: "10k race" }))
    await waitFor(() => expect(calls.filter((call) => call.method === "PATCH").map((call) => call.body)).toEqual([{ completedAt: expect.any(String) as string }, { completedAt: null }]))
  })

  it("shows the timeline with bars, markers and undated goals, and remembers the choice", async () => {
    routes([marathon, promotion, journal])
    const { unmount } = renderWithProviders(<GoalsPage />)

    fireEvent.click(await screen.findByRole("button", { name: "Timeline" }))
    const timeline = screen.getByRole("region", { name: "Timeline" })
    expect(within(timeline).getByRole("group", { name: "Health" })).toHaveTextContent("Run a marathon")
    expect(within(timeline).getByRole("group", { name: "Career" })).toHaveTextContent("Get promoted")
    expect(within(timeline).getByRole("img", { name: /Half marathon, due/ })).toBeInTheDocument()
    expect(within(timeline).getByText("Today")).toBeInTheDocument()
    expect(within(timeline).queryByText("Keep a journal")).not.toBeInTheDocument()
    expect(within(screen.getByRole("region", { name: "Without a target date" })).getByText("Keep a journal")).toBeInTheDocument()
    expect(localStorage.getItem(GOAL_LAYOUT_STORAGE_KEY)).toBe("timeline")

    unmount()
    renderWithProviders(<GoalsPage />)
    expect(await screen.findByRole("region", { name: "Timeline" })).toBeInTheDocument()
  })

  it("opens a goal from the timeline with its breakdown, history and linked habits", async () => {
    localStorage.setItem(GOAL_LAYOUT_STORAGE_KEY, "timeline")
    const { calls } = routes([marathon], {
      "GET /goals/g1": () => ({ goal: marathon, milestones: [milestone] }),
      "GET /goals/g1/progress": () => ({ items: [{ day: "2026-10-10", progress: 20 }], startingProgress: 10 }),
      "PATCH /goals/g1": ({ body }) => ({ ...marathon, ...(body as object) }),
      "PATCH /goals/g1/milestones/m1": ({ body }) => ({ ...milestone, ...(body as object) }),
      "POST /goals/g1/milestones": ({ body }) => ({ ...milestone, ...(body as object), id: "m2" }),
    })
    renderWithProviders(<GoalsPage />)

    fireEvent.click(await screen.findByRole("button", { name: /Run a marathon/ }))
    expect(await screen.findByText("Milestones 1/5")).toBeInTheDocument()
    expect(screen.getByText("Expected by now: 50%")).toBeInTheDocument()
    await waitFor(() => expect(calls.some((call) => call.path === "/goals/g1/progress" && call.query.get("from") && call.query.get("to"))).toBe(true))

    fireEvent.click(screen.getByRole("button", { name: "Link habits" }))
    fireEvent.click(await screen.findByRole("checkbox", { name: /Drink water/ }))
    await waitFor(() => expect(calls.find((call) => call.method === "PATCH")?.body).toEqual({ linkedHabitIds: ["h1"] }))

    await pickDay("Due date for Half marathon", "2026-11-20")
    await waitFor(() => expect(calls.find((call) => call.path === "/goals/g1/milestones/m1")?.body).toEqual({ dueAt: fromDateInput("2026-11-20") }))

    fireEvent.change(screen.getByLabelText("New milestone"), { target: { value: "10k race" } })
    await pickDay("New milestone due date", "2026-11-05")
    fireEvent.click(screen.getByRole("button", { name: "Add" }))
    await waitFor(() => expect(calls.find((call) => call.method === "POST")?.body).toEqual({ title: "10k race", dueAt: fromDateInput("2026-11-05") }))
  })

  it("switches between auto and manual progress", async () => {
    const { calls } = routes([journal], {
      "GET /goals/g3": () => ({ goal: journal, milestones: [] }),
      "GET /goals/g3/progress": () => ({ items: [], startingProgress: null }),
      "PATCH /goals/g3": ({ body }) => ({ ...journal, ...(body as object) }),
    })
    renderWithProviders(<GoalsPage />)

    fireEvent.click(await screen.findByRole("button", { name: "Keep a journal" }))
    const input = await screen.findByLabelText(/Progress typed by hand/)
    fireEvent.change(input, { target: { value: "120" } })
    fireEvent.blur(input)
    await waitFor(() => expect(calls.filter((call) => call.method === "PATCH").map((call) => call.body)).toEqual([{ progress: 100 }]))

    fireEvent.click(screen.getByRole("tab", { name: "Auto" }))
    await waitFor(() => expect(calls.filter((call) => call.method === "PATCH").at(-1)?.body).toEqual({ progressMode: "auto" }))
  })

  it("creates a goal with a start date and linked habits", async () => {
    const { calls } = routes([], { "POST /goals": ({ body }) => ({ goal: { ...marathon, ...(body as object) }, milestonesCreated: 0 }) })
    renderWithProviders(<GoalsPage />)

    fireEvent.click(await screen.findByRole("button", { name: "New goal" }))
    fireEvent.change(screen.getByLabelText("Goal"), { target: { value: "Hydrate" } })
    await pickDay("Start date", "2026-10-01")
    // The target can't come before the start.
    openDatePicker("Target date")
    expect(calendarDay("2026-09-30")).toBeDisabled()
    await chooseDay("Target date", "2026-12-31")
    fireEvent.click(screen.getByRole("button", { name: "Link habits" }))
    fireEvent.click(await screen.findByRole("checkbox", { name: /Drink water/ }))
    fireEvent.click(screen.getByRole("button", { name: "Create goal" }))

    await waitFor(() => expect(calls.find((call) => call.method === "POST" && call.path === "/goals")?.body).toMatchObject({
      title: "Hydrate",
      startAt: new Date(2026, 9, 1).toISOString(),
      targetAt: new Date(2026, 11, 31).toISOString(),
      linkedHabitIds: ["h1"],
    }))
  })
})
