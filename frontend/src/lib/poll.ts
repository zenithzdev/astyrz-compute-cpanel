import { useEffect, useRef } from 'react'

/**
 * Polls while the tab is visible and stops when it is hidden, so a background tab costs the
 * node nothing. Used for live VM state, where a stale badge is the most common complaint.
 */
export function usePoll(fn: () => void | Promise<void>, ms: number, enabled = true) {
  const saved = useRef(fn)
  saved.current = fn

  useEffect(() => {
    if (!enabled) return
    let timer: ReturnType<typeof setInterval> | null = null
    let stopped = false

    const tick = () => {
      if (stopped) return
      if (typeof document !== 'undefined' && document.hidden) return
      void saved.current()
    }

    const start = () => {
      if (timer) return
      timer = setInterval(tick, ms)
    }
    const stop = () => {
      if (timer) clearInterval(timer)
      timer = null
    }
    const onVisibility = () => {
      if (document.hidden) stop()
      else {
        tick()
        start()
      }
    }

    start()
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      stopped = true
      stop()
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [ms, enabled])
}
