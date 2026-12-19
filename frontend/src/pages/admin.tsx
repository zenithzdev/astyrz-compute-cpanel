import { CheckCircle2, Disc3, Plus, RefreshCw, RefreshCcw, ShieldAlert, Users } from 'lucide-react'
import { TicketsTab } from './admin-tickets'
import { BillingTab } from './admin-billing'
import { IpamTab } from './admin-ipam'
import { AutomationTab } from './admin-automation'
import { useCallback, useEffect, useState } from 'react'
import { api, ApiFailure, fmt, type Plan } from '../lib/api'
import { useSession } from '../lib/session'
import { usePoll } from '../lib/poll'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  Meter,
  Modal,
  PageHeader,
  Rows,
  SectionTitle,
  Skeleton,
  Stat,
  Tabs,
  inputClass,
  selectClass,
  toast,
} from '../ui'

type NodeRow = {
  id: string
  name: string
  api_url: string
  status: string
  enabled: boolean
  tls_verify: boolean
  pve_version: string | null
  last_seen_at: string | null
  cpu_cores: number | null
  memory_bytes: number | null
}

type Overview = {
  nodes: Array<{
    node: NodeRow
    live: {
      cpu_fraction: number | null
      cores: number
      mem_used_bytes: number
      mem_total_bytes: number
      disk_used_bytes: number
      disk_total_bytes: number
      pveversion: string | null
    } | null
  }>
  capacity: { cores: number; mem_bytes: number; mem_used_bytes: number; disk_bytes: number; disk_used_bytes: number }
  vms: {
    total: number
    running: number
    unassigned: number
    allocated_cores: number
    allocated_mem_mib: number
    allocated_disk_gib: number
  }
  customers: number
}

type CustomerRow = {
  id: string
  email: string
  role: string
  status: string
  display_name: string | null
  plan_id: string | null
  totp_enabled: boolean
  email_verified: boolean
  last_login_at: string | null
  created_at: string
}

const TABS = [
  { id: 'overview', label: 'Overview' },
  { id: 'nodes', label: 'Nodes' },
  { id: 'customers', label: 'Customers' },
  { id: 'discovery', label: 'Discovery' },
  { id: 'plans', label: 'Plans' },
  { id: 'templates', label: 'OS images' },
  { id: 'network', label: 'Network' },
  { id: 'billing', label: 'Billing' },
  { id: 'automation', label: 'Automation' },
  { id: 'tickets', label: 'Tickets' },
  { id: 'audit', label: 'Audit' },
] as const

export function AdminPage() {
  const [tab, setTab] = useState<(typeof TABS)[number]['id']>('overview')
  const [error, setError] = useState<string | null>(null)

  return (
    <div className="space-y-5">
      <PageHeader
        title="Administration"
        subtitle="Nodes, customers, plans, network inventory and the audit trail for the whole control plane."
        badge={<Badge tone="accent">admin</Badge>}
      />

      {error && <ErrorNote>{error}</ErrorNote>}

      <Tabs tabs={TABS.map((t) => ({ id: t.id, label: t.label }))} active={tab} onChange={setTab} />

      {tab === 'overview' && <OverviewTab />}
      {tab === 'nodes' && <NodesTab onError={setError} />}
      {tab === 'customers' && <CustomersTab onError={setError} />}
      {tab === 'discovery' && <DiscoveryTab onError={setError} />}
      {tab === 'plans' && <PlansTab onError={setError} />}
      {tab === 'templates' && <TemplatesTab onError={setError} />}
      {tab === 'network' && <IpamTab />}
      {tab === 'billing' && <BillingTab />}
      {tab === 'automation' && <AutomationTab />}
      {tab === 'tickets' && <TicketsTab />}
      {tab === 'audit' && <AuditTab />}
    </div>
  )
}

function OverviewTab() {
  const [data, setData] = useState<Overview | null>(null)
  const [error, setError] = useState<string | null>(null)

  usePoll(async signal => {
    try {
      const next = await api.get<Overview>('/admin/overview', signal)
      if (signal.aborted) return
      setData(next)
      setError(null)
    } catch (e) {
      if (!signal.aborted) setError(e instanceof Error ? e.message : 'Failed')
    }
  }, 15000, true, 'overview')

  if (error) return <ErrorNote>{error}</ErrorNote>
  if (!data) return <Skeleton className="h-40" />

  const memPct = data.capacity.mem_bytes ? (data.capacity.mem_used_bytes / data.capacity.mem_bytes) * 100 : 0
  const diskPct = data.capacity.disk_bytes
    ? (data.capacity.disk_used_bytes / data.capacity.disk_bytes) * 100
    : 0
  const overcommit = data.capacity.mem_bytes
    ? (data.vms.allocated_mem_mib * 1024 * 1024) / data.capacity.mem_bytes
    : 0

  // Only surface conditions that carry a real consequence for an operator.
  const attention: Array<{ level: 'warn' | 'bad'; text: string }> = []
  if (data.vms.unassigned > 0) {
    attention.push({
      level: 'warn',
      text: `${data.vms.unassigned} VM${data.vms.unassigned === 1 ? '' : 's'} not assigned to any customer — import or assign them from Discovery.`,
    })
  }
  for (const { node } of data.nodes) {
    if (node.status !== 'online') {
      attention.push({
        level: 'bad',
        text: `Node ${node.name} is ${node.status} — provisioning and power actions will fail against it.`,
      })
    }
  }
  if (overcommit > 2) {
    attention.push({
      level: 'warn',
      text: `RAM is ${overcommit.toFixed(1)}x overcommitted: ${fmt.mib(data.vms.allocated_mem_mib)} sold against ${fmt.bytes(data.capacity.mem_bytes)} installed.`,
    })
  }

  return (
    <div className="space-y-5">
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat label="Nodes" value={data.nodes.length} sub={`${data.capacity.cores} physical cores`} />
        <Stat label="VMs" value={data.vms.total} sub={`${data.vms.running} running · ${data.vms.unassigned} unassigned`} />
        <Stat
          label="Customers"
          value={data.customers}
          sub={
            data.vms.unassigned
              ? `${data.vms.unassigned} VM${data.vms.unassigned === 1 ? '' : 's'} unassigned`
              : 'every VM has an owner'
          }
        />
        <Stat
          label="RAM overcommit"
          value={`${overcommit.toFixed(1)}×`}
          tone={overcommit > 2 ? "accent" : "default"}
          sub={`${fmt.bytes(data.vms.allocated_mem_mib * 1024 * 1024)} allocated`}
        />
      </div>

      <Card>
        <SectionTitle hint="host capacity vs allocation">Capacity</SectionTitle>
        <div className="space-y-4">
          <div>
            <div className="flex justify-between text-[13px]">
              <span className="text-muted">Host RAM used</span>
              <span className="font-mono text-ink">
                {fmt.bytes(data.capacity.mem_used_bytes)} / {fmt.bytes(data.capacity.mem_bytes)}
              </span>
            </div>
            <div className="mt-1.5">
              <Meter value={memPct} tone={memPct > 90 ? 'bad' : memPct > 75 ? 'warn' : 'ok'} />
            </div>
          </div>
          <div>
            <div className="flex justify-between text-[13px]">
              <span className="text-muted">Host disk used</span>
              <span className="font-mono text-ink">
                {fmt.bytes(data.capacity.disk_used_bytes)} / {fmt.bytes(data.capacity.disk_bytes)}
              </span>
            </div>
            <div className="mt-1.5">
              <Meter
                value={diskPct}
                tone={diskPct > 90 ? 'bad' : diskPct > 75 ? 'warn' : 'ok'}
              />
            </div>
          </div>
          <div className="grid grid-cols-3 gap-3 border-t border-line pt-3 text-[12.5px]">
            <div>
              <div className="text-dim">Allocated cores</div>
              <div className="font-mono text-ink">{data.vms.allocated_cores}</div>
            </div>
            <div>
              <div className="text-dim">Allocated RAM</div>
              <div className="font-mono text-ink">{fmt.mib(data.vms.allocated_mem_mib)}</div>
            </div>
            <div>
              <div className="text-dim">Allocated disk</div>
              <div className="font-mono text-ink">{data.vms.allocated_disk_gib} GiB</div>
            </div>
          </div>
        </div>
      </Card>

      <div
        className={`grid gap-3 ${
          data.nodes.length + (attention.length ? 1 : 0) > 1 ? 'md:grid-cols-2' : ''
        }`}
      >
        {data.nodes.map(({ node, live }) => (
          <Card key={node.id}>
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="flex items-center gap-2 text-[14px] font-medium text-ink">
                  {node.name}
                  <Badge tone={node.status === 'online' ? 'ok' : 'bad'}>{node.status}</Badge>
                </div>
                <div className="mt-0.5 truncate font-mono text-[13px] text-dim">{node.api_url}</div>
              </div>
              <span className="shrink-0 text-[13px] text-dim">{live?.pveversion ?? node.pve_version ?? '—'}</span>
            </div>
            {live ? (
              <div className="mt-3 grid grid-cols-2 gap-2 text-[12.5px]">
                <div>
                  <div className="text-dim">CPU</div>
                  <div className="font-mono text-ink">{fmt.pct(live.cpu_fraction)}</div>
                </div>
                <div>
                  <div className="text-dim">RAM</div>
                  <div className="font-mono text-ink">
                    {fmt.bytes(live.mem_used_bytes)} / {fmt.bytes(live.mem_total_bytes)}
                  </div>
                </div>
              </div>
            ) : (
              <p className="mt-3 text-[12.5px] text-bad">No live data — check credentials.</p>
            )}
          </Card>
        ))}

        {attention.length > 0 && (
          <Card>
            <SectionTitle hint="things an operator should look at">Attention</SectionTitle>
            <ul className="space-y-2.5">
              {attention.map((a) => (
                <li key={a.text} className="flex items-start gap-2.5 text-[13px] leading-relaxed">
                  <span
                    className={`mt-[6px] h-1.5 w-1.5 shrink-0 rounded-full ${
                      a.level === 'bad' ? 'bg-bad' : 'bg-warn'
                    }`}
                  />
                  <span className="text-muted">{a.text}</span>
                </li>
              ))}
            </ul>
          </Card>
        )}
      </div>
    </div>
  )
}

function NodesTab({ onError }: { onError: (s: string | null) => void }) {
  const [nodes, setNodes] = useState<NodeRow[] | null>(null)
  const [open, setOpen] = useState(false)
  const [form, setForm] = useState({ name: '', api_url: 'https://127.0.0.1:8006', token_id: '', token_secret: '', tls_verify: false })
  const [busy, setBusy] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const d = await api.get<{ nodes: NodeRow[] }>('/admin/nodes')
      setNodes(d.nodes)
    } catch (e) {
      onError(e instanceof Error ? e.message : 'Failed')
    }
  }, [onError])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[13.5px] font-medium text-ink">Proxmox nodes</div>
            <p className="mt-0.5 text-[12.5px] text-muted">
              Credentials are validated on save and encrypted at rest. They are never returned.
            </p>
          </div>
          <Button variant="primary" onClick={() => setOpen(true)}>
            <Plus size={14} /> Add node
          </Button>
        </div>
      </Card>

      <Card padded={false}>
        {!nodes ? (
          <div className="p-5"><Skeleton className="h-16" /></div>
        ) : nodes.length === 0 ? (
          <EmptyState title="No nodes" body="Add a Proxmox node to import VMs." />
        ) : (
          <div className="divide-y divide-line">
            {nodes.map((n) => (
              <div key={n.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                <div>
                  <div className="flex items-center gap-2 text-[13px] text-ink">
                    {n.name}
                    <Badge tone={n.status === 'online' ? 'ok' : 'bad'}>{n.status}</Badge>
                    {!n.enabled && <Badge tone="warn">disabled</Badge>}
                  </div>
                  <div className="font-mono text-[13px] text-dim">{n.api_url}</div>
                </div>
                <div className="flex gap-2">
                  <Button
                    size="sm"
                    loading={busy === `test-${n.id}`}
                    onClick={async () => {
                      setBusy(`test-${n.id}`)
                      onError(null)
                      try {
                        const r = await api.post<{ latency_ms: number; version: string }>(`/admin/nodes/${n.id}/test`)
                        onError(`OK: PVE ${r.version}, ${r.latency_ms} ms`)
                        void load()
                      } catch (e) {
                        onError(e instanceof Error ? e.message : 'Failed')
                      } finally {
                        setBusy(null)
                      }
                    }}
                  >
                    Test
                  </Button>
                  <Button
                    size="sm"
                    loading={busy === `sync-${n.id}`}
                    onClick={async () => {
                      setBusy(`sync-${n.id}`)
                      onError(null)
                      try {
                        const r = await api.post<{ imported: number; refreshed: number; guests_seen: number }>(
                          `/admin/nodes/${n.id}/sync`,
                        )
                        onError(`Synced: ${r.guests_seen} guests, ${r.imported} new, ${r.refreshed} refreshed`)
                        void load()
                      } catch (e) {
                        onError(e instanceof Error ? e.message : 'Failed')
                      } finally {
                        setBusy(null)
                      }
                    }}
                  >
                    <RefreshCw size={13} /> Sync
                  </Button>
                  <Button
                    size="sm"
                    loading={busy === `repair-${n.id}`}
                    onClick={async () => {
                      setBusy(`repair-${n.id}`)
                      onError(null)
                      try {
                        const r = await api.post<{
                          checked: number
                          repaired: Array<{ vmid: number; fixes: string[] }>
                          failed: Array<{ vmid: number; error: string }>
                        }>(`/admin/nodes/${n.id}/repair-guests`)
                        const fixed = r.repaired.length
                        onError(
                          fixed === 0
                            ? `All ${r.checked} servers are startable — nothing to repair.`
                            : `Repaired ${fixed} of ${r.checked}: ` +
                                r.repaired.map((x) => `#${x.vmid} ${x.fixes.join(', ')}`).join('; ') +
                                (r.failed.length ? ` · failed: ${r.failed.map((x) => '#' + x.vmid).join(', ')}` : ''),
                        )
                      } catch (e) {
                        onError(e instanceof Error ? e.message : 'Failed')
                      } finally {
                        setBusy(null)
                      }
                    }}
                    title="Fixes NUMA/memory-hotplug conflicts that stop servers from starting"
                  >
                    Repair starts
                  </Button>
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal
        open={open}
        onClose={() => setOpen(false)}
        title="Add Proxmox node"
        footer={
          <>
            <Button onClick={() => setOpen(false)}>Cancel</Button>
            <Button
              variant="primary"
              onClick={async () => {
                onError(null)
                try {
                  await api.post('/admin/nodes', form)
                  setOpen(false)
                  setForm({ ...form, name: '', token_id: '', token_secret: '' })
                  void load()
                } catch (e) {
                  onError(e instanceof Error ? e.message : 'Failed')
                }
              }}
            >
              Validate and save
            </Button>
          </>
        }
      >
        <div className="space-y-3">
          <Field label="Node name">
            <Input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} placeholder="pve1" />
          </Field>
          <Field label="API URL" hint="https://host:8006">
            <Input value={form.api_url} onChange={(e) => setForm({ ...form, api_url: e.target.value })} />
          </Field>
          <Field label="Token ID" hint="user@realm!tokenname">
            <Input value={form.token_id} onChange={(e) => setForm({ ...form, token_id: e.target.value })} />
          </Field>
          <Field label="Token secret">
            <Input type="password" value={form.token_secret} onChange={(e) => setForm({ ...form, token_secret: e.target.value })} />
          </Field>
          <label className="flex items-center gap-2 text-[13px] text-muted">
            <input
              type="checkbox"
              checked={!form.tls_verify}
              onChange={(e) => setForm({ ...form, tls_verify: !e.target.checked })}
            />
            Accept a self-signed certificate
          </label>
        </div>
      </Modal>
    </div>
  )
}

function CustomersTab({ onError }: { onError: (s: string | null) => void }) {
  const [rows, setRows] = useState<CustomerRow[] | null>(null)
  const [plans, setPlans] = useState<Plan[]>([])
  const [open, setOpen] = useState(false)
  const [form, setForm] = useState({ email: '', display_name: '', plan_id: '' })
  const [created, setCreated] = useState<string | null>(null)
  const [revealed, setRevealed] = useState<{ email: string; password: string } | null>(null)

  const load = useCallback(async () => {
    try {
      const [c, p] = await Promise.all([
        api.get<{ customers: CustomerRow[] }>('/admin/customers'),
        api.get<{ plans: Plan[] }>('/admin/plans'),
      ])
      setRows(c.customers)
      setPlans(p.plans)
    } catch (e) {
      onError(e instanceof Error ? e.message : 'Failed')
    }
  }, [onError])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[13.5px] font-medium text-ink">Customers</div>
            <p className="mt-0.5 text-[12.5px] text-muted">Suspend, reset passwords and assign plans.</p>
          </div>
          <Button variant="primary" onClick={() => setOpen(true)}>
            <Users size={14} /> New customer
          </Button>
        </div>
      </Card>

      <Card padded={false}>
        {!rows ? (
          <div className="p-5"><Skeleton className="h-20" /></div>
        ) : rows.length === 0 ? (
          <EmptyState title="No customers" />
        ) : (
          <div className="divide-y divide-line">
            {rows.map((c) => (
              <div key={c.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                <div>
                  <div className="flex items-center gap-2 text-[13px] text-ink">
                    {c.email}
                    <Badge tone={c.status === 'active' ? 'ok' : c.status === 'banned' ? 'bad' : 'warn'}>{c.status}</Badge>
                    {c.role === 'admin' && <Badge tone="accent">admin</Badge>}
                    {c.totp_enabled && <Badge tone="neutral">2FA</Badge>}
                  </div>
                  <div className="text-[13px] text-dim">
                    {c.display_name ?? '—'} · last seen {fmt.ago(c.last_login_at)}
                  </div>
                </div>
                <div className="flex gap-2">
                  <select
                    className={selectClass}
                    value={c.plan_id ?? ''}
                    onChange={async (e) => {
                      try {
                        await api.put(`/admin/customers/${c.id}/plan`, { plan_id: e.target.value || null })
                        void load()
                      } catch (err) {
                        onError(err instanceof Error ? err.message : 'Failed')
                      }
                    }}
                  >
                    <option value="">no plan</option>
                    {plans.map((p) => (
                      <option key={p.id} value={p.id}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                  <Button
                    size="sm"
                    onClick={async () => {
                      try {
                        await api.post(`/admin/customers/${c.id}/status`, {
                          status: c.status === 'active' ? 'suspended' : 'active',
                        })
                        void load()
                      } catch (err) {
                        onError(err instanceof Error ? err.message : 'Failed')
                      }
                    }}
                  >
                    {c.status === 'active' ? 'Suspend' : 'Activate'}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={async () => {
                      try {
                        const r = await api.post<{ password: string | null }>(`/admin/customers/${c.id}/password`, {})
                        if (r.password) {
                          setRevealed({ email: c.email, password: r.password })
                          setOpen(true)
                          setCreated(r.password)
                        }
                      } catch (err) {
                        onError(err instanceof Error ? err.message : 'Failed')
                      }
                    }}
                  >
                    Reset password
                  </Button>
                </div>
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
          setRevealed(null)
        }}
        title={revealed ? 'Password reset' : created ? 'Customer created' : 'New customer'}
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
                    const r = await api.post<{ password: string | null }>('/admin/customers', {
                      email: form.email,
                      display_name: form.display_name || undefined,
                      plan_id: form.plan_id || null,
                    })
                    setCreated(r.password)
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
            <p>
              {revealed
                ? `New password for ${revealed.email}. It is not stored in plaintext — copy it now.`
                : 'A generated password was created. Copy it now — it is not stored in plaintext.'}
            </p>
            <div className="break-all rounded-lg border border-line bg-raised p-3 font-mono text-[12.5px] text-ink">
              {created}
            </div>
          </div>
        ) : (
          <div className="space-y-3">
            <Field label="Email">
              <Input value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} />
            </Field>
            <Field label="Display name">
              <Input value={form.display_name} onChange={(e) => setForm({ ...form, display_name: e.target.value })} />
            </Field>
            <Field label="Plan">
              <select
                className={inputClass}
                value={form.plan_id}
                onChange={(e) => setForm({ ...form, plan_id: e.target.value })}
              >
                <option value="">no plan</option>
                {plans.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            </Field>
          </div>
        )}
      </Modal>
    </div>
  )
}

function DiscoveryTab({ onError }: { onError: (s: string | null) => void }) {
  type Guest = {
    node_id: string
    node: string
    vmid: number
    name: string | null
    status: string
    vcpus: number
    memory_mib: number
    imported: boolean
    customer_id: string | null
  }
  const [guests, setGuests] = useState<Guest[] | null>(null)
  const [customers, setCustomers] = useState<CustomerRow[]>([])
  const [assign, setAssign] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState(false)

  const load = useCallback(async () => {
    try {
      const [d, c] = await Promise.all([
        api.get<{ guests: Guest[] }>('/admin/discovery'),
        api.get<{ customers: CustomerRow[] }>('/admin/customers'),
      ])
      setGuests(d.guests)
      setCustomers(c.customers)
    } catch (e) {
      onError(e instanceof Error ? e.message : 'Failed')
    }
  }, [onError])

  useEffect(() => {
    void load()
  }, [load])

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[13.5px] font-medium text-ink">Live Proxmox discovery</div>
            <p className="mt-0.5 text-[12.5px] text-muted">
              Read-only: lists every guest on every enabled node and lets you map it to a customer.
              Existing VMIDs, disks and networking are preserved.
            </p>
          </div>
          <Button onClick={() => void load()} loading={busy}>
            <RefreshCw size={13} /> Refresh
          </Button>
        </div>
      </Card>

      <Card padded={false}>
        {!guests ? (
          <div className="p-5"><Skeleton className="h-24" /></div>
        ) : guests.length === 0 ? (
          <EmptyState title="Nothing found" body="Add a node first, or no guests exist." />
        ) : (
          <div className="divide-y divide-line">
            {guests.map((g) => {
              const key = `${g.node_id}:${g.vmid}`
              return (
                <div key={key} className="flex flex-wrap items-center justify-between gap-3 px-5 py-2.5">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2 text-[13px] text-ink">
                      <span className="font-mono text-[13px] text-dim">#{g.vmid}</span>
                      {g.name ?? 'unnamed'}
                      <Badge tone={g.status === 'running' ? 'ok' : 'neutral'}>{g.status}</Badge>
                      {g.imported && <Badge tone="accent">imported</Badge>}
                    </div>
                    <div className="text-[13px] text-dim">
                      {g.node} · {g.vcpus} vCPU · {fmt.mib(g.memory_mib)}
                    </div>
                  </div>
                  <div className="flex items-center gap-2">
                    <select
                      className={selectClass}
                      value={assign[key] ?? g.customer_id ?? ''}
                      onChange={(e) => setAssign({ ...assign, [key]: e.target.value })}
                    >
                      <option value="">unassigned</option>
                      {customers.map((c) => (
                        <option key={c.id} value={c.id}>
                          {c.email}
                        </option>
                      ))}
                    </select>
                    <Button
                      size="sm"
                      variant="primary"
                      loading={busy}
                      onClick={async () => {
                        setBusy(true)
                        onError(null)
                        try {
                          await api.post('/admin/import', {
                            items: [
                              {
                                node_id: g.node_id,
                                vmid: g.vmid,
                                customer_id: assign[key] || g.customer_id || null,
                              },
                            ],
                          })
                          await load()
                        } catch (e) {
                          onError(e instanceof Error ? e.message : 'Failed')
                        } finally {
                          setBusy(false)
                        }
                      }}
                    >
                      <CheckCircle2 size={13} /> {g.imported ? 'Update' : 'Import'}
                    </Button>
                  </div>
                </div>
              )
            })}
          </div>
        )}
      </Card>
    </div>
  )
}

function PlansTab({ onError }: { onError: (s: string | null) => void }) {
  const [plans, setPlans] = useState<Plan[] | null>(null)
  const [open, setOpen] = useState(false)
  const [form, setForm] = useState({
    slug: '',
    name: '',
    cpu_cores: '8',
    ram_mib: '16384',
    disk_gib: '200',
    max_vms: '3',
    snapshot_limit: '3',
    backup_limit: '5',
    bandwidth_mbps: '1000',
    price_cents: '0',
  })

  const load = useCallback(async () => {
    try {
      const d = await api.get<{ plans: Plan[] }>('/admin/plans')
      setPlans(d.plans)
    } catch (e) {
      onError(e instanceof Error ? e.message : 'Failed')
    }
  }, [onError])

  useEffect(() => {
    void load()
  }, [load])

  const num = (v: string) => (v.trim() === '' ? null : Number(v))

  return (
    <div className="space-y-4">
      <Card>
        <div className="flex items-center justify-between">
          <div>
            <div className="text-[13.5px] font-medium text-ink">Plans and quotas</div>
            <p className="mt-0.5 text-[12.5px] text-muted">
              Quotas are enforced by the API on every create and resize, not by the UI.
            </p>
          </div>
          <Button variant="primary" onClick={() => setOpen(true)}>
            <Plus size={14} /> New plan
          </Button>
        </div>
      </Card>

      <Card padded={false}>
        {!plans ? (
          <div className="p-5"><Skeleton className="h-16" /></div>
        ) : plans.length === 0 ? (
          <EmptyState title="No plans" body="Create one to start assigning quotas." />
        ) : (
          <div className="divide-y divide-line">
            {plans.map((p) => (
              <div key={p.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-3">
                <div>
                  <div className="flex items-center gap-2 text-[13px] text-ink">
                    {p.name}
                    <span className="font-mono text-[12px] text-dim">{p.slug}</span>
                    {!p.is_active && <Badge tone="warn">inactive</Badge>}
                  </div>
                  <div className="text-[13px] text-dim">
                    {p.cpu_cores ?? '∞'} vCPU · {p.ram_mib ? fmt.mib(p.ram_mib) : '∞'} ·{' '}
                    {p.disk_gib ?? '∞'} GiB · {p.max_vms ?? '∞'} VMs · {p.snapshot_limit ?? '∞'} snapshots
                  </div>
                </div>
                <div className="font-mono text-[12.5px] text-muted">
                  {(p.price_cents / 100).toFixed(2)} {p.currency}
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal
        open={open}
        onClose={() => setOpen(false)}
        title="New plan"
        width="max-w-lg"
        footer={
          <>
            <Button onClick={() => setOpen(false)}>Cancel</Button>
            <Button
              variant="primary"
              onClick={async () => {
                onError(null)
                try {
                  await api.post('/admin/plans', {
                    slug: form.slug,
                    name: form.name,
                    cpu_cores: num(form.cpu_cores),
                    ram_mib: num(form.ram_mib),
                    disk_gib: num(form.disk_gib),
                    max_vms: num(form.max_vms),
                    snapshot_limit: num(form.snapshot_limit),
                    backup_limit: num(form.backup_limit),
                    bandwidth_mbps: num(form.bandwidth_mbps),
                    price_cents: num(form.price_cents) ?? 0,
                  })
                  setOpen(false)
                  void load()
                } catch (e) {
                  onError(e instanceof Error ? e.message : 'Failed')
                }
              }}
            >
              Save plan
            </Button>
          </>
        }
      >
        <div className="grid grid-cols-2 gap-3">
          <Field label="Slug">
            <Input value={form.slug} onChange={(e) => setForm({ ...form, slug: e.target.value })} placeholder="vds-8" />
          </Field>
          <Field label="Name">
            <Input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} placeholder="VDS 8" />
          </Field>
          <Field label="vCPU">
            <Input value={form.cpu_cores} onChange={(e) => setForm({ ...form, cpu_cores: e.target.value })} />
          </Field>
          <Field label="RAM (MiB)">
            <Input value={form.ram_mib} onChange={(e) => setForm({ ...form, ram_mib: e.target.value })} />
          </Field>
          <Field label="Disk (GiB)">
            <Input value={form.disk_gib} onChange={(e) => setForm({ ...form, disk_gib: e.target.value })} />
          </Field>
          <Field label="Max VMs">
            <Input value={form.max_vms} onChange={(e) => setForm({ ...form, max_vms: e.target.value })} />
          </Field>
          <Field label="Snapshot limit">
            <Input value={form.snapshot_limit} onChange={(e) => setForm({ ...form, snapshot_limit: e.target.value })} />
          </Field>
          <Field label="Backup limit">
            <Input value={form.backup_limit} onChange={(e) => setForm({ ...form, backup_limit: e.target.value })} />
          </Field>
        </div>
      </Modal>
    </div>
  )
}

function AuditTab() {
  const [rows, setRows] = useState<
    | Array<{
        id: number
        actor_role: string | null
        action: string
        target_type: string | null
        target_id: string | null
        created_at: string
        ip: string | null
      }>
    | null
  >(null)

  useEffect(() => {
    api
      .get<{ audit: NonNullable<typeof rows> }>('/admin/audit?limit=100')
      .then((d) => setRows(d.audit))
      .catch(() => setRows([]))
  }, [])

  return (
    <Card padded={false}>
      {!rows ? (
        <div className="p-5"><Skeleton className="h-24" /></div>
      ) : rows.length === 0 ? (
        <EmptyState icon={<ShieldAlert size={18} />} title="No audit entries" />
      ) : (
        <div className="divide-y divide-line">
          {rows.map((a) => (
            <div
              key={a.id}
              className="flex flex-wrap items-center justify-between gap-2 px-5 py-2.5"
            >
              <div className="flex min-w-0 flex-wrap items-center gap-2">
                <span className="font-mono text-[12.5px] text-ink">{a.action}</span>
                <span className="text-[13px] text-dim">
                  {a.target_type ?? '—'} {a.target_id?.slice(0, 8) ?? ''}
                </span>
                {a.actor_role && <Badge tone="neutral">{a.actor_role}</Badge>}
              </div>
              <span className="shrink-0 text-[13px] text-dim">{fmt.date(a.created_at)}</span>
            </div>
          ))}
        </div>
      )}
    </Card>
  )
}

// ---------------------------------------------------------------- OS templates

type TemplateHealth = {
  id: string
  slug: string
  name: string
  family: string
  pve_vmid: number | null
  node_id: string | null
  requires_cloudinit: boolean
  min_disk_gib: number
  is_active: boolean
  os_type: 'linux' | 'windows' | 'bsd'
  arch: string
  version: string | null
  health: 'ready' | 'unprovisioned' | 'not_template' | 'missing' | 'locked'
  health_detail: string
}

/**
 * OS images are the prerequisite for reinstalls. Each row carries a live health state
 * probed from the node, so "ready" here means a reinstall would actually work right now.
 */
function TemplatesTab({ onError }: { onError: (s: string | null) => void }) {
  const [data, setData] = useState<{ templates: TemplateHealth[]; reinstall_enabled: boolean } | null>(
    null,
  )
  const [nodes, setNodes] = useState<Array<{ id: string; name: string; status: string }>>([])
  const [busy, setBusy] = useState(false)
  const [form, setForm] = useState({
    slug: '',
    name: '',
    family: 'Linux',
    pve_vmid: '',
    node_id: '',
    requires_cloudinit: true,
    min_disk_gib: '10',
    notes: 'ciuser: root',
    os_type: 'linux',
    arch: 'amd64',
    version: '',
  })

  const load = useCallback(() => {
    api
      .get<{ templates: TemplateHealth[]; reinstall_enabled: boolean }>('/admin/templates')
      .then((r) => {
        setData(r)
        onError(null)
      })
      .catch((e) => onError(e instanceof Error ? e.message : 'Could not load OS images'))
  }, [onError])

  useEffect(() => {
    load()
    api
      .get<{ nodes: Array<{ id: string; name: string; status: string }> }>('/admin/nodes')
      .then((r) => setNodes(r.nodes))
      .catch(() => setNodes([]))
  }, [load])

  async function register() {
    setBusy(true)
    onError(null)
    try {
      await api.post('/admin/templates', {
        slug: form.slug.trim(),
        name: form.name.trim(),
        family: form.family.trim() || 'Linux',
        pve_vmid: form.pve_vmid ? Number(form.pve_vmid) : null,
        node_id: form.node_id || null,
        requires_cloudinit: form.requires_cloudinit,
        min_disk_gib: Number(form.min_disk_gib) || 10,
        notes: form.notes.trim() || null,
        os_type: form.os_type,
        arch: form.arch,
        version: form.version.trim() || null,
      })
      toast('OS image registered', 'ok')
      load()
    } catch (e) {
      onError(
        e instanceof ApiFailure && Array.isArray(e.details) && e.details.length
          ? (e.details as Array<{ message: string }>).map((d) => d.message).join(' ')
          : e instanceof Error
            ? e.message
            : 'Could not register the image',
      )
    } finally {
      setBusy(false)
    }
  }

  const ready = (data?.templates ?? []).filter((t) => t.health === 'ready' && t.is_active).length

  return (
    <div className="space-y-4">
      {data && !data.reinstall_enabled && (
        <div className="rounded-lg border border-warn/30 bg-warn/5 px-4 py-3 text-[12.5px] leading-relaxed text-muted">
          <span className="font-medium text-ink">Reinstalls are switched off.</span> Set
          <code className="mx-1 rounded bg-raised px-1 py-px font-mono text-[11.5px]">
            ASTYRZ_ALLOW_REINSTALL=1
          </code>
          in the service environment and restart the API once at least one image is{' '}
          <span className="text-ok">ready</span>.
        </div>
      )}

      <Card padded={false}>
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line px-5 py-3">
          <SectionTitle hint={`${ready} ready`}>Operating system images</SectionTitle>
          <Button size="sm" onClick={load}>
            <RefreshCcw size={13} /> Re-check
          </Button>
        </div>
        {!data ? (
          <div className="space-y-2 p-5">
            <Skeleton className="h-6" />
            <Skeleton className="h-6" />
          </div>
        ) : data.templates.length === 0 ? (
          <EmptyState
            icon={<Disc3 size={18} />}
            title="No images registered"
            body="Prepare a template VM in Proxmox (cloud image + qemu-guest-agent + cloud-init drive), convert it to a template, then register it below."
          />
        ) : (
          <div className="divide-y divide-line">
            {data.templates.map((t) => (
              <div key={t.id} className="flex flex-wrap items-center gap-2 px-5 py-3">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-[13px] font-medium text-ink">{t.name}</span>
                    <span className="font-mono text-[11.5px] text-dim">{t.slug}</span>
                    <span className="rounded bg-raised px-1 py-px text-[10px] uppercase tracking-wide text-dim">
                      {t.os_type}
                      {t.version ? ` · ${t.version}` : ''}
                      {t.arch !== 'amd64' ? ` · ${t.arch}` : ''}
                    </span>
                    <Badge
                      tone={t.health === 'ready' ? 'ok' : t.health === 'locked' ? 'warn' : 'bad'}
                      dot
                    >
                      {t.health.replace('_', ' ')}
                    </Badge>
                    {!t.is_active && <Badge tone="neutral">inactive</Badge>}
                  </div>
                  <p className="mt-0.5 text-[11.5px] text-muted">{t.health_detail}</p>
                </div>
                {t.is_active && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => {
                      void api
                        .del(`/admin/templates/${t.slug}`)
                        .then(() => {
                          toast('Image deactivated', 'ok')
                          load()
                        })
                        .catch((e) =>
                          onError(e instanceof Error ? e.message : 'Could not deactivate'),
                        )
                    }}
                  >
                    Deactivate
                  </Button>
                )}
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card>
        <SectionTitle hint="verified against the node before saving">Register an image</SectionTitle>
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label="Slug" hint="e.g. debian-12">
            <Input
              value={form.slug}
              onChange={(e) => setForm({ ...form, slug: e.target.value })}
              placeholder="debian-12"
              className="font-mono"
            />
          </Field>
          <Field label="Display name">
            <Input
              value={form.name}
              onChange={(e) => setForm({ ...form, name: e.target.value })}
              placeholder="Debian 12 (Bookworm)"
            />
          </Field>
          <Field label="Family" hint="shown as the picker group, e.g. Ubuntu or Windows Server">
            <Input
              value={form.family}
              onChange={(e) => setForm({ ...form, family: e.target.value })}
            />
          </Field>
          <Field label="OS type" hint="linux uses cloud-init; Windows/BSD use the guest agent">
            <select
              value={form.os_type}
              onChange={(e) =>
                setForm({
                  ...form,
                  os_type: e.target.value,
                  requires_cloudinit: e.target.value === 'linux',
                })
              }
              className={selectClass}
            >
              <option value="linux">Linux</option>
              <option value="windows">Windows</option>
              <option value="bsd">BSD</option>
            </select>
          </Field>
          <Field label="Version" hint="e.g. 24.04 LTS, 2022 Datacenter">
            <Input
              value={form.version}
              onChange={(e) => setForm({ ...form, version: e.target.value })}
              className="font-mono"
            />
          </Field>
          <Field label="Architecture">
            <select
              value={form.arch}
              onChange={(e) => setForm({ ...form, arch: e.target.value })}
              className={selectClass}
            >
              <option value="amd64">amd64</option>
              <option value="arm64">arm64</option>
            </select>
          </Field>
          <Field label="Template VMID" hint="the Proxmox template, not a normal VM">
            <Input
              value={form.pve_vmid}
              onChange={(e) => setForm({ ...form, pve_vmid: e.target.value })}
              placeholder="9001"
              className="font-mono"
            />
          </Field>
          <Field label="Node">
            <select
              value={form.node_id}
              onChange={(e) => setForm({ ...form, node_id: e.target.value })}
              className={selectClass}
            >
              <option value="">Select a node…</option>
              {nodes.map((n) => (
                <option key={n.id} value={n.id}>
                  {n.name} ({n.status})
                </option>
              ))}
            </select>
          </Field>
          <Field label="Minimum disk (GiB)">
            <Input
              value={form.min_disk_gib}
              onChange={(e) => setForm({ ...form, min_disk_gib: e.target.value })}
              className="font-mono"
            />
          </Field>
          <Field label="Cloud-init" hint="Linux images only; Windows/BSD use the guest agent">
            <label className="flex h-[40px] items-center gap-2 text-[13px] text-ink">
              <input
                type="checkbox"
                disabled={form.os_type !== 'linux'}
                checked={form.requires_cloudinit}
                onChange={(e) => setForm({ ...form, requires_cloudinit: e.target.checked })}
              />
              Image uses cloud-init
            </label>
          </Field>
          <Field label="Operator notes" hint="ciuser: names the image's default user">
            <Input
              value={form.notes}
              onChange={(e) => setForm({ ...form, notes: e.target.value })}
              className="font-mono"
            />
          </Field>
        </div>
        <div className="mt-4 flex justify-end">
          <Button
            variant="primary"
            loading={busy}
            disabled={!form.slug || !form.name}
            onClick={() => void register()}
          >
            Verify and register
          </Button>
        </div>
      </Card>
    </div>
  )
}
