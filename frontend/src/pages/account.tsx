import { KeyRound, Laptop, ShieldCheck, Trash2, UserCog } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { api, fmt } from '../lib/api'
import { useSession } from '../lib/session'
import { useTheme } from '../lib/theme'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  Modal,
  PageHeader,
  Rows,
  SectionTitle,
  Skeleton,
  Tabs,
} from '../ui'

type LoginEvent = {
  id: number
  ip: string | null
  user_agent: string | null
  success: boolean
  reason: string | null
  created_at: string
}

type SessionRow = {
  id: string
  ip: string | null
  user_agent: string | null
  created_at: string
  last_seen_at: string
  current: boolean
}

type TokenRow = {
  id: string
  name: string
  prefix: string
  scopes: string[]
  created_at: string
  expires_at: string | null
  last_used_at: string | null
}

type SshKey = { id: string; name: string; fingerprint: string; created_at: string }

const TABS = [
  { id: 'security', label: 'Security' },
  { id: 'tokens', label: 'API tokens' },
  { id: 'ssh', label: 'SSH keys' },
  { id: 'activity', label: 'Login history' },
] as const

export function AccountPage() {
  const { me, refresh } = useSession()
  const [tab, setTab] = useState<(typeof TABS)[number]['id']>('security')
  const [error, setError] = useState<string | null>(null)

  if (!me) return <Skeleton className="h-40" />

  return (
    <div className="space-y-5">
      <PageHeader
        title="Account settings"
        subtitle={`${me.user.email} · ${me.user.role === 'admin' ? 'Administrator' : 'Customer'} account`}
      />

      {error && <ErrorNote>{error}</ErrorNote>}

      <Tabs tabs={TABS.map((t) => ({ id: t.id, label: t.label }))} active={tab} onChange={setTab} />

      {tab === 'security' && <SecurityTab onError={setError} onChange={refresh} />}
      {tab === 'tokens' && <TokensTab onError={setError} />}
      {tab === 'ssh' && <SshTab onError={setError} />}
      {tab === 'activity' && <ActivityTab />}
    </div>
  )
}

function SecurityTab({ onError, onChange }: { onError: (s: string | null) => void; onChange: () => void }) {
  const { me } = useSession()
  const { theme, setTheme } = useTheme()
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [sessions, setSessions] = useState<SessionRow[] | null>(null)
  const [setup, setSetup] = useState<{ secret: string; otpauth_url: string; recovery_codes: string[] } | null>(null)
  const [code, setCode] = useState('')
  const [note, setNote] = useState<string | null>(null)
  const [verification, setVerification] = useState<'idle' | 'sending' | 'queued'>('idle')
  const [disableOpen, setDisableOpen] = useState(false)
  const [confirmPw, setConfirmPw] = useState('')
  const [busy, setBusy] = useState(false)

  const loadSessions = useCallback(async () => {
    try {
      const d = await api.get<{ sessions: SessionRow[] }>('/me/sessions')
      setSessions(d.sessions)
    } catch (e) {
      onError(e instanceof Error ? e.message : 'Could not load active sessions.')
    }
  }, [])

  useEffect(() => {
    void loadSessions()
  }, [loadSessions])

  return (
    <div className="grid items-start gap-4 lg:grid-cols-2">
      <div className="space-y-4">
      <Card>
        <SectionTitle hint="saved on this device">Appearance</SectionTitle>
        <div className="flex items-center justify-between gap-3">
          <p className="text-[12.5px] leading-relaxed text-muted">
            Choose the interface theme. The header switch changes it from any page.
          </p>
          <div className="flex shrink-0 items-center gap-1 rounded-md border border-line bg-raised p-1">
            <button
              type="button"
              onClick={() => setTheme('dark')}
              className={`rounded px-2.5 py-1 text-[12px] ${
                theme === 'dark' ? 'bg-panel text-ink shadow-card' : 'text-muted hover:text-ink'
              }`}
            >
              Dark
            </button>
            <button
              type="button"
              onClick={() => setTheme('light')}
              className={`rounded px-2.5 py-1 text-[12px] ${
                theme === 'light' ? 'bg-panel text-ink shadow-card' : 'text-muted hover:text-ink'
              }`}
            >
              Light
            </button>
          </div>
        </div>
      </Card>

      <Card>
        <SectionTitle>Change password</SectionTitle>
        <div className="space-y-3">
          <Field label="Current password">
            <Input type="password" autoComplete="current-password" placeholder="Current password" value={current} onChange={(e) => setCurrent(e.target.value)} />
          </Field>
          <Field label="New password" hint="At least 12 characters, three character classes.">
            <Input type="password" autoComplete="new-password" placeholder="New password" value={next} onChange={(e) => setNext(e.target.value)} />
          </Field>
          <Button
            variant="primary"
            onClick={async () => {
              onError(null)
              setNote(null)
              try {
                await api.post('/me/password', { current_password: current, new_password: next, revoke_others: true })
                setNote('Password changed. Other sessions were signed out.')
                setCurrent('')
                setNext('')
                void loadSessions()
                onChange()
              } catch (e) {
                onError(e instanceof Error ? e.message : 'Failed')
              }
            }}
          >
            Update password
          </Button>
          {note && <div className="text-[14.5px] text-ok">{note}</div>}
        </div>
      </Card>

      </div>

      <div className="space-y-4">
      <Card>
        <SectionTitle>Profile</SectionTitle>
        <Rows
          items={[
            { label: 'Email', value: me!.user.email },
            { label: 'Role', value: me!.user.role },
            { label: 'Email verified', value: me!.user.email_verified ? 'yes' : 'no' },
            { label: 'Member since', value: fmt.date(me!.user.created_at) },
            { label: 'Last sign-in', value: fmt.date(me!.user.last_login_at) },
          ]}
        />
        {!me!.user.email_verified && (
          <div className="mt-4">
            {verification === 'queued' ? <p role="status" className="text-sm text-muted">Verification requested. Check your inbox.</p> :
              <Button loading={verification === 'sending'} onClick={async () => {
                setVerification('sending')
                onError(null)
                try {
                  await api.post('/me/email/verify-request')
                  setVerification('queued')
                } catch (e) {
                  setVerification('idle')
                  onError(e instanceof Error ? e.message : 'Could not request verification.')
                }
              }}>Send verification email</Button>}
          </div>
        )}
      </Card>

      <Card>
        <SectionTitle hint={me!.user.totp_enabled ? 'enabled' : 'not enabled'}>
          Two-factor authentication
        </SectionTitle>
        {me!.user.totp_enabled ? (
          <div className="space-y-3">
            <div className="flex items-center gap-2 text-[14.5px] text-ok">
              <ShieldCheck size={15} /> Authenticator app is protecting this account.
            </div>
            <Button variant="danger" onClick={() => setDisableOpen(true)}>
              Disable 2FA
            </Button>

            <Modal
              open={disableOpen}
              onClose={() => {
                setDisableOpen(false)
                setConfirmPw('')
              }}
              title="Disable two-factor authentication"
              footer={
                <>
                  <Button
                    onClick={() => {
                      setDisableOpen(false)
                      setConfirmPw('')
                    }}
                  >
                    Cancel
                  </Button>
                  <Button
                    variant="dangerSolid"
                    loading={busy}
                    disabled={confirmPw.length === 0}
                    onClick={async () => {
                      setBusy(true)
                      try {
                        await api.post('/me/2fa/disable', { password: confirmPw })
                        setDisableOpen(false)
                        setConfirmPw('')
                        onChange()
                      } catch (e) {
                        onError(e instanceof Error ? e.message : 'Failed')
                      } finally {
                        setBusy(false)
                      }
                    }}
                  >
                    Disable 2FA
                  </Button>
                </>
              }
            >
              <p>
                This removes the second factor from your account. You will be able to sign in with
                your password alone. Confirm with your current password.
              </p>
              <div className="mt-3">
                <Field label="Password">
                  <Input
                    type="password"
                    autoComplete="current-password"
                    value={confirmPw}
                    onChange={(e) => setConfirmPw(e.target.value)}
                    autoFocus
                  />
                </Field>
              </div>
            </Modal>
          </div>
        ) : setup ? (
          <div className="space-y-3">
            <p className="text-[14.5px] text-muted">
              Add this secret to your authenticator, then confirm with a 6-digit code.
            </p>
            <div className="rounded-lg border border-line bg-raised p-3 font-mono text-[13.5px] tracking-wider text-ink break-all">
              {setup.secret}
            </div>
            <Field label="6-digit code">
              <Input value={code} onChange={(e) => setCode(e.target.value)} inputMode="numeric" placeholder="123456" />
            </Field>
            <Button
              variant="primary"
              onClick={async () => {
                try {
                  await api.post('/me/2fa/enable', { code, recovery_codes: setup.recovery_codes })
                  setSetup(null)
                  onChange()
                } catch (e) {
                  onError(e instanceof Error ? e.message : 'Failed')
                }
              }}
            >
              Enable 2FA
            </Button>
            <div className="rounded-lg border border-line p-3">
              <div className="text-[13.5px] text-muted">Recovery codes — store these now</div>
              <div className="mt-1 grid grid-cols-2 gap-1 font-mono text-[14.5px] text-ink">
                {setup.recovery_codes.map((c) => (
                  <span key={c}>{c}</span>
                ))}
              </div>
            </div>
          </div>
        ) : (
          <Button
            onClick={async () => {
              try {
                setSetup(await api.post('/me/2fa/setup'))
              } catch (e) {
                onError(e instanceof Error ? e.message : 'Failed')
              }
            }}
          >
            <ShieldCheck size={14} /> Set up 2FA
          </Button>
        )}
      </Card>
      </div>

      <Card className="lg:col-span-2">
        <SectionTitle hint={`${sessions?.length ?? 0} active`}>Sessions</SectionTitle>
        {!sessions ? (
          <Skeleton className="h-16" />
        ) : sessions.length === 0 ? (
          <EmptyState icon={<Laptop size={18} />} title="No active sessions" />
        ) : (
          <div className="max-h-[340px] divide-y divide-line overflow-y-auto pr-1 scroll-thin">
            {sessions.map((s) => (
              <div key={s.id} className="flex items-center justify-between gap-3 px-1 py-2.5">
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2 text-[13.5px] text-ink">
                    <span className="font-mono">{s.ip ?? 'unknown ip'}</span>
                    {s.current && <Badge tone="ok">this device</Badge>}
                  </div>
                  <div
                    className="mt-0.5 truncate text-[12.5px] text-dim"
                    title={s.user_agent ?? undefined}
                  >
                    {s.user_agent ?? 'unknown client'}
                    <span className="text-dim"> · seen {fmt.ago(s.last_seen_at)}</span>
                  </div>
                </div>
                {!s.current && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={async () => {
                      await api.del(`/me/sessions/${s.id}`)
                      void loadSessions()
                    }}
                  >
                    Revoke
                  </Button>
                )}
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}

function TokensTab({ onError }: { onError: (s: string | null) => void }) {
  const [rows, setRows] = useState<TokenRow[] | null>(null)
  const [open, setOpen] = useState(false)
  const [name, setName] = useState('')
  const [scopes, setScopes] = useState('vm:read')
  const [days, setDays] = useState('30')
  const [created, setCreated] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const d = await api.get<{ tokens: TokenRow[] }>('/me/tokens')
      setRows(d.tokens)
    } catch {
      setRows([])
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[15px] font-medium text-ink">API tokens</div>
            <p className="mt-0.5 text-[13.5px] text-muted">
              Tokens can never grant more than your own role allows.
            </p>
          </div>
          <Button variant="primary" onClick={() => setOpen(true)}>
            <KeyRound size={14} /> New token
          </Button>
        </div>
      </Card>

      <Card padded={false}>
        {!rows ? (
          <div className="p-5"><Skeleton className="h-14" /></div>
        ) : rows.length === 0 ? (
          <EmptyState title="No API tokens" body="Create one for automation or CI." />
        ) : (
          <div className="divide-y divide-line">
            {rows.map((t) => (
              <div key={t.id} className="flex items-center justify-between px-5 py-3">
                <div>
                  <div className="text-[14.5px] text-ink">
                    {t.name} <span className="font-mono text-[12.5px] text-dim">ast_{t.prefix}_…</span>
                  </div>
                  <div className="text-[14.5px] text-dim">
                    {t.scopes.join(', ')} · created {fmt.date(t.created_at)}
                    {t.last_used_at ? ` · used ${fmt.ago(t.last_used_at)}` : ' · never used'}
                  </div>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={async () => {
                    await api.del(`/me/tokens/${t.id}`)
                    void load()
                  }}
                >
                  <Trash2 size={13} /> Revoke
                </Button>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal
        open={open}
        onClose={() => {
          setOpen(false)
          setCreated(null)
        }}
        title={created ? 'Token created' : 'Create API token'}
        footer={
          created ? (
            <Button onClick={() => { setOpen(false); setCreated(null); void load() }}>Done</Button>
          ) : (
            <>
              <Button onClick={() => setOpen(false)}>Cancel</Button>
              <Button
                variant="primary"
                onClick={async () => {
                  onError(null)
                  try {
                    const r = await api.post<{ token: string }>('/me/tokens', {
                      name,
                      scopes: scopes.split(',').map((s) => s.trim()).filter(Boolean),
                      expires_in_days: Number(days),
                    })
                    setCreated(r.token)
                  } catch (e) {
                    onError(e instanceof Error ? e.message : 'Failed')
                  }
                }}
              >
                Create
              </Button>
            </>
          )
        }
      >
        {created ? (
          <div className="space-y-2">
            <p>This is the only time the token is shown.</p>
            <div className="break-all rounded-lg border border-line bg-raised p-3 font-mono text-[13.5px] text-ink">
              {created}
            </div>
          </div>
        ) : (
          <div className="space-y-3">
            <Field label="Name">
              <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="ci-deploy" />
            </Field>
            <Field label="Scopes" hint="Comma separated, e.g. vm:read,vm:power,vm:console">
              <Input value={scopes} onChange={(e) => setScopes(e.target.value)} />
            </Field>
            <Field label="Expires after">
              <select className="h-10 w-full rounded-md border border-line-strong bg-raised px-3 text-ink" value={days} onChange={e => setDays(e.target.value)}>
                {[7, 30, 90, 365].map(n => <option key={n} value={n}>{n} days</option>)}
              </select>
            </Field>
          </div>
        )}
      </Modal>
    </div>
  )
}

function SshTab({ onError }: { onError: (s: string | null) => void }) {
  const [rows, setRows] = useState<SshKey[] | null>(null)
  const [name, setName] = useState('')
  const [key, setKey] = useState('')

  const load = useCallback(async () => {
    try {
      const d = await api.get<{ keys: SshKey[] }>('/me/ssh-keys')
      setRows(d.keys)
    } catch {
      setRows([])
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <div className="space-y-4">
      <Card>
        <SectionTitle hint="used by cloud-init at reinstall">Add a public key</SectionTitle>
        <div className="space-y-3">
          <Field label="Name">
            <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="laptop" />
          </Field>
          <Field label="Public key" hint="ssh-ed25519 AAAA… user@host">
            <textarea
              value={key}
              onChange={(e) => setKey(e.target.value)}
              rows={3}
              className="w-full rounded-lg border border-line bg-panel px-3 py-2 font-mono text-[13.5px] text-ink hover:border-line-strong focus:border-accent/70 focus:outline-none"
            />
          </Field>
          <Button
            variant="primary"
            onClick={async () => {
              onError(null)
              try {
                await api.post('/me/ssh-keys', { name, public_key: key })
                setName('')
                setKey('')
                void load()
              } catch (e) {
                onError(e instanceof Error ? e.message : 'Failed')
              }
            }}
          >
            Add key
          </Button>
        </div>
      </Card>

      <Card padded={false}>
        {!rows ? (
          <div className="p-5"><Skeleton className="h-12" /></div>
        ) : rows.length === 0 ? (
          <EmptyState title="No SSH keys" />
        ) : (
          <div className="divide-y divide-line">
            {rows.map((k) => (
              <div key={k.id} className="flex items-center justify-between px-5 py-3">
                <div>
                  <div className="text-[14.5px] text-ink">{k.name}</div>
                  <div className="font-mono text-[14.5px] text-dim">{k.fingerprint}</div>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={async () => {
                    await api.del(`/me/ssh-keys/${k.id}`)
                    void load()
                  }}
                >
                  <Trash2 size={13} />
                </Button>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}

function ActivityTab() {
  const [rows, setRows] = useState<LoginEvent[] | null>(null)
  useEffect(() => {
    api
      .get<{ events: LoginEvent[] }>('/me/logins')
      .then((d) => setRows(d.events))
      .catch(() => setRows([]))
  }, [])

  return (
    <Card padded={false}>
      {!rows ? (
        <div className="p-5"><Skeleton className="h-16" /></div>
      ) : rows.length === 0 ? (
        <EmptyState icon={<UserCog size={18} />} title="No sign-ins recorded" />
      ) : (
        <div className="divide-y divide-line">
          {rows.map((e) => (
            <div key={e.id} className="flex items-center justify-between px-5 py-2.5">
              <div className="flex items-center gap-2">
                <Badge tone={e.success ? 'ok' : 'bad'}>{e.success ? 'ok' : 'failed'}</Badge>
                <span className="text-[14.5px] text-ink">{e.ip ?? 'unknown ip'}</span>
                {e.reason && <span className="text-[14.5px] text-dim">{e.reason}</span>}
              </div>
              <span className="text-[14.5px] text-dim">{fmt.date(e.created_at)}</span>
            </div>
          ))}
        </div>
      )}
    </Card>
  )
}
