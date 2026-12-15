import { dialog } from "electron"
import { t } from "./locale"
import { KeyringUnavailableError, loadSecretKey, resetSecretKey, UnreadableSecretKeyError } from "./secret-key"
import type { SecretKey } from "./secret-key"

/** Why no key came back: the user kept an unreadable key, no keyring, or another failure. */
export type SecretKeyOutcome =
  | { status: "opened"; secretKey: SecretKey }
  | { status: "quit" | "keyring-unavailable" | "failed" }

/**
 * Loads the secret key, or asks the user to replace it when the keyring can't
 * decrypt it. Failures are logged before any dialog, so a blocked start still
 * shows up in the logs.
 */
export function tryOpenSecretKey(dataDir: string): SecretKeyOutcome {
  try {
    return { status: "opened", secretKey: loadSecretKey(dataDir) }
  } catch (error) {
    console.error("Não foi possível carregar a chave dos segredos:", error)
    if (!(error instanceof UnreadableSecretKeyError)) {
      dialog.showErrorBox("Life Board", (error as Error).message)
      return { status: error instanceof KeyringUnavailableError ? "keyring-unavailable" : "failed" }
    }
  }

  const choice = dialog.showMessageBoxSync({
    type: "warning",
    title: "Life Board",
    message: t("secretKey.unreadable"),
    detail: t("secretKey.unreadableDetail"),
    buttons: [t("secretKey.reset"), t("secretKey.quit")],
    defaultId: 1,
    cancelId: 1,
    noLink: true,
  })
  if (choice !== 0) return { status: "quit" }
  console.warn("Chave dos segredos redefinida; os segredos cifrados com a anterior serão apagados.")
  return { status: "opened", secretKey: { key: resetSecretKey(dataDir), resetSecrets: true } }
}

/** Like `tryOpenSecretKey`; null when the app must quit. */
export function openSecretKey(dataDir: string): SecretKey | null {
  const outcome = tryOpenSecretKey(dataDir)
  return outcome.status === "opened" ? outcome.secretKey : null
}
