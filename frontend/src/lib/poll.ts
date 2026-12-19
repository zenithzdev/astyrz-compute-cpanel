import { useEffect, useRef } from 'react'

/**
 * Polls while the tab is visible and stops when it is hidden, so a background tab costs the
 * node nothing. Used for live VM state, where a stale badge is the most common complaint.
 */
export function usePoll(fn: (signal: AbortSignal) => void | Promise<void>, ms: number, enabled = true, refreshKey?: string | number) {
  const saved = useRef(fn)
  saved.current = fn

  useEffect(() => {
    if (!enabled) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let running = false
    const controller = new AbortController()
    const { signal } = controller
    const schedule = () => {
      if (!signal.aborted && !document.hidden && !running) timer = setTimeout(tick, ms)
    }
    // Schedule from completion, so a slow response cannot stack up another request.
    async function tick() {
      if (running || signal.aborted || document.hidden) return
      running = true
      try {
        await saved.current(signal)
      } finally {
        running = false
        schedule()
      }
    }
    const onVisibility = () => {
      clearTimeout(timer)
      if (!document.hidden) void tick()
    }
    if (refreshKey !== undefined) void tick()
    else schedule()
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      controller.abort()
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [ms, enabled, refreshKey])
}
