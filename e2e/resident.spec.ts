import { existsSync, readFileSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { test, expect, isProcessAlive } from "./resident-fixtures"

test("resident: tray timer runs and completes with no window open", async ({ resident }) => {
  await resident.start(true)
  expect((await resident.status()).windowPid).toBeNull()

  await resident.menu("Iniciar")
  await expect.poll(async () => (await resident.status()).menu.some(item => item.label === "Pausar")).toBe(true)
  expect((await resident.status()).windowPid).toBeNull()

  await resident.advance(25 * 60_000)
  await expect.poll(async () => (await resident.status()).notifications.length).toBe(1)
  const status = await resident.status()
  expect(status.windowPid).toBeNull()
  expect(status.notifications[0].route).toBe("/pomodoro")
  expect(status.notifications[0].title).toBe("Sessão de foco concluída")
})

test("resident: close and reopen leaves no Electron behind and ten cycles stay clean", async ({ resident }) => {
  writeFileSync(join(resident.profile, "startup-settings.json"), JSON.stringify({ startOnLogin: false, keepInBackground: true }))
  await resident.start(false)
  await resident.ready("Painel")

  const created = await resident.api!.post("tasks", { data: { title: "Resident persisted task", status: "today" } })
  expect(created.ok()).toBe(true)

  const firstPid = (await resident.status()).windowPid
  expect(firstPid).not.toBeNull()
  await resident.closeWindow()
  expect(isProcessAlive(firstPid!)).toBe(false)

  await resident.menu("Abrir Life Board")
  await resident.connectWindow()
  await resident.ready("Painel")
  const secondPid = (await resident.status()).windowPid
  expect(secondPid).not.toBeNull()
  expect(secondPid).not.toBe(firstPid)
  await resident.go("Tarefas")
  await expect(resident.page!.getByText("Resident persisted task", { exact: true })).toBeVisible()

  await resident.closeWindow()
  for (let cycle = 0; cycle < 10; cycle++) {
    await resident.menu("Abrir Life Board")
    await resident.connectWindow()
    await resident.ready("Painel")
    const cyclePid = (await resident.status()).windowPid
    expect(cyclePid).not.toBeNull()
    await resident.closeWindow()
    expect(isProcessAlive(cyclePid!)).toBe(false)
  }
})

test("resident: notification click opens the target route with updated state", async ({ resident }) => {
  await resident.start(true)
  await resident.menu("Iniciar")
  await resident.advance(25 * 60_000)
  await expect.poll(async () => (await resident.status()).notifications.length).toBe(1)
  const notification = (await resident.status()).notifications[0]

  await resident.clickNotification(notification.id)
  await resident.connectWindow(/#\/pomodoro/)
  await resident.ready("Pomodoro")
  const state = await resident.page!.evaluate(() => window.desktop!.pomodoro!.getState())
  expect(state.today.sessions).toBe(1)
  expect(state.today.focusMinutes).toBe(25)
})

test("resident: capture shortcut opens quick capture with no window and saves to inbox", async ({ resident }) => {
  writeFileSync(join(resident.profile, "startup-settings.json"), JSON.stringify({ startOnLogin: false, keepInBackground: true }))
  await resident.start(true)
  expect((await resident.status()).windowPid).toBeNull()

  await resident.triggerShortcut()
  const capture = await resident.connectWindow(/#\/capture/)
  const capturePid = (await resident.status()).windowPid
  expect(capturePid).not.toBeNull()
  await expect(capture.getByRole("textbox", { name: "Texto da captura" })).toBeVisible()
  await capture.getByRole("textbox", { name: "Texto da captura" }).fill("Captured in resident mode")
  await capture.keyboard.press("Enter")
  await resident.disconnectBrowser()
  await expect.poll(() => isProcessAlive(capturePid!)).toBe(false)
  await expect.poll(async () => (await resident.status()).windowPid).toBeNull()

  await resident.menu("Abrir Life Board")
  await resident.connectWindow()
  await resident.ready("Painel")
  await resident.go("Caixa de entrada")
  await expect(resident.page!.getByText("Captured in resident mode", { exact: true })).toBeVisible()
})

test("resident: startup settings write autostart and control background exit", async ({ resident }) => {
  await resident.start(false)
  await resident.ready("Painel")
  await resident.go("Configurações")

  const loginSwitch = resident.page!.getByRole("switch", { name: "Iniciar o Life Board quando eu entrar no sistema", exact: true })
  const bgSwitch = resident.page!.getByRole("switch", { name: "Continuar em segundo plano ao fechar a janela", exact: true })
  const autostartPath = join(resident.configDir, "autostart/dev.nathanmota.lifeboard.desktop")

  await loginSwitch.click()
  await expect.poll(() => existsSync(autostartPath)).toBe(true)
  expect(readFileSync(autostartPath, "utf8")).toContain("--hidden")

  await bgSwitch.click()
  await expect(bgSwitch).toBeChecked()
  await resident.closeWindow(true)

  await resident.menu("Abrir Life Board")
  await resident.connectWindow()
  await resident.ready("Painel")
  await resident.go("Configurações")
  await resident.page!.getByRole("switch", { name: "Iniciar o Life Board quando eu entrar no sistema", exact: true }).click()
  await expect.poll(() => existsSync(autostartPath)).toBe(false)
  await resident.page!.getByRole("switch", { name: "Continuar em segundo plano ao fechar a janela", exact: true }).click()

  const residentPid = resident.resident!.pid!
  await resident.closeWindow(false)
  await resident.waitForResidentExit(residentPid)
})

test("resident: second launch opens the window while hidden launch stays quiet", async ({ resident }) => {
  await resident.start(true)
  expect((await resident.status()).windowPid).toBeNull()

  expect(await resident.launchSecond(true)).toBe(0)
  expect((await resident.status()).windowPid).toBeNull()

  expect(await resident.launchSecond(false)).toBe(0)
  await resident.connectWindow()
  await resident.ready("Painel")
  expect((await resident.status()).windowPid).not.toBeNull()
})

test("resident: update restart preserves a running timer and data", async ({ resident }) => {
  await resident.start(false)
  await resident.ready("Painel")
  const created = await resident.api!.post("tasks", { data: { title: "Survives resident restart", status: "today" } })
  expect(created.ok()).toBe(true)

  await resident.go("Pomodoro")
  await resident.page!.getByRole("button", { name: "Iniciar", exact: true }).click()
  await expect(resident.page!.getByRole("button", { name: "Pausar", exact: true })).toBeVisible()

  const oldPid = resident.resident!.pid!
  await resident.disconnectBrowser()
  await resident.triggerRestart()
  await resident.waitForResidentExit(oldPid)

  await expect.poll(async () => {
    try { return (await resident.status()).ok } catch { return false }
  }, { timeout: 20_000 }).toBe(true)

  await resident.connectWindow()
  await resident.ready("Painel")
  await resident.go("Pomodoro")
  await expect(resident.page!.getByRole("button", { name: "Pausar", exact: true })).toBeVisible()
  const state = await resident.page!.evaluate(() => window.desktop!.pomodoro!.getState())
  expect(state.status).toBe("running")
  await resident.go("Tarefas")
  await expect(resident.page!.getByText("Survives resident restart", { exact: true })).toBeVisible()
})

test("resident: quit stops both window and resident with no process left", async ({ resident }) => {
  await resident.start(false)
  await resident.ready("Painel")
  const before = await resident.status()
  const residentPid = resident.resident!.pid!
  const windowPid = before.windowPid!

  await resident.disconnectBrowser()
  await resident.menu("Sair")
  await resident.waitForResidentExit(residentPid)
  await expect.poll(() => isProcessAlive(windowPid)).toBe(false)
  await expect.poll(async () => {
    try { await fetch(`${before.apiUrl}/api/health`); return false } catch { return true }
  }).toBe(true)
})

test("resident: killing Electron leaves resident alive and able to reopen", async ({ resident }) => {
  await resident.start(false)
  await resident.ready("Painel")
  await resident.menu("Iniciar")
  const before = await resident.status()
  const crashedPid = before.windowPid!
  const residentPid = resident.resident!.pid!

  await resident.disconnectBrowser()
  process.kill(crashedPid, "SIGKILL")
  await expect.poll(() => isProcessAlive(crashedPid)).toBe(false)
  await expect.poll(async () => (await resident.status()).windowPid).toBeNull()
  expect(isProcessAlive(residentPid)).toBe(true)
  expect((await resident.status()).menu.some(item => item.label === "Pausar")).toBe(true)

  await resident.menu("Abrir Life Board")
  await resident.connectWindow()
  await resident.ready("Painel")
  const reopenedPid = (await resident.status()).windowPid
  expect(reopenedPid).not.toBeNull()
  expect(reopenedPid).not.toBe(crashedPid)
})
