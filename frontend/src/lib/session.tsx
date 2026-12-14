import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import { api, ApiFailure, setCsrfToken, type MeResponse, type User } from './api'

type SessionState = {
  loading: boolean
  user: User | null
  me: MeResponse | null
  error: string | null
  signIn: (email: string, password: string, totp?: string) => Promise<{ totpRequired: boolean }>
  signOut: () => Promise<void>
  refresh: () => Promise<void>
  can: (permission: string) => boolean
}

const SessionContext = createContext<SessionState | null>(null)

export function SessionProvider({ children }: { children: ReactNode }) {
  const [loading, setLoading] = useState(true)
  const [me, setMe] = useState<MeResponse | null>(null)
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      const data = await api.get<MeResponse>('/me')
      setMe(data)
      setCsrfToken(data.csrf_token ?? null)
      setError(null)
    } catch (e) {
      // 401 is the normal signed-out state, not an error worth surfacing.
      if (!(e instanceof ApiFailure && e.status === 401)) {
        setError(e instanceof Error ? e.message : 'Could not reach the API')
      }
      setMe(null)
      setCsrfToken(null)
    } finally {
      setLoading(false)
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    const onSignedOut = () => {
      setMe(null)
      setCsrfToken(null)
    }
    window.addEventListener('astyrz:signed-out', onSignedOut)
    return () => window.removeEventListener('astyrz:signed-out', onSignedOut)
  }, [])

  const signIn = useCallback(async (email: string, password: string, totp?: string) => {
    const res = await api.post<{ totp_required?: boolean; csrf_token: string }>('/auth/login', {
      email,
      password,
      totp_code: totp && totp.length === 6 ? totp : undefined,
      recovery_code: totp && totp.length !== 6 ? totp : undefined,
    })
    setCsrfToken(res.csrf_token)
    await refresh()
    return { totpRequired: Boolean(res.totp_required) }
  }, [refresh])

  const signOut = useCallback(async () => {
    try {
      await api.post('/auth/logout')
    } finally {
      setMe(null)
      setCsrfToken(null)
    }
  }, [])

  const value = useMemo<SessionState>(
    () => ({
      loading,
      user: me?.user ?? null,
      me,
      error,
      signIn,
      signOut,
      refresh,
      can: (p: string) => Boolean(me?.permissions?.includes(p)),
    }),
    [loading, me, error, signIn, signOut, refresh],
  )

  return <SessionContext.Provider value={value}>{children}</SessionContext.Provider>
}

export function useSession() {
  const ctx = useContext(SessionContext)
  if (!ctx) throw new Error('useSession must be used inside SessionProvider')
  return ctx
}
