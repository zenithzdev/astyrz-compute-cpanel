import { useCallback, useEffect, useState } from 'react'
import { Check, Globe, Loader2, Network, Plus, X } from 'lucide-react'
import { api } from '../lib/api'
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
  SectionTitle,
  Skeleton,
  selectClass,
  Stat,
  toast,
} from '../ui'

type Pool = {
  id: string
  name: string
  cidr: string
  family: number
  gateway: string | null
  dns: string[]
  vlan: number | null
  is_public: boolean
  notes: string | null
  total: number
  free: number
  assigned: number
  reserved: number
  blocked: number
}

type Address = {
  id: string
  pool_id: string
  address: string
  prefix_len: number
  status: string
  vm_id: string | null
  vm_name: string | null
  customer_id: string | null
  customer_email: string | null
  rdns: string | null
  note: string | null
  assigned_at: string | null
}

type Request = {
  id: string
  customer_email: string | null
  server_id: string
  server_name: string | null
  count: number
  reason: string | null
  status: string
  note: string | null
  created_at: string
}

type Summary = {
  total: number
  free: number
  assigned: number
  reserved: number
  blocked: number
  pending_requests: number
}

const STATUS_TONE: Record<string, 'ok' | 'accent' | 'warn' | 'bad' | 'neutral'> = {
  free: 'ok',
  assigned: 'accent',
  reserved: 'warn',
  blocked: 'bad',
}

export function IpamTab() {
  const [pools, setPools] = useState<Pool[] | null>(null)
  const [summary, setSummary] = useState<Summary | null>(null)
  const [requests, setRequests] = useState<Request[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [openPool, setOpenPool] = useState<Pool | null>(null)
  const [creating, setCreating] = useState(false)

  const load = useCallback(async () => {
    setError(null)
    try {
      const [p, r] = await Promise.all([
        api.get<{ pools: Pool[]; summary: Summary }>('/admin/ipam/pools'),
        api.get<{ requests: Request[] }>('/admin/ipam/requests?status=pending'),
      ])
      setPools(p.pools)
      setSummary(p.summary)
      setRequests(r.requests)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load address pools')
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  if (openPool) {
    return (
      <PoolDetail
        pool={openPool}
        onBack={() => {
          setOpenPool(null)
          void load()
        }}
      />
    )
  }

  const utilisation = summary && summary.total > 0 ? (summary.assigned / summary.total) * 100 : 0

  return (
    <div className="space-y-5">
      {error && <ErrorNote>{error}</ErrorNote>}

      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat label="Addresses in pools" value={summary ? String(summary.total) : '—'} hint="IPv4 hosts and IPv6 blocks" />
        <Stat
          label="Utilisation"
          value={summary ? `${utilisation.toFixed(0)}%` : '—'}
          hint={summary ? `${summary.assigned} assigned` : undefined}
        />
        <Stat label="Free" value={summary ? String(summary.free) : '—'} hint="available to allocate" />
        <Stat
          label="Held"
          value={summary ? String(summary.reserved + summary.blocked) : '—'}
          hint={summary ? `${summary.reserved} reserved · ${summary.blocked} blocked` : undefined}
        />
      </div>

      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="every allocation is recorded">Pools</SectionTitle>
          <Button size="sm" variant="primary" onClick={() => setCreating(true)}>
            <Plus size={14} /> Add pool
          </Button>
        </div>

        {!pools ? (
          <div className="space-y-2">
            <Skeleton className="h-10 w-full" />
            <Skeleton className="h-10 w-full" />
          </div>
        ) : pools.length === 0 ? (
          <EmptyState
            icon={<Globe size={20} />}
            title="No address pools yet"
            body="Add the ranges you own, then assign addresses to servers."
          />
        ) : (
          <div className="divide-y divide-line">
            {pools.map((p) => {
              const used = p.total > 0 ? (p.assigned / p.total) * 100 : 0
              return (
                <button
                  key={p.id}
                  onClick={() => setOpenPool(p)}
                  className="flex w-full flex-wrap items-center gap-3 py-3 text-left transition-colors hover:bg-hover"
                >
                  <span className="w-[150px] shrink-0 truncate text-[13px] font-medium text-ink">{p.name}</span>
                  <span className="font-mono text-[12.5px] text-muted">{p.cidr}</span>
                  <Badge tone="neutral">IPv{p.family}</Badge>
                  <span className="ml-auto flex items-center gap-3 text-[12px] text-muted tnum">
                    <span>{p.free} free</span>
                    <span className="text-dim">/</span>
                    <span>{p.total}</span>
                  </span>
                  <div className="w-[110px] shrink-0">
                    <Meter value={used} />
                  </div>
                </button>
              )
            })}
          </div>
        )}
      </Card>

      <Card>
        <SectionTitle hint="granting allocates immediately">Pending IP requests</SectionTitle>
        {!requests ? (
          <Skeleton className="h-10 w-full" />
        ) : requests.length === 0 ? (
          <p className="py-3 text-[12.5px] text-muted">No requests waiting for review.</p>
        ) : (
          <div className="divide-y divide-line">
            {requests.map((r) => (
              <RequestRow key={r.id} request={r} poolList={pools ?? []} onDone={load} />
            ))}
          </div>
        )}
      </Card>

      <CreatePoolModal open={creating} onClose={() => setCreating(false)} onCreated={load} />
    </div>
  )
}

function RequestRow({
  request,
  poolList,
  onDone,
}: {
  request: Request
  poolList: Pool[]
  onDone: () => Promise<void>
}) {
  const [busy, setBusy] = useState<'approve' | 'reject' | null>(null)
  const [poolId, setPoolId] = useState(poolList.find((p) => p.free > 0)?.id ?? '')
  const [error, setError] = useState<string | null>(null)

  async function decide(status: 'approved' | 'rejected') {
    setBusy(status === 'approved' ? 'approve' : 'reject')
    setError(null)
    try {
      await api.post(`/admin/ipam/requests/${request.id}/decide`, {
        status,
        pool_id: status === 'approved' ? poolId || null : undefined,
      })
      toast(status === 'approved' ? 'Addresses allocated' : 'Request rejected', 'ok')
      await onDone()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not decide the request')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-2 py-3">
      <div className="flex flex-wrap items-center gap-2">
        <Badge tone="warn">
          {request.count} address{request.count > 1 ? 'es' : ''}
        </Badge>
        <span className="text-[13px] text-ink">{request.server_name}</span>
        <span className="text-[12px] text-dim">{request.customer_email}</span>
        <span className="ml-auto text-[11.5px] text-dim">{new Date(request.created_at).toLocaleString()}</span>
      </div>
      {request.reason && <p className="text-[12.5px] leading-relaxed text-muted">{request.reason}</p>}
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="flex flex-wrap items-center gap-2">
        <select
          value={poolId}
          onChange={(e) => setPoolId(e.target.value)}
          className={selectClass}
        >
          <option value="">Any pool with room</option>
          {poolList.map((p) => (
            <option key={p.id} value={p.id} disabled={p.free === 0}>
              {p.name} ({p.free} free)
            </option>
          ))}
        </select>
        <Button size="sm" variant="primary" loading={busy === 'approve'} onClick={() => void decide('approved')}>
          <Check size={13} /> Approve
        </Button>
        <Button size="sm" variant="ghost" loading={busy === 'reject'} onClick={() => void decide('rejected')}>
          <X size={13} /> Reject
        </Button>
      </div>
    </div>
  )
}

function CreatePoolModal({
  open,
  onClose,
  onCreated,
}: {
  open: boolean
  onClose: () => void
  onCreated: () => Promise<void>
}) {
  const [name, setName] = useState('')
  const [cidr, setCidr] = useState('')
  const [gateway, setGateway] = useState('')
  const [dns, setDns] = useState('1.1.1.1, 8.8.8.8')
  const [vlan, setVlan] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  async function submit() {
    setBusy(true)
    setError(null)
    try {
      await api.post('/admin/ipam/pools', {
        name: name.trim(),
        cidr: cidr.trim(),
        gateway: gateway.trim() || null,
        dns: dns
          .split(',')
          .map((s) => s.trim())
          .filter(Boolean),
        vlan: vlan.trim() ? Number(vlan) : null,
      })
      toast('Pool created', 'ok')
      setName('')
      setCidr('')
      setGateway('')
      await onCreated()
      onClose()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not create the pool')
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal open={open} onClose={onClose} title="Add address pool">
      <div className="space-y-3">
        {error && <ErrorNote>{error}</ErrorNote>}
        <Field label="Name" hint="how staff refer to this range">
          <Input value={name} onChange={(e) => setName(e.target.value)} placeholder="ams-public-v4" />
        </Field>
        <Field label="Network" hint="CIDR; use the network address, not a host">
          <Input value={cidr} onChange={(e) => setCidr(e.target.value)} placeholder="203.0.113.0/24" mono />
        </Field>
        <Field label="Gateway" hint="must sit inside the network">
          <Input value={gateway} onChange={(e) => setGateway(e.target.value)} placeholder="203.0.113.1" mono />
        </Field>
        <Field label="DNS resolvers" hint="comma separated">
          <Input value={dns} onChange={(e) => setDns(e.target.value)} mono />
        </Field>
        <Field label="VLAN" hint="optional">
          <Input value={vlan} onChange={(e) => setVlan(e.target.value)} placeholder="—" />
        </Field>
        <div className="flex justify-end gap-2 pt-1">
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" loading={busy} onClick={() => void submit()} disabled={!name.trim() || !cidr.trim()}>
            Create pool
          </Button>
        </div>
      </div>
    </Modal>
  )
}

function PoolDetail({ pool, onBack }: { pool: Pool; onBack: () => void }) {
  const [rows, setRows] = useState<Address[] | null>(null)
  const [status, setStatus] = useState<string>('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [detailPool, setDetailPool] = useState<Pool>(pool)

  const load = useCallback(async () => {
    setError(null)
    try {
      const q = status ? `?status=${status}` : ''
      const r = await api.get<{ pool: Pool; addresses: Address[] }>(`/admin/ipam/pools/${pool.id}${q}`)
      setRows(r.addresses)
      setDetailPool(r.pool)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load addresses')
    }
  }, [pool.id, status])

  useEffect(() => {
    void load()
  }, [load])

  async function act(id: string, path: string, body?: unknown, label?: string) {
    setBusy(id)
    setError(null)
    try {
      await api.post(`/admin/ipam/addresses/${id}/${path}`, body ?? {})
      if (label) toast(label, 'ok')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'That did not work')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" variant="ghost" onClick={onBack}>
          <X size={13} /> Back to pools
        </Button>
        <span className="text-[13px] font-medium text-ink">{detailPool.name}</span>
        <span className="font-mono text-[12.5px] text-muted">{detailPool.cidr}</span>
        <Badge tone="neutral">IPv{detailPool.family}</Badge>
        {detailPool.gateway && <span className="text-[12px] text-dim">gw {detailPool.gateway}</span>}
      </div>

      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Stat label="Free" value={String(detailPool.free)} />
        <Stat label="Assigned" value={String(detailPool.assigned)} />
        <Stat label="Reserved" value={String(detailPool.reserved)} />
        <Stat label="Blocked" value={String(detailPool.blocked)} />
      </div>

      {error && <ErrorNote>{error}</ErrorNote>}

      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle>Addresses</SectionTitle>
          <select
            value={status}
            onChange={(e) => setStatus(e.target.value)}
            className={selectClass}
          >
            <option value="">All statuses</option>
            <option value="free">Free</option>
            <option value="assigned">Assigned</option>
            <option value="reserved">Reserved</option>
            <option value="blocked">Blocked</option>
          </select>
        </div>

        {!rows ? (
          <Skeleton className="h-10 w-full" />
        ) : rows.length === 0 ? (
          <EmptyState icon={<Network size={20} />} title="Nothing in this view" body="No addresses match that filter." />
        ) : (
          <div className="divide-y divide-line">
            {rows.slice(0, 200).map((a) => (
              <div key={a.id} className="flex flex-wrap items-center gap-2 py-2.5">
                <span className="font-mono text-[12.5px] text-ink">{a.address}</span>
                <Badge tone={STATUS_TONE[a.status] ?? 'neutral'}>{a.status}</Badge>
                {a.vm_name && <span className="text-[12px] text-muted">{a.vm_name}</span>}
                {a.customer_email && <span className="text-[11.5px] text-dim">{a.customer_email}</span>}
                {a.rdns && <span className="font-mono text-[11.5px] text-dim">→ {a.rdns}</span>}
                <div className="ml-auto flex items-center gap-1.5">
                  {a.status === 'assigned' ? (
                    <Button
                      size="sm"
                      variant="ghost"
                      loading={busy === a.id}
                      onClick={() => void act(a.id, 'release', {}, 'Address released')}
                    >
                      Release
                    </Button>
                  ) : (
                    <>
                      <Button
                        size="sm"
                        variant="ghost"
                        loading={busy === a.id}
                        onClick={() => void act(a.id, 'status', { status: a.status === 'blocked' ? 'free' : 'blocked' })}
                      >
                        {a.status === 'blocked' ? 'Unblock' : 'Block'}
                      </Button>
                      {a.status === 'free' && (
                        <Button
                          size="sm"
                          variant="ghost"
                          loading={busy === a.id}
                          onClick={() => void act(a.id, 'status', { status: 'reserved', note: 'reserved by staff' })}
                        >
                          Reserve
                        </Button>
                      )}
                    </>
                  )}
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <p className="text-[11.5px] leading-relaxed text-dim">
        IPv6 pools hand out one /64 block per allocation. Reverse DNS recorded here is published by the
        operator's DNS provider; the panel stores the request.
      </p>
    </div>
  )
}

export function IpamSpinner() {
  return <Loader2 className="h-4 w-4 animate-spin text-muted" />
}
