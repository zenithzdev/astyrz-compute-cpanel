import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import { adminFleet, fleet, hydrateStates, normalizeServer, ApiError } from './api'
import { useAuth } from './session'
import type { Server } from './types'

interface FleetContextValue {
  servers: Server[]
  loading: boolean
  error: Error | null
  refresh: () => void
  lastUpdated: number | null
  isAdmin: boolean
}

const FleetContext = createContext<FleetContextValue | null>(null)

export function FleetProvider({ children }: { children: ReactNode }) {
  const { user } = useAuth()
  const [servers, setServers] = useState<Server[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<Error | null>(null)
  const [lastUpdated, setLastUpdated] = useState<number | null>(null)
  const [tick, setTick] = useState(0)
  const isAdmin = Boolean(user?.root_admin)

  const refresh = useCallback(() => setTick((n) => n + 1), [])

  useEffect(() => {
    if (!user) {
      setServers([])
      setLoading(false)
      return
    }
    let cancelled = false
    const load = async () => {
      try {
        let raw
        try {
          raw = isAdmin ? await adminFleet() : await fleet()
        } catch (err) {
          if (isAdmin && err instanceof ApiError && (err.status === 401 || err.status === 403)) {
            raw = await fleet()
          } else {
            throw err
          }
        }
        const normalized = raw.map(normalizeServer)
        const hydrated = await hydrateStates(normalized)
        if (cancelled) return
        setServers(hydrated.sort((a, b) => a.name.localeCompare(b.name)))
        setError(null)
        setLastUpdated(Date.now())
      } catch (err) {
        if (cancelled) return
        setError(err instanceof Error ? err : new Error(String(err)))
      } finally {
        if (!cancelled) setLoading(false)
      }
    }
    void load()
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') void load()
    }, 20000)
    const onVisibility = () => {
      if (document.visibilityState === 'visible') void load()
    }
    document.addEventListener('visibilitychange', onVisibility)
    return () => {
      cancelled = true
      clearInterval(timer)
      document.removeEventListener('visibilitychange', onVisibility)
    }
  }, [user, isAdmin, tick])

  const value = useMemo(
    () => ({ servers, loading, error, refresh, lastUpdated, isAdmin }),
    [servers, loading, error, refresh, lastUpdated, isAdmin],
  )
  return <FleetContext.Provider value={value}>{children}</FleetContext.Provider>
}

export function useFleet(): FleetContextValue {
  const ctx = useContext(FleetContext)
  if (!ctx) throw new Error('useFleet outside provider')
  return ctx
}

export function useServer(id: string | undefined): Server | null {
  const { servers } = useFleet()
  return servers.find((s) => s.id === id) ?? null
}
