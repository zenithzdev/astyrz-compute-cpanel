/**
 * API client.
 *
 * One place that knows about the v1 contract: base path, CSRF header, error shape and the
 * fact that the session lives in an HttpOnly cookie (so no token is ever kept in JS).
 */

export type ApiError = {
  code: string
  message: string
  details?: Array<{ field: string; message: string }> | unknown
}

export class ApiFailure extends Error {
  status: number
  code: string
  details?: unknown
  constructor(status: number, code: string, message: string, details?: unknown) {
    super(message)
    this.status = status
    this.code = code
    this.details = details
  }
}

const BASE = (import.meta.env.VITE_API_BASE as string | undefined) ?? '/api/v1'

let csrfToken: string | null = null
let accountId: string | null = null
export function setCsrfToken(t: string | null, id: string | null = null) {
  csrfToken = t
  accountId = id
}
export function getCsrfToken() {
  return csrfToken
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  return send<T>(path, init, true)
}

/**
 * A stale CSRF token happens legitimately: signing in on another tab rotates the session, and the
 * token held here belongs to the previous one. Rather than stranding the user on a "CSRF token
 * required" error, fetch the current token once and replay the request.
 */
async function send<T>(path: string, init: RequestInit, allowRetry: boolean): Promise<T> {
  const account = accountId
  const sentToken = csrfToken
  const method = (init.method ?? 'GET').toUpperCase()
  const headers = new Headers(init.headers)
  if (init.body && !headers.has('content-type')) headers.set('content-type', 'application/json')
  if (!['GET', 'HEAD', 'OPTIONS'].includes(method) && csrfToken) {
    headers.set('x-csrf-token', csrfToken)
  }

  const signal = method === 'GET'
    ? AbortSignal.any([...(init.signal ? [init.signal] : []), AbortSignal.timeout(30000)])
    : init.signal
  const res = await fetch(`${BASE}${path}`, { ...init, signal, headers, credentials: 'same-origin' })

  if (res.status === 204) return undefined as T

  const text = await res.text()
  const payload = text ? safeJson(text) : null

  if (!res.ok) {
    const err = (payload as { error?: ApiError } | null)?.error
    const code = err?.code ?? 'REQUEST_FAILED'

    if (allowRetry && (code === 'CSRF_MISSING' || code === 'CSRF_INVALID')) {
      const fresh = await fetch(`${BASE}/me`, { credentials: 'same-origin', signal: AbortSignal.timeout(10000) })
      if (fresh.ok) {
        const me = safeJson(await fresh.text()) as MeResponse | null
        if (account && accountId === account && me?.user?.id === account && me.csrf_token) {
          setCsrfToken(me.csrf_token, account)
          return send<T>(path, init, false)
        }
        if (account === accountId) window.dispatchEvent(new Event('astyrz:signed-out'))
      } else if (fresh.status === 401 && sentToken === csrfToken) {
        window.dispatchEvent(new Event('astyrz:signed-out'))
      }
    }

    // A 401 means the session is gone; the app redirects on this code.
    if ((res.status === 401 || code === 'ACCOUNT_RESTRICTED') && sentToken === csrfToken && path !== '/auth/login') {
      setCsrfToken(null)
      window.dispatchEvent(new CustomEvent('astyrz:signed-out'))
    }
    throw new ApiFailure(
      res.status,
      code,
      err?.message ?? `Request failed (${res.status})`,
      err?.details,
    )
  }
  if (text.trim() && payload === null) {
    throw new ApiFailure(
      res.status,
      'INVALID_RESPONSE',
      'The API returned an invalid response.',
    )
  }
  return payload as T
}

function safeJson(text: string): unknown {
  try {
    return JSON.parse(text)
  } catch {
    return null
  }
}

export const api = {
  get: <T>(path: string, signal?: AbortSignal) => request<T>(path, { method: 'GET', signal }),
  post: <T>(path: string, body?: unknown) =>
    request<T>(path, { method: 'POST', body: body === undefined ? undefined : JSON.stringify(body) }),
  put: <T>(path: string, body?: unknown) =>
    request<T>(path, { method: 'PUT', body: body === undefined ? undefined : JSON.stringify(body) }),
  patch: <T>(path: string, body?: unknown) =>
    request<T>(path, { method: 'PATCH', body: body === undefined ? undefined : JSON.stringify(body) }),
  del: <T>(path: string) => request<T>(path, { method: 'DELETE' }),
}

// ---------------------------------------------------------------- types

export type User = {
  id: string
  email: string
  role: 'customer' | 'admin'
  status: 'active' | 'suspended' | 'banned'
  display_name: string | null
  company: string | null
  plan_id: string | null
  totp_enabled: boolean
  email_verified: boolean
  last_login_at: string | null
  created_at: string
}

export type MeResponse = {
  user: User
  permissions: string[]
  plan: Plan | null
  csrf_token: string | null
}

export type Plan = {
  id: string
  slug: string
  name: string
  cpu_cores: number | null
  ram_mib: number | null
  disk_gib: number | null
  bandwidth_mbps: number | null
  ipv4_count: number | null
  ipv6_count: number | null
  max_vms: number | null
  snapshot_limit: number | null
  backup_limit: number | null
  price_cents: number
  currency: string
  is_active: boolean
}

export type Vm = {
  id: string
  vmid: number
  name: string
  hostname: string | null
  node: string | null
  state: 'running' | 'stopped' | 'paused' | 'suspended' | 'unknown'
  vcpus: number
  memory_mib: number
  disk_gib: number
  ostemplate: string | null
  last_status_at: string | null
  primary_ip?: string | null
  uptime_secs?: number | null
  created_at: string
  /** Present only in an operator view: whose machine this is. */
  owner_email?: string
}

export type VmList = { vms: Vm[]; total: number; limit: number; offset: number }

export type RrdPoint = {
  time: number | null
  cpu: number | null
  mem: number | null
  maxmem: number | null
  netin: number | null
  netout: number | null
  diskread: number | null
  diskwrite: number | null
  maxcpu: number | null
}

export type Dashboard = {
  counts: { total: number; running: number; stopped: number; paused: number }
  allocated: { vcpus: number; memory_mib: number; disk_gib: number }
  live: { cpu_fraction: number; mem_used_bytes: number; mem_total_bytes: number }
  nodes: Array<{
    id: string
    name: string
    status: string
    cores: number
    cpu_fraction: number | null
    mem_used_bytes: number
    mem_total_bytes: number
    disk_used_bytes: number
    disk_total_bytes: number
  }>
  recent_activity: Operation[]
  announcements: Announcement[]
  account: {
    email: string
    display_name: string | null
    created_at: string
    last_login_at: string | null
    email_verified: boolean
    totp_enabled: boolean
  }
  usage: Usage
  limits: PlanLimits | null
}

export type PlanLimits = {
  max_vms: number | null
  max_cores: number | null
  max_ram_mib: number | null
  max_disk_gib: number | null
  max_snapshots: number | null
  max_backups: number | null
  ipv4_count: number | null
  ipv6_count: number | null
  bandwidth_mbps: number | null
}

export type Usage = {
  vms: number
  cores: number
  ram_mib: number
  disk_gib: number
  snapshots: number
  backups: number
  ipv4: number
  ipv6: number
}

export type Operation = {
  id: string
  kind: string
  state: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled'
  error_message: string | null
  pve_upid: string | null
  created_at: string
  finished_at: string | null
  /** Backend progress detail, e.g. the reinstall chain step (0..6). */
  payload?: Record<string, unknown>
}

export type Announcement = {
  id: string
  title: string
  body: string
  level: 'info' | 'warning' | 'critical'
  published_at: string
}

// ---------------------------------------------------------------- formatting

export const fmt = {
  bytes(n: number | null | undefined, digits = 1): string {
    if (n === null || n === undefined || Number.isNaN(n)) return '—'
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB']
    let v = n
    let i = 0
    while (v >= 1024 && i < units.length - 1) {
      v /= 1024
      i++
    }
    return `${v.toFixed(i === 0 ? 0 : digits)} ${units[i]}`
  },
  mib(n: number | null | undefined): string {
    if (n === null || n === undefined) return '—'
    return n >= 1024 ? `${(n / 1024).toFixed(n % 1024 === 0 ? 0 : 1)} GiB` : `${n} MiB`
  },
  pct(n: number | null | undefined, digits = 0): string {
    if (n === null || n === undefined || Number.isNaN(n)) return '—'
    return `${(n * 100).toFixed(digits)}%`
  },
  ago(iso: string | null | undefined): string {
    if (!iso) return '—'
    const then = new Date(iso).getTime()
    const secs = Math.max(1, Math.floor((Date.now() - then) / 1000))
    if (secs < 60) return `${secs}s ago`
    if (secs < 3600) return `${Math.floor(secs / 60)}m ago`
    if (secs < 86400) return `${Math.floor(secs / 3600)}h ago`
    return `${Math.floor(secs / 86400)}d ago`
  },
  date(iso: string | null | undefined): string {
    if (!iso) return '—'
    return new Date(iso).toLocaleString(undefined, {
      year: 'numeric',
      month: 'short',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    })
  },
}
