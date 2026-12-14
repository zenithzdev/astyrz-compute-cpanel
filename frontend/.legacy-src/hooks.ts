import { useCallback, useEffect, useRef, useState } from 'react'
import { ApiError } from './api'

export interface AsyncState<T> {
  data: T | null
  error: ApiError | Error | null
  loading: boolean
  refreshing: boolean
  refresh: () => void
}

export function useApi<T>(loader: (() => Promise<T>) | null, deps: unknown[] = [], pollMs = 0): AsyncState<T> {
  const [data, setData] = useState<T | null>(null)
  const [error, setError] = useState<ApiError | Error | null>(null)
  const [loading, setLoading] = useState(Boolean(loader))
  const [refreshing, setRefreshing] = useState(false)
  const [tick, setTick] = useState(0)
  const alive = useRef(true)
  const first = useRef(true)

  const refresh = useCallback(() => setTick((n) => n + 1), [])

  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])

  useEffect(() => {
    if (!loader) {
      setLoading(false)
      return
    }
    let cancelled = false
    if (first.current) setLoading(true)
    else setRefreshing(true)
    loader()
      .then((value) => {
        if (cancelled || !alive.current) return
        setData(value)
        setError(null)
      })
      .catch((err) => {
        if (cancelled || !alive.current) return
        setError(err instanceof Error ? err : new Error(String(err)))
      })
      .finally(() => {
        if (cancelled || !alive.current) return
        first.current = false
        setLoading(false)
        setRefreshing(false)
      })
    return () => {
      cancelled = true
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [...deps, tick])

  useEffect(() => {
    if (!pollMs || !loader) return
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') setTick((n) => n + 1)
    }, pollMs)
    return () => clearInterval(timer)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pollMs, ...deps])

  return { data, error, loading, refreshing, refresh }
}

export function useNow(intervalMs = 30000): number {
  const [now, setNow] = useState(Date.now())
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), intervalMs)
    return () => clearInterval(t)
  }, [intervalMs])
  return now
}
