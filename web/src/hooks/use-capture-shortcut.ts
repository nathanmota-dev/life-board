import { useEffect, useState } from "react"
import { getCaptureShortcut } from "@/lib/desktop-capture"

export function useCaptureShortcut() {
  const [shortcut, setShortcut] = useState<string | null | undefined>()

  useEffect(() => {
    let latest = 0
    const load = () => {
      const request = ++latest
      void getCaptureShortcut().then((label) => {
        if (request === latest) setShortcut(label)
      }, () => {
        if (request === latest) setShortcut(null)
      })
    }
    load()
    window.addEventListener("focus", load)
    return () => {
      latest++
      window.removeEventListener("focus", load)
    }
  }, [])

  return shortcut
}
