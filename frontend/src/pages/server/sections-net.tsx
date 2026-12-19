import { useCallback, useEffect, useState } from 'react'
import { Archive, Camera, Lock, Network, Plus, Timer, Trash2 } from 'lucide-react'
import { api } from '../../lib/api'
import {
  Badge,
  Button,
  Card,
  ConfirmDialog,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  Meter,
  Modal,
  Rows,
  SectionTitle,
  Skeleton,
  selectClass,
  toast,
} from '../../ui'
import { useServer } from './ServerLayout'

// ---------------------------------------------------------------- networking

type Address = {
  id: string
  address: string
  prefix_len: number
  family: number
  is_primary: boolean
  gateway: string | null
  rdns: string | null
}

export function NetworkingSection() {
  const { detail, reload } = useServer()
  const [iface, setIface] = useState<{ mac: string | null; interfaces: string | null } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [rdnsFor, setRdnsFor] = useState<Address | null>(null)
  const [rdns, setRdns] = useState('')

  useEffect(() => {
    api
      .get<{ mac: string | null; interfaces: string | null }>(`/vms/${detail.vm.id}/network`)
      .then(setIface)
      .catch((e) => setError(e instanceof Error ? e.message : 'Could not read the interface'))
  }, [detail.vm.id])

  async function makePrimary(id: string) {
    setBusy(id)
    try {
      await api.post(`/vms/${detail.vm.id}/network/${id}/primary`)
      await reload()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not change the primary address')
    } finally {
      setBusy(null)
    }
  }

  async function saveRdns() {
    if (!rdnsFor) return
    setBusy(rdnsFor.id)
    setError(null)
    try {
      const r = await api.put<{ applied_upstream: boolean; note?: string }>(
        `/vms/${detail.vm.id}/network/${rdnsFor.id}`,
        { rdns },
      )
      toast(r.note ?? 'Reverse DNS saved', 'ok')
      setRdnsFor(null)
      await reload()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not save reverse DNS')
    } finally {
      setBusy(null)
    }
  }

  const v4 = detail.network.filter((n) => n.family === 4)
  const v6 = detail.network.filter((n) => n.family === 6)
  const guestIfaces = (detail.guest_network ?? []).filter((i) => i.addresses.length > 0)

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      <Card>
        <SectionTitle hint="assigned by your provider">Addresses</SectionTitle>
        {detail.network.length === 0 && guestIfaces.length === 0 ? (
          <EmptyState icon={<Network size={18} />} title="No addresses" body="Contact support to have an address assigned." />
        ) : (
          <div className="divide-y divide-line">
            {[...v4, ...v6].map((ip) => (
              <div key={ip.id} className="flex flex-wrap items-center gap-2 py-2.5">
                <span className="font-mono text-[12.5px] text-ink">
                  {ip.address}/{ip.prefix_len}
                </span>
                <Badge tone="neutral">IPv{ip.family}</Badge>
                {ip.is_primary && <Badge tone="accent">primary</Badge>}
                <span className="text-[11.5px] text-dim">gw {ip.gateway ?? '—'}</span>
                <span className="font-mono text-[11px] text-dim">rdns {ip.rdns ?? '—'}</span>
                <div className="ml-auto flex gap-1">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setRdnsFor(ip)
                      setRdns(ip.rdns ?? '')
                    }}
                  >
                    rDNS
                  </Button>
                  {!ip.is_primary && (
                    <Button size="sm" variant="ghost" loading={busy === ip.id} onClick={() => void makePrimary(ip.id)}>
                      Make primary
                    </Button>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      {guestIfaces.length > 0 && (
        <Card>
          <SectionTitle hint="live from the QEMU guest agent">Guest-reported addresses</SectionTitle>
          <div className="divide-y divide-line">
            {guestIfaces.map((iface) => (
              <div key={iface.name} className="flex flex-wrap items-center gap-2 py-2.5">
                <span className="text-[12.5px] font-medium text-ink">{iface.name}</span>
                {iface.mac && (
                  <span className="font-mono text-[11px] text-dim">{iface.mac}</span>
                )}
                <span className="ml-auto flex flex-wrap gap-1.5">
                  {iface.addresses.map((a) => (
                    <span
                      key={a.address}
                      className="inline-flex items-center gap-1.5 rounded-md border border-line bg-raised px-2 py-[2px] font-mono text-[12px] text-ink"
                    >
                      {a.address}
                      <Badge tone="neutral">IPv{a.family}</Badge>
                    </span>
                  ))}
                </span>
              </div>
            ))}
          </div>
          <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
            These are the addresses the operating system currently uses, read live from the guest
            agent on the node. Reverse DNS and primary-address management apply to addresses
            assigned above.
          </p>
        </Card>
      )}

      <Card>
        <SectionTitle>Interface</SectionTitle>
        <Rows
          items={[
            { label: 'MAC address', value: iface?.mac ?? '—', mono: true },
            {
              label: 'Model',
              value: iface?.interfaces?.split(',')[0]?.split('=')[0] ?? 'virtio',
            },
            { label: 'Bridge', value: 'provider-managed', mono: false },
          ]}
        />
        <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
          Bridges, VLAN tags and MAC addresses belong to the host network and cannot be changed from a
          customer account. Need another address? Open a request under{' '}
          <span className="text-muted">Support</span>.
        </p>
      </Card>

      <Modal open={rdnsFor !== null} onClose={() => setRdnsFor(null)} title="Reverse DNS">
        <div className="space-y-3">
          <Field label="Hostname" hint="for example web01.example.com">
            <Input value={rdns} onChange={(e) => setRdns(e.target.value)} className="font-mono" />
          </Field>
          <p className="text-[11.5px] leading-relaxed text-dim">
            The panel records the request. The record itself is published by the DNS provider and appears
            here once applied.
          </p>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setRdnsFor(null)}>
              Cancel
            </Button>
            <Button variant="primary" loading={busy === rdnsFor?.id} onClick={() => void saveRdns()}>
              Save
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}

// ---------------------------------------------------------------- firewall

type Rule = {
  id: string
  direction: string
  action: string
  proto: string
  source: string | null
  dest: string | null
  dport: string | null
  comment: string | null
  pve_pos: number | null
}

export function FirewallSection() {
  const { detail } = useServer()
  const [rules, setRules] = useState<Rule[] | null>(null)
  const [options, setOptions] = useState<Record<string, unknown> | null>(null)
  const [optionsError, setOptionsError] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [deletingRule, setDeletingRule] = useState<Rule | null>(null)
  const [form, setForm] = useState({ direction: 'in', action: 'ACCEPT', proto: 'tcp', source: '', dport: '', comment: '' })

  // This list applies to this guest only.
  const [allow, setAllow] = useState<Array<{ id: string; cidr: string; note: string | null }>>([])
  const [allowIp, setAllowIp] = useState('')
  const [allowNote, setAllowNote] = useState('')
  const [allowBusy, setAllowBusy] = useState(false)

  const loadAllow = useCallback(async () => {
    try {
      const r = await api.get<{ entries: Array<{ id: string; cidr: string; note: string | null }> }>(
        `/vms/${detail.vm.id}/allowlist`,
      )
      setAllow(r.entries)
    } catch {
      setAllow([])
    }
  }, [detail.vm.id])

  useEffect(() => {
    void loadAllow()
  }, [loadAllow])

  async function addAllow() {
    setAllowBusy(true)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/allowlist`, {
        cidr: allowIp.trim(),
        note: allowNote.trim() || null,
      })
      toast('Guest allowlist updated', 'ok')
      setAllowIp('')
      setAllowNote('')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not update the guest allowlist')
    } finally {
      await loadAllow()
      setAllowBusy(false)
    }
  }

  async function removeAllow(entryId: string) {
    setAllowBusy(true)
    setError(null)
    try {
      await api.del(`/vms/${detail.vm.id}/allowlist/${entryId}`)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not remove that entry')
    } finally {
      await loadAllow()
      setAllowBusy(false)
    }
  }

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ rules: Rule[]; options: Record<string, unknown> | null; options_error: string | null }>(
        `/vms/${detail.vm.id}/firewall`,
      )
      setRules(r.rules)
      setOptions(r.options)
      setOptionsError(r.options_error)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load firewall rules')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  const enabled = options ? String(options.enable ?? '0') === '1' : false

  async function toggle(enable: boolean) {
    setBusy('options')
    setError(null)
    try {
      await api.put(`/vms/${detail.vm.id}/firewall/options`, { enable, policy_in: 'DROP', policy_out: 'ACCEPT' })
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not change the firewall state')
    } finally {
      setBusy(null)
    }
  }

  async function add() {
    setBusy('add')
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/firewall/rules`, {
        direction: form.direction,
        action: form.action,
        proto: form.proto,
        source: form.source || null,
        dport: form.dport || null,
        comment: form.comment || null,
      })
      toast('Rule added', 'ok')
      setAdding(false)
      setForm({ direction: 'in', action: 'ACCEPT', proto: 'tcp', source: '', dport: '', comment: '' })
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The node rejected the rule')
    } finally {
      setBusy(null)
    }
  }

  async function remove(id: string) {
    setBusy(id)
    try {
      await api.del(`/vms/${detail.vm.id}/firewall/rules/${id}`)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not delete the rule')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      {optionsError && (
        <ErrorNote>
          The node did not return firewall options: {optionsError}. Rules can still be saved, but they will
          only take effect once the node's firewall is enabled by your provider.
        </ErrorNote>
      )}

      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="applied on the node">Firewall</SectionTitle>
          <div className="flex items-center gap-2">
            <Badge tone={enabled ? 'ok' : 'neutral'}>{enabled ? 'enabled' : 'disabled'}</Badge>
            <Button size="sm" variant="ghost" loading={busy === 'options'} onClick={() => void toggle(!enabled)}>
              {enabled ? 'Disable' : 'Enable'}
            </Button>
          </div>
        </div>
        <p className="text-[11.5px] leading-relaxed text-dim">
          The node firewall must also be enabled host-side for rules to filter traffic. Inbound policy
          defaults to DROP with your rules applied in order.
        </p>
      </Card>

      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle>Rules</SectionTitle>
          <Button size="sm" variant="primary" onClick={() => setAdding(true)}>
            <Plus size={13} /> Add rule
          </Button>
        </div>
        {!rules ? (
          <Skeleton className="h-16 w-full" />
        ) : rules.length === 0 ? (
          <EmptyState icon={<Lock size={18} />} title="No rules" body="Add a rule to allow or deny specific traffic." />
        ) : (
          <div className="divide-y divide-line">
            {rules.map((r) => (
              <div key={r.id} className="flex flex-wrap items-center gap-2 py-2.5">
                <Badge tone={r.action === 'ACCEPT' ? 'ok' : 'bad'}>{r.action}</Badge>
                <span className="text-[12px] text-muted">{r.direction === 'in' ? 'inbound' : 'outbound'}</span>
                <span className="font-mono text-[12px] text-ink">
                  {r.proto}
                  {r.dport ? `/${r.dport}` : ''}
                </span>
                {r.source && <span className="font-mono text-[11px] text-dim">from {r.source}</span>}
                {r.comment && <span className="text-[11px] text-dim">{r.comment}</span>}
                <Button
                  size="sm"
                  variant="ghost"
                  className="ml-auto text-bad hover:bg-bad/10 hover:text-bad"
                  loading={busy === r.id}
                  onClick={() => setDeletingRule(r)}
                  title="Delete rule"
                >
                  <Trash2 size={12} />
                </Button>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal open={adding} onClose={() => setAdding(false)} title="Add firewall rule">
        <div className="space-y-3">
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Direction">
              <select
                value={form.direction}
                onChange={(e) => setForm({ ...form, direction: e.target.value })}
                className={selectClass}
              >
                <option value="in">Inbound</option>
                <option value="out">Outbound</option>
              </select>
            </Field>
            <Field label="Action">
              <select
                value={form.action}
                onChange={(e) => setForm({ ...form, action: e.target.value })}
                className={selectClass}
              >
                <option value="ACCEPT">Allow</option>
                <option value="DROP">Drop</option>
                <option value="REJECT">Reject</option>
              </select>
            </Field>
            <Field label="Protocol">
              <select
                value={form.proto}
                onChange={(e) => setForm({ ...form, proto: e.target.value })}
                className={selectClass}
              >
                {['tcp', 'udp', 'icmp', 'icmpv6', 'any'].map((p) => (
                  <option key={p} value={p}>
                    {p}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Port(s)" hint="e.g. 22 or 8000:8100">
              <Input value={form.dport} onChange={(e) => setForm({ ...form, dport: e.target.value })} className="font-mono" />
            </Field>
            <Field label="Source" hint="IP or CIDR, empty = any">
              <Input value={form.source} onChange={(e) => setForm({ ...form, source: e.target.value })} className="font-mono" />
            </Field>
            <Field label="Note">
              <Input value={form.comment} onChange={(e) => setForm({ ...form, comment: e.target.value })} />
            </Field>
          </div>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setAdding(false)}>
              Cancel
            </Button>
            <Button variant="primary" loading={busy === 'add'} onClick={() => void add()}>
              Add rule
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={deletingRule !== null}
        onClose={() => setDeletingRule(null)}
        title="Delete firewall rule"
        confirmLabel="Delete rule"
        loading={busy === deletingRule?.id}
        onConfirm={() => {
          if (!deletingRule) return
          const id = deletingRule.id
          setDeletingRule(null) // close at once; the list refreshes when the call returns
          void remove(id)
        }}
        body={
          <p className="text-[13px] leading-relaxed text-muted">
            The rule allowing <span className="font-mono text-ink">{deletingRule?.proto}
            {deletingRule?.dport ? `/${deletingRule.dport}` : ''}</span> will stop being applied on
            the node. Traffic it currently permits or denies will fall back to the default policy.
          </p>
        }
      />
      <Card>
        <SectionTitle hint="This guest only">IP allowlist</SectionTitle>
        <p className="text-[12.5px] leading-relaxed text-muted">
          The guest agent sends this list to the server’s firewall and to fail2ban when installed.
          Network and hosting policies still apply.
        </p>

        <div className="mt-3 flex flex-col gap-2 sm:flex-row">
          <Input
            value={allowIp}
            aria-label="IP address or CIDR"
            onChange={(e) => setAllowIp(e.target.value)}
            placeholder="203.0.113.7 or 203.0.113.0/24"
            className="font-mono"
          />
          <Input
            value={allowNote}
            aria-label="Allowlist label"
            onChange={(e) => setAllowNote(e.target.value)}
            placeholder="label (optional)"
          />
          <Button
            variant="primary"
            loading={allowBusy}
            disabled={!allowIp.trim()}
            onClick={() => void addAllow()}
          >
            Add IP
          </Button>
        </div>

        {allow.length === 0 ? (
          <p className="mt-3 text-[12px] text-dim">No IPs on the allowlist yet.</p>
        ) : (
          <div className="mt-3 divide-y divide-line rounded-md border border-line">
            {allow.map((e) => (
              <div key={e.id} className="flex items-center justify-between gap-3 px-3 py-2">
                <span className="min-w-0">
                  <span className="block truncate font-mono text-[12.5px] text-ink">{e.cidr}</span>
                  {e.note && <span className="block truncate text-[11px] text-dim">{e.note}</span>}
                </span>
                <Button size="sm" variant="ghost" disabled={allowBusy} onClick={() => void removeAllow(e.id)}>
                  Remove
                </Button>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------- backups

type Backup = {
  id: string
  volid: string | null
  size_bytes: number | null
  status: string
  kind: string
  created_at: string
  error_message: string | null
}

export function BackupsSection() {
  const { detail } = useServer()
  const [rows, setRows] = useState<Backup[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [restoring, setRestoring] = useState<Backup | null>(null)
  const [deletingBackup, setDeletingBackup] = useState<Backup | null>(null)
  const [typed, setTyped] = useState('')

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ backups: Backup[] }>(`/vms/${detail.vm.id}/backups`)
      setRows(r.backups)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load backups')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function create() {
    setBusy('create')
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/backups`, {})
      toast('Backup queued', 'ok')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not start a backup')
    } finally {
      setBusy(null)
    }
  }

  async function restore(b: Backup) {
    setBusy(b.id)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/backups/${b.id}/restore`)
      toast('Restore queued', 'ok')
      setRestoring(null)
      setTyped('')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The node rejected the restore')
    } finally {
      setBusy(null)
    }
  }

  async function remove(b: Backup) {
    setBusy(b.id)
    try {
      await api.del(`/vms/${detail.vm.id}/backups/${b.id}`)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not delete the backup')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="stored on the node">Backups</SectionTitle>
          <Button size="sm" variant="primary" loading={busy === 'create'} onClick={() => void create()}>
            <Archive size={13} /> Back up now
          </Button>
        </div>
        {!rows ? (
          <Skeleton className="h-16 w-full" />
        ) : rows.length === 0 ? (
          <EmptyState icon={<Archive size={18} />} title="No backups" body="Create one before making risky changes." />
        ) : (
          <div className="divide-y divide-line">
            {rows.map((b) => (
              <div key={b.id} className="flex flex-wrap items-center gap-2 py-2.5">
                <Badge tone={b.status === 'ok' ? 'ok' : b.status === 'failed' ? 'bad' : 'neutral'}>{b.status}</Badge>
                <span className="text-[12px] text-muted">{b.kind}</span>
                <span className="font-mono text-[11px] text-dim">{new Date(b.created_at).toLocaleString()}</span>
                <span className="text-[11.5px] text-dim">{b.size_bytes ? `${(b.size_bytes / 1024 ** 3).toFixed(2)} GiB` : '—'}</span>
                <div className="ml-auto flex gap-1">
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={b.status !== 'ok'}
                    onClick={() => {
                      setRestoring(b)
                      setTyped('')
                    }}
                  >
                    Restore
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="text-bad hover:bg-bad/10 hover:text-bad"
                    loading={busy === b.id}
                    onClick={() => setDeletingBackup(b)}
                    title="Delete backup"
                  >
                    <Trash2 size={12} />
                  </Button>
                </div>
                {b.error_message && <p className="w-full font-mono text-[11px] text-bad/90">{b.error_message}</p>}
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal open={restoring !== null} onClose={() => setRestoring(null)} title="Restore backup">
        <div className="space-y-3">
          <p className="text-[12.5px] leading-relaxed text-muted">
            Restoring replaces the current disk contents with the backup. Type{' '}
            <span className="font-mono text-ink">{detail.vm.name}</span> to confirm.
          </p>
          <Field label="Server name">
            <Input value={typed} onChange={(e) => setTyped(e.target.value)} className="font-mono" />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setRestoring(null)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={typed !== detail.vm.name}
              loading={busy === restoring?.id}
              onClick={() => restoring && void restore(restoring)}
            >
              Restore
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={deletingBackup !== null}
        onClose={() => setDeletingBackup(null)}
        title="Delete backup"
        confirmLabel="Delete backup"
        loading={busy === deletingBackup?.id}
        onConfirm={() => {
          if (!deletingBackup) return
          const target = deletingBackup
          setDeletingBackup(null)
          void remove(target)
        }}
        body={
          <p className="text-[13px] leading-relaxed text-muted">
            This permanently removes the backup from node storage. It cannot be undone; existing
            snapshots are not affected.
          </p>
        }
      />
    </div>
  )
}

// ---------------------------------------------------------------- snapshots

type Snapshot = { name: string; description: string | null; snaptime: number | null }

export function SnapshotsSection() {
  const { detail } = useServer()
  const [rows, setRows] = useState<Snapshot[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [creating, setCreating] = useState(false)
  const [name, setName] = useState('')
  const [desc, setDesc] = useState('')
  const [rollback, setRollback] = useState<Snapshot | null>(null)
  const [deletingSnapshot, setDeletingSnapshot] = useState<Snapshot | null>(null)
  const [typed, setTyped] = useState('')

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ snapshots: Snapshot[] }>(`/vms/${detail.vm.id}/snapshots`)
      setRows(r.snapshots.filter((s) => !s.name.startsWith('current')))
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load snapshots')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function create() {
    setBusy('create')
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/snapshots`, { name: name.trim(), description: desc.trim() || null })
      toast('Snapshot queued', 'ok')
      setCreating(false)
      setName('')
      setDesc('')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The node rejected the snapshot')
    } finally {
      setBusy(null)
    }
  }

  async function rollbackTo(s: Snapshot) {
    setBusy(s.name)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/snapshots/${encodeURIComponent(s.name)}/rollback`)
      toast('Rollback queued', 'ok')
      setRollback(null)
      setTyped('')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The node rejected the rollback')
    } finally {
      setBusy(null)
    }
  }

  async function remove(s: Snapshot) {
    setBusy(s.name)
    try {
      await api.del(`/vms/${detail.vm.id}/snapshots/${encodeURIComponent(s.name)}`)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not delete the snapshot')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="point-in-time disk state">Snapshots</SectionTitle>
          <Button size="sm" variant="primary" onClick={() => setCreating(true)}>
            <Camera size={13} /> Take snapshot
          </Button>
        </div>
        {!rows ? (
          <Skeleton className="h-16 w-full" />
        ) : rows.length === 0 ? (
          <EmptyState icon={<Camera size={18} />} title="No snapshots" body="Take one before an upgrade so you can roll back." />
        ) : (
          <div className="divide-y divide-line">
            {rows.map((s) => (
              <div key={s.name} className="flex flex-wrap items-center gap-2 py-2.5">
                <span className="font-mono text-[12.5px] text-ink">{s.name}</span>
                {s.description && <span className="text-[11.5px] text-dim">{s.description}</span>}
                <span className="text-[11px] text-dim">
                  {s.snaptime ? new Date(s.snaptime * 1000).toLocaleString() : '—'}
                </span>
                <div className="ml-auto flex gap-1">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      setRollback(s)
                      setTyped('')
                    }}
                  >
                    Roll back
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="text-bad hover:bg-bad/10 hover:text-bad"
                    loading={busy === s.name}
                    onClick={() => setDeletingSnapshot(s)}
                    title="Delete snapshot"
                  >
                    <Trash2 size={12} />
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal open={creating} onClose={() => setCreating(false)} title="Take snapshot">
        <div className="space-y-3">
          <Field label="Name" hint="letters, digits and dashes">
            <Input value={name} onChange={(e) => setName(e.target.value)} className="font-mono" placeholder="before-upgrade" />
          </Field>
          <Field label="Description" hint="optional">
            <Input value={desc} onChange={(e) => setDesc(e.target.value)} />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setCreating(false)}>
              Cancel
            </Button>
            <Button variant="primary" loading={busy === 'create'} disabled={!name.trim()} onClick={() => void create()}>
              Create
            </Button>
          </div>
        </div>
      </Modal>

      <Modal open={rollback !== null} onClose={() => setRollback(null)} title="Roll back snapshot">
        <div className="space-y-3">
          <p className="text-[12.5px] leading-relaxed text-muted">
            Rolling back to <span className="font-mono text-ink">{rollback?.name}</span> discards everything
            written since it was taken. Type the server name to confirm.
          </p>
          <Field label="Server name">
            <Input value={typed} onChange={(e) => setTyped(e.target.value)} className="font-mono" />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setRollback(null)}>
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={typed !== detail.vm.name}
              loading={busy === rollback?.name}
              onClick={() => rollback && void rollbackTo(rollback)}
            >
              Roll back
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={deletingSnapshot !== null}
        onClose={() => setDeletingSnapshot(null)}
        title="Delete snapshot"
        confirmLabel="Delete snapshot"
        loading={busy === deletingSnapshot?.name}
        onConfirm={() => {
          if (!deletingSnapshot) return
          const target = deletingSnapshot
          setDeletingSnapshot(null)
          void remove(target)
        }}
        body={
          <p className="text-[13px] leading-relaxed text-muted">
            <span className="font-mono text-ink">{deletingSnapshot?.name}</span> will be removed from
            the node. This cannot be undone.
          </p>
        }
      />
    </div>
  )
}

// ---------------------------------------------------------------- schedules

type Schedule = {
  id: string
  kind: string
  time_of_day: string | null
  weekday: number | null
  timezone: string
  enabled: boolean
  last_run_at: string | null
  last_status: string | null
}

const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']

export function SchedulesSection() {
  const { detail } = useServer()
  const [rows, setRows] = useState<Schedule[] | null>(null)
  const [execution, setExecution] = useState({power: false, backup: false})
  const canRun = (kind: string) => kind === 'backup' ? execution.backup : execution.power
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [deletingSchedule, setDeletingSchedule] = useState<Schedule | null>(null)
  const [form, setForm] = useState({ kind: 'reboot', time_of_day: '03:00', weekday: '' })

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ schedules: Schedule[]; execution?: typeof execution }>(`/vms/${detail.vm.id}/schedules`)
      setRows(r.schedules)
      setExecution(r.execution ?? {power: false, backup: false})
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load schedules')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function create() {
    setBusy('create')
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/schedules`, {
        kind: form.kind,
        time_of_day: form.time_of_day,
        weekday: form.weekday === '' ? null : Number(form.weekday),
        timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
      })
      toast(canRun(form.kind) ? 'Schedule created' : 'Schedule saved. Automatic execution is off.', 'ok')
      setAdding(false)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not create the schedule')
    } finally {
      setBusy(null)
    }
  }

  async function toggle(s: Schedule) {
    setBusy(s.id)
    try {
      await api.put(`/vms/${detail.vm.id}/schedules/${s.id}`, { enabled: !s.enabled })
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not change the schedule')
    } finally {
      setBusy(null)
    }
  }

  async function remove(s: Schedule) {
    setBusy(s.id)
    try {
      await api.del(`/vms/${detail.vm.id}/schedules/${s.id}`)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not delete the schedule')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="times use the selected time zone">Schedules</SectionTitle>
          <Button size="sm" variant="primary" onClick={() => setAdding(true)}>
            <Plus size={13} /> New schedule
          </Button>
        </div>
        {rows && (!execution.power || !execution.backup) && (
          <p className="my-3 text-sm text-muted" role="status">
            Automatic {execution.power ? 'backups are' : execution.backup ? 'power actions are' : 'execution is'} off on this deployment.
            {' '}You can still save schedules for later.
          </p>
        )}
        {!rows ? (
          <Skeleton className="h-16 w-full" />
        ) : rows.length === 0 ? (
          <EmptyState icon={<Timer size={18} />} title="No schedules" body="Automate a nightly reboot or a weekly backup." />
        ) : (
          <div className="divide-y divide-line">
            {rows.map((s) => (
              <div key={s.id} className="flex flex-wrap items-center gap-2 py-2.5">
                <Badge tone={s.enabled && canRun(s.kind) ? 'ok' : 'neutral'}>{!s.enabled ? 'paused' : canRun(s.kind) ? 'on' : 'saved'}</Badge>
                <span className="text-[12.5px] text-ink">{s.kind}</span>
                <span className="font-mono text-[11.5px] text-muted">
                  {s.weekday !== null ? `${DAYS[s.weekday]} ` : 'daily '}
                  {s.time_of_day ?? '—'}
                </span>
                <span className="text-[11px] text-dim">{s.timezone}</span>
                {s.last_run_at && (
                  <span className="text-[11px] text-dim">
                    last {new Date(s.last_run_at).toLocaleDateString()} · {s.last_status ?? '—'}
                  </span>
                )}
                <div className="ml-auto flex gap-1">
                  <Button size="sm" variant="ghost" loading={busy === s.id} onClick={() => void toggle(s)}>
                    {s.enabled ? 'Pause' : 'Enable'}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="text-bad hover:bg-bad/10 hover:text-bad"
                    loading={busy === s.id}
                    onClick={() => setDeletingSchedule(s)}
                    title="Delete schedule"
                  >
                    <Trash2 size={12} />
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal open={adding} onClose={() => setAdding(false)} title="New schedule">
        <div className="space-y-3">
          <Field label="Action">
            <select
              value={form.kind}
              onChange={(e) => setForm({ ...form, kind: e.target.value })}
              className={selectClass}
            >
              <option value="reboot">Reboot</option>
              <option value="shutdown">Shutdown</option>
              <option value="start">Start</option>
              <option value="backup">Backup</option>
            </select>
          </Field>
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="Time" hint="HH:MM, local to you">
              <Input type="time" required value={form.time_of_day} onChange={(e) => setForm({ ...form, time_of_day: e.target.value })} className="font-mono" />
            </Field>
            <Field label="Day" hint="empty = every day">
              <select
                value={form.weekday}
                onChange={(e) => setForm({ ...form, weekday: e.target.value })}
                className={selectClass}
              >
                <option value="">Every day</option>
                {DAYS.map((d, i) => (
                  <option key={d} value={i}>
                    {d}
                  </option>
                ))}
              </select>
            </Field>
          </div>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setAdding(false)}>
              Cancel
            </Button>
            <Button variant="primary" loading={busy === 'create'} onClick={() => void create()}>
              Create
            </Button>
          </div>
        </div>
      </Modal>

      <ConfirmDialog
        open={deletingSchedule !== null}
        onClose={() => setDeletingSchedule(null)}
        title="Delete schedule"
        confirmLabel="Delete schedule"
        loading={busy === deletingSchedule?.id}
        onConfirm={() => {
          if (!deletingSchedule) return
          const target = deletingSchedule
          setDeletingSchedule(null)
          void remove(target)
        }}
        body={
          <p className="text-[13px] leading-relaxed text-muted">
            The automated <span className="font-medium text-ink">{deletingSchedule?.kind}</span>{' '}
            schedule will stop running. Existing snapshots and backups it created are kept.
          </p>
        }
      />
    </div>
  )
}

// keep the original closing braces below harmless

export function UnusedMeter() {
  return <Meter value={0} />
}
