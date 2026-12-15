import { tryOpenSecretKey } from "./secret-key-recovery"
import type { SecretKeyOutcome } from "./secret-key-recovery"

/**
 * The resident process (`src-tauri/crates/resident`) starts Electron once with
 * this flag to get the key of `secret.key.enc`, then keeps its own copy.
 */
export const EXPORT_SECRET_KEY_FLAG = "--export-secret-key"

/** Read by `src-tauri/crates/resident/src/linux/secret_key.rs`. */
export const ExportExitCode = { exported: 0, failed: 1, quit: 3, keyringUnavailable: 4 } as const

const failureCodes: Record<Exclude<SecretKeyOutcome["status"], "opened">, number> = {
  quit: ExportExitCode.quit,
  "keyring-unavailable": ExportExitCode.keyringUnavailable,
  failed: ExportExitCode.failed,
}

export function isSecretKeyExport(argv: readonly string[] = process.argv) {
  return argv.includes(EXPORT_SECRET_KEY_FLAG)
}

/**
 * Opens the key (with the usual dialogs) and writes it as one JSON line, in the
 * sidecar's `secret-key` format. The key never goes through arguments, the
 * environment, files or logs. Resolves with the exit code once the line is flushed.
 */
export async function exportSecretKey(dataDir: string, output: NodeJS.WritableStream = process.stdout) {
  const outcome = tryOpenSecretKey(dataDir)
  if (outcome.status !== "opened") return failureCodes[outcome.status]
  const { key, resetSecrets } = outcome.secretKey
  const line = `${JSON.stringify({ type: "secret-key", key: key.toString("base64"), resetSecrets })}\n`
  key.fill(0)
  try {
    await new Promise<void>((resolve, reject) => {
      output.write(line, (error) => (error ? reject(error) : resolve()))
    })
  } catch (error) {
    console.error("Não foi possível entregar a chave dos segredos:", error)
    return ExportExitCode.failed
  }
  return ExportExitCode.exported
}
