import { useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { Copy, Eye, EyeOff, KeyRound, RefreshCcw, ShieldAlert, Trash2 } from 'lucide-react'
import { api } from '../../lib/api'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  Modal,
  Rows,
  SectionTitle,
  Skeleton,
  toast,
} from '../../ui'
import { useServer } from './ServerLayout'

// ---------------------------------------------------------------- credentials

type CredMeta = {
  credential: { username: string; known: boolean; source: string; updated_at: string } | null
  guest_agent: { reachable: boolean; error: string | null }
}

export function CredentialsSection() {
  const { detail, reload } = useServer()
  const [meta, setMeta] = useState<CredMeta | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [revealed, setRevealed] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [dialog, setDialog] = useState<'rotate' | 'set' | null>(null)
  const [manual, setManual] = useState('')
  useEffect(() => {
    if (!revealed) return
    const hide = () => setRevealed(null)
    const timer = window.setTimeout(hide, 30000)
    document.addEventListener('visibilitychange', hide)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', hide)
    }
  }, [revealed])

  const load = useCallback(async () => {
    try {
      setMeta(await api.get<CredMeta>(`/vms/${detail.vm.id}/credentials`))
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load credentials')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function reveal() {
    setError(null)
    try {
      const r = await api.post<{ password: string }>(`/vms/${detail.vm.id}/credentials/reveal`)
      setRevealed(r.password)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not read the password')
    }
  }

  async function rotate(password?: string) {
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ password: string; detail: string }>(`/vms/${detail.vm.id}/credentials/rotate`, {
        password: password || null,
      })
      setRevealed(r.password)
      setDialog(null)
      setManual('')
      toast(r.detail, 'ok')
      await load()
      await reload()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The guest rejected the change')
    } finally {
      setBusy(false)
    }
  }

  if (!meta) return error ? <ErrorNote>{error}</ErrorNote> : <Skeleton className="h-40 w-full" />

  const known = meta.credential?.known ?? false
  const agent = meta.guest_agent.reachable

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      <Card>
        <SectionTitle hint={agent ? 'guest agent connected' : 'guest agent unavailable'}>
          Root credentials
        </SectionTitle>
        <Rows
          items={[
            { label: 'Username', value: meta.credential?.username ?? 'root', mono: true },
            {
              label: 'Password',
              value: revealed ? (
                <span className="flex items-center gap-2">
                  <code className="font-mono text-[12.5px] text-ink">{revealed}</code>
                  <button
                    onClick={async () => {
                      try {
                        await navigator.clipboard.writeText(revealed)
                        toast('Copied', 'ok')
                      } catch { toast('Clipboard unavailable. Copy the password manually.', 'bad') }
                    }}
                    className="text-dim hover:text-ink"
                    aria-label="Copy password"
                  >
                    <Copy size={12} />
                  </button>
                  <button onClick={() => setRevealed(null)} className="text-dim hover:text-ink" aria-label="Hide">
                    <EyeOff size={12} />
                  </button>
                </span>
              ) : known ? (
                <button onClick={() => void reveal()} className="flex items-center gap-1.5 text-accent hover:underline">
                  <Eye size={12} /> Reveal (audited)
                </button>
              ) : (
                <span className="text-muted">not stored</span>
              ),
            },
            { label: 'Known to panel', value: known ? <Badge tone="ok">yes</Badge> : <Badge tone="warn">no</Badge> },
            {
              label: 'Last changed',
              value: meta.credential ? new Date(meta.credential.updated_at).toLocaleString() : '—',
            },
            {
              label: 'Guest agent',
              value: agent ? <Badge tone="ok">reachable</Badge> : <Badge tone="bad">unreachable</Badge>,
            },
          ]}
        />
        {!agent && meta.guest_agent.error && (
          <p className="mt-2 rounded-lg border border-bad/30 bg-bad/10 px-3 py-2 font-mono text-[11px] text-bad">
            {meta.guest_agent.error}
          </p>
        )}
      </Card>

      <Card>
        <SectionTitle hint="applied inside the guest">Change the root password</SectionTitle>
        {!agent ? (
          <p className="text-[12.5px] leading-relaxed text-muted">
            The guest agent is not answering, so the panel cannot set the password safely. Change it
            through <Link to={`/servers/${detail.vm.id}/reinstall`} className="text-accent hover:underline">reinstall</Link>{' '}
            or <Link to={`/servers/${detail.vm.id}/rescue`} className="text-accent hover:underline">rescue mode</Link>.
            The panel will not pretend a database value changes the guest password.
          </p>
        ) : (
          <div className="flex flex-wrap gap-2">
            <Button variant="primary" onClick={() => setDialog('rotate')} loading={busy && dialog === null}>
              <RefreshCcw size={13} /> Generate &amp; apply
            </Button>
            <Button variant="ghost" onClick={() => setDialog('set')}>
              <KeyRound size={13} /> Set a specific password
            </Button>
          </div>
        )}
      </Card>

      <Modal open={dialog !== null} onClose={() => { setDialog(null); setManual('') }} title={dialog === 'set' ? 'Set root password' : 'Generate a new root password'}>
        <div className="space-y-3">
          <p className="text-[12.5px] leading-relaxed text-muted">
            {dialog === 'set'
              ? 'The password is applied inside the guest through the QEMU agent and verified by reading the account back.'
              : 'A 24-character password is generated, applied inside the guest and stored encrypted for later reveal.'}
          </p>
          {dialog === 'set' && (
            <Field label="New password" hint="at least 12 characters, mixed classes">
              <Input type="password" autoComplete="new-password" value={manual} onChange={(e) => setManual(e.target.value)} className="font-mono" />
            </Field>
          )}
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => { setDialog(null); setManual('') }}>
              Cancel
            </Button>
            <Button
              variant="primary"
              loading={busy}
              disabled={dialog === 'set' && manual.length < 12}
              onClick={() => void rotate(dialog === 'set' ? manual : undefined)}
            >
              Apply
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}

// ---------------------------------------------------------------- hostname

export function HostnameSection() {
  const { detail, reload } = useServer()
  const [current, setCurrent] = useState<string | null>(null)
  const [agentError, setAgentError] = useState<string | null>(null)
  const [value, setValue] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ current: { hostname: string } | null; error?: string; display_name: string }>(
        `/vms/${detail.vm.id}/os-hostname`,
      )
      setCurrent(r.current?.hostname ?? null)
      setValue(r.current?.hostname ?? '')
      setAgentError(r.error ?? null)
    } catch (e) {
      setAgentError(e instanceof Error ? e.message : 'Could not read the hostname')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function apply() {
    setBusy(true)
    setError(null)
    try {
      const r = await api.put<{ detail: string }>(`/vms/${detail.vm.id}/os-hostname`, { hostname: value.trim() })
      toast(r.detail, 'ok')
      await load()
      await reload()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The guest rejected the change')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <SectionTitle hint="read from the operating system">Current hostname</SectionTitle>
        {agentError ? (
          <ErrorNote>{agentError}</ErrorNote>
        ) : current === null ? (
          <Skeleton className="h-8 w-48" />
        ) : (
          <p className="font-mono text-[15px] text-ink">{current}</p>
        )}
      </Card>

      <Card>
        <SectionTitle hint="changes inside the guest, not just the panel">Set hostname</SectionTitle>
        <div className="space-y-3">
          <Field label="Hostname" hint="letters, digits and hyphens; FQDNs are allowed">
            <Input value={value} onChange={(e) => setValue(e.target.value)} className="font-mono" placeholder="web01.example.com" />
          </Field>
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="primary" loading={busy} disabled={!value.trim() || value.trim() === current} onClick={() => void apply()}>
              Apply to the guest
            </Button>
            <span className="text-[11.5px] text-dim">
              Panel display name: <span className="text-muted">{detail.vm.name}</span> — change it on{' '}
              <Link to={`/servers/${detail.vm.id}/settings`} className="text-accent hover:underline">
                Server Settings
              </Link>
            </span>
          </div>
        </div>
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------- DNS

type Dns = {
  nameservers: string[]
  search_domain: string | null
  updated_at: string
  applied_at: string | null
  applied_error: string | null
}

export function DnsSection() {
  const { detail } = useServer()
  const [dns, setDns] = useState<Dns | null | undefined>(undefined)
  const [ns, setNs] = useState('1.1.1.1, 8.8.8.8')
  const [search, setSearch] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ dns: Dns | null }>(`/vms/${detail.vm.id}/dns`)
      setDns(r.dns)
      if (r.dns) {
        setNs(r.dns.nameservers.join(', '))
        setSearch(r.dns.search_domain ?? '')
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load DNS')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function save() {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const list = ns.split(',').map((s) => s.trim()).filter(Boolean)
      const r = await api.put<{ applied: boolean; error?: string; detail?: string }>(`/vms/${detail.vm.id}/dns`, {
        nameservers: list,
        search_domain: search.trim() || null,
      })
      if (r.applied) toast('DNS written to the guest', 'ok')
      else setNotice(r.error ?? 'Saved, but the guest did not accept it yet.')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not save DNS')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      {notice && <ErrorNote>{notice}</ErrorNote>}

      <Card>
        <SectionTitle hint="stored per server and pushed to /etc/resolv.conf">Nameservers</SectionTitle>
        <div className="space-y-3">
          <Field label="Nameservers" hint="comma separated IPs, at most four">
            <Input value={ns} onChange={(e) => setNs(e.target.value)} className="font-mono" placeholder="1.1.1.1, 8.8.8.8" />
          </Field>
          <Field label="Search domain" hint="optional">
            <Input value={search} onChange={(e) => setSearch(e.target.value)} className="font-mono" placeholder="example.com" />
          </Field>
          <Button variant="primary" loading={busy} onClick={() => void save()}>
            Save and apply
          </Button>
        </div>
      </Card>

      <Card>
        <SectionTitle>State</SectionTitle>
        {dns === undefined ? (
          <Skeleton className="h-10 w-full" />
        ) : dns === null ? (
          <p className="text-[12.5px] text-muted">No DNS configuration recorded yet.</p>
        ) : (
          <Rows
            items={[
              { label: 'Nameservers', value: dns.nameservers.join(', ') || '—', mono: true },
              { label: 'Search domain', value: dns.search_domain ?? '—', mono: true },
              { label: 'Saved', value: new Date(dns.updated_at).toLocaleString() },
              { label: 'Applied in guest', value: dns.applied_at ? new Date(dns.applied_at).toLocaleString() : 'not applied' },
              { label: 'Last error', value: dns.applied_error ?? '—', mono: true },
            ]}
          />
        )}
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------- SSH keys

type SshKey = { id: string; label: string; public_key: string; fingerprint: string; created_at: string }

export function SshKeysSection() {
  const { detail } = useServer()
  const [keys, setKeys] = useState<SshKey[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ keys: SshKey[] }>(`/vms/${detail.vm.id}/ssh-keys`)
      setKeys(r.keys)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load keys')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function apply() {
    setBusy('apply')
    setError(null)
    try {
      const r = await api.post<{ applied: number; detail: string }>(`/vms/${detail.vm.id}/ssh-keys/apply`)
      toast(`${r.applied} key(s) installed: ${r.detail}`, 'ok')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The guest rejected the keys')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="from your account">Public keys</SectionTitle>
          <Link to="/account">
            <Button size="sm" variant="ghost">
              Manage keys
            </Button>
          </Link>
        </div>
        {!keys ? (
          <Skeleton className="h-12 w-full" />
        ) : keys.length === 0 ? (
          <EmptyState icon={<KeyRound size={18} />} title="No keys on your account" body="Add a public key under Account, then install it here." />
        ) : (
          <>
            <div className="divide-y divide-line">
              {keys.map((k) => (
                <div key={k.id} className="py-2.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-[12.5px] text-ink">{k.label}</span>
                    <Badge tone="neutral">{k.fingerprint.slice(0, 28)}…</Badge>
                  </div>
                  <p className="mt-1 truncate font-mono text-[11px] text-dim">{k.public_key}</p>
                </div>
              ))}
            </div>
            <div className="mt-3 flex items-center gap-2">
              <Button variant="primary" size="sm" loading={busy === 'apply'} onClick={() => void apply()}>
                Install all keys on this server
              </Button>
              <span className="text-[11.5px] text-dim">Writes /root/.ssh/authorized_keys through the guest agent.</span>
            </div>
          </>
        )}
      </Card>
      <p className="text-[11.5px] leading-relaxed text-dim">
        Private keys never leave your machine. Installed keys are replaced as a set, so removing a key
        here and reinstalling revokes it.
      </p>
    </div>
  )
}

// ---------------------------------------------------------------- settings

export function SettingsSection() {
  const { detail, reload } = useServer()
  const [name, setName] = useState(detail.vm.name)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [confirm, setConfirm] = useState(false)
  const [reason, setReason] = useState('')

  async function save() {
    setBusy(true)
    setError(null)
    try {
      await api.put(`/vms/${detail.vm.id}/hostname`, { hostname: name.trim() })
      toast('Display name updated', 'ok')
      await reload()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not rename')
    } finally {
      setBusy(false)
    }
  }

  async function requestCancel() {
    setBusy(true)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/cancel-request`, { reason: reason.trim() || null })
      setConfirm(false)
      toast('Cancellation requested', 'ok')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not submit the request')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      <Card>
        <SectionTitle hint="this is the panel label, not the OS hostname">Display name</SectionTitle>
        <div className="flex flex-wrap items-end gap-2">
          <div className="min-w-[220px] flex-1">
            <Field label="Name">
              <Input value={name} onChange={(e) => setName(e.target.value)} />
            </Field>
          </div>
          <Button variant="primary" loading={busy} disabled={!name.trim() || name.trim() === detail.vm.name} onClick={() => void save()}>
            Save
          </Button>
        </div>
      </Card>

      <Card>
        <SectionTitle hint="reviewed by staff">Service</SectionTitle>
        <Rows
          items={[
            { label: 'Service status', value: <Badge tone={detail.billing_state === 'suspended' ? 'bad' : 'ok'}>{detail.billing_state ?? 'active'}</Badge> },
            { label: 'Expires', value: detail.expires_at ? new Date(detail.expires_at).toLocaleDateString() : '—' },
            { label: 'Plan', value: detail.plan_name ?? '—' },
            { label: 'Created', value: new Date(detail.vm.created_at).toLocaleString() },
          ]}
        />
        <div className="mt-3 flex flex-wrap items-center gap-2">
          <Button variant="danger" onClick={() => setConfirm(true)}>
            <Trash2 size={13} /> Request cancellation
          </Button>
          <span className="text-[11.5px] text-dim">Deletion is performed by staff after review; nothing is destroyed immediately.</span>
        </div>
      </Card>

      <Modal open={confirm} onClose={() => setConfirm(false)} title="Request service cancellation">
        <div className="space-y-3">
          <div className="flex items-start gap-2 rounded-lg border border-warn/30 bg-warn/10 px-3 py-2.5 text-[12px] leading-relaxed text-warn">
            <ShieldAlert size={14} className="mt-0.5 shrink-0 text-bad" />
            Cancelling ends this service. Data is removed once staff process the request.
          </div>
          <Field label="Reason" hint="optional">
            <Input value={reason} onChange={(e) => setReason(e.target.value)} />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setConfirm(false)}>
              Keep service
            </Button>
            <Button variant="dangerSolid" loading={busy} onClick={() => void requestCancel()}>
              Submit request
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}
