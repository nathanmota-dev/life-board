import { app, ipcMain } from "electron"
import type { ResidentClient } from "./resident"

// Copy for what the main process shows by itself (tray, notifications). The
// renderer reports the language picked in Settings; until then the OS locale wins.

type Language = "pt" | "en"

const en = {
  "phase.focus": "Focus",
  "phase.shortBreak": "Short break",
  "phase.longBreak": "Long break",
  "tray.running": "{{phase}} — {{time}} left",
  "tray.paused": "{{phase}} paused — {{time}} left",
  "tray.menuRunning": "{{phase}} — {{minutes}} min left",
  "tray.idle": "Pomodoro — {{time}}",
  "tray.start": "Start",
  "tray.pause": "Pause",
  "tray.resume": "Resume",
  "tray.skip": "Skip to next",
  "tray.reset": "Reset timer",
  "tray.openPomodoro": "Open Pomodoro",
  "tray.open": "Open Life Board",
  "tray.quit": "Quit",
  "notify.updateTitle": "Life Board update available",
  "notify.updateBody": "Version {{version}} is available. Open Settings → Updates to download it.",
  "notify.focusDone": "Focus session complete",
  "notify.takeBreak": "Time for a {{minutes}} min {{phase}}.",
  "notify.noBreak": "Nice work! Ready for the next one?",
  "notify.breakDone": "Break's over",
  "notify.backToFocus": "Back to focus — {{minutes}} min.",
  "notify.autoStarted": "The timer is already running.",
  "secretKey.unreadable": "Life Board can't read its encryption key",
  "secretKey.unreadableDetail":
    "The system keyring could not decrypt the key that protects saved secrets, such as the GitHub token. Reset the key to keep using the app: tasks, habits, goals and your other data stay as they are, and only the secrets have to be entered again.",
  "secretKey.reset": "Reset key",
  "secretKey.quit": "Quit",
  "resident.lost": "Life Board stopped",
  "resident.lostDetail": "The background process that keeps your data and the timer ended, so this window can't go on. Open Life Board again.",
  "resident.alreadyRunning": "Life Board is already running",
  "resident.alreadyRunningDetail": "Quit the previous version of Life Board from the tray before opening this one.",
}

const pt: Record<keyof typeof en, string> = {
  "phase.focus": "Foco",
  "phase.shortBreak": "Pausa curta",
  "phase.longBreak": "Pausa longa",
  "tray.running": "{{phase}} — faltam {{time}}",
  "tray.paused": "{{phase}} pausado — faltam {{time}}",
  "tray.menuRunning": "{{phase}} — faltam {{minutes}} min",
  "tray.idle": "Pomodoro — {{time}}",
  "tray.start": "Iniciar",
  "tray.pause": "Pausar",
  "tray.resume": "Retomar",
  "tray.skip": "Pular para o próximo",
  "tray.reset": "Reiniciar timer",
  "tray.openPomodoro": "Abrir Pomodoro",
  "tray.open": "Abrir Life Board",
  "tray.quit": "Sair",
  "notify.updateTitle": "Atualização do Life Board disponível",
  "notify.updateBody": "A versão {{version}} está disponível. Abra Configurações → Atualizações para baixar.",
  "notify.focusDone": "Sessão de foco concluída",
  "notify.takeBreak": "Hora de uma {{phase}} de {{minutes}} min.",
  "notify.noBreak": "Bom trabalho! Pronto para a próxima?",
  "notify.breakDone": "Pausa encerrada",
  "notify.backToFocus": "Hora de voltar ao foco — {{minutes}} min.",
  "notify.autoStarted": "O timer já está rodando.",
  "secretKey.unreadable": "O Life Board não consegue ler a chave de criptografia",
  "secretKey.unreadableDetail":
    "O chaveiro do sistema não decifrou a chave que protege os segredos salvos, como o token do GitHub. Redefina a chave para continuar usando o app: tarefas, hábitos, metas e seus outros dados continuam como estão, e só os segredos precisam ser informados de novo.",
  "secretKey.reset": "Redefinir chave",
  "secretKey.quit": "Sair",
  "resident.lost": "O Life Board parou",
  "resident.lostDetail": "O processo em segundo plano que guarda seus dados e o timer encerrou, então esta janela não pode continuar. Abra o Life Board de novo.",
  "resident.alreadyRunning": "O Life Board já está em execução",
  "resident.alreadyRunningDetail": "Feche a versão anterior do Life Board pela bandeja antes de abrir esta.",
}

export type MessageKey = keyof typeof en

let language: Language | null = null
const listeners = new Set<() => void>()

function currentLanguage(): Language {
  return language ?? (app.getLocale().startsWith("pt") ? "pt" : "en")
}

export function t(key: MessageKey, values: Record<string, string | number> = {}) {
  const template = (currentLanguage() === "pt" ? pt : en)[key]
  return template.replace(/\{\{(\w+)\}\}/g, (_match, name: string) => String(values[name] ?? ""))
}

export function onLanguageChange(listener: () => void) {
  listeners.add(listener)
}

/** With a resident process, it also gets the language, so its tray and notifications use it. */
export function registerLocale(resident: Pick<ResidentClient, "send"> | null = null) {
  ipcMain.on("app:set-language", (_event, next: unknown) => {
    if ((next !== "pt" && next !== "en") || next === language) return
    language = next
    resident?.send({ type: "set-language", language: next })
    for (const listener of listeners) listener()
  })
}
