import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react'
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
  const revision = useRef(0)

  const refresh = useCallback(async () => {
    const current = ++revision.current
    try {
      const data = await api.get<MeResponse>('/me')
      if (!data || typeof data !== 'object' || !data.user || !Array.isArray(data.permissions)) {
        throw new Error('The API returned an invalid session response.')
      }
      if (current !== revision.current) return
      setMe(data)
      setCsrfToken(data.csrf_token ?? null, data.user.id)
      setError(null)
    } catch (e) {
      if (current !== revision.current) return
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
      revision.current++
      setLoading(false)
      setMe(null)
      setCsrfToken(null)
    }
    const channel = typeof BroadcastChannel === 'function' ? new BroadcastChannel('astyrz-session') : null
    if (channel) channel.onmessage = () => {
      onSignedOut()
      void refresh()
    }
    window.addEventListener('astyrz:signed-out', onSignedOut)
    return () => {
      channel?.close()
      window.removeEventListener('astyrz:signed-out', onSignedOut)
    }
  }, [refresh])

  const signIn = useCallback(async (email: string, password: string, totp?: string) => {
    const res = await api.post<{ totp_required?: boolean; csrf_token: string }>('/auth/login', {
      email,
      password,
      totp_code: totp && totp.length === 6 ? totp : undefined,
      recovery_code: totp && totp.length !== 6 ? totp : undefined,
    })
    setCsrfToken(res.csrf_token)
    await refresh()
    changedSession()
    return { totpRequired: Boolean(res.totp_required) }
  }, [refresh])

  const signOut = useCallback(async () => {
    try {
      await api.post('/auth/logout')
    } finally {
      // Do not leave a stale authenticated shell open when the logout request itself
      // fails because the network or API is unavailable.
      window.dispatchEvent(new Event('astyrz:signed-out'))
      changedSession()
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

function changedSession() {
  if (typeof BroadcastChannel !== 'function') return
  const channel = new BroadcastChannel('astyrz-session')
  channel.postMessage('changed')
  channel.close()
}

export function useSession() {
  const ctx = useContext(SessionContext)
  if (!ctx) throw new Error('useSession must be used inside SessionProvider')
  return ctx
}
