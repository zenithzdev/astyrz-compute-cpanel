import {
  Activity,
  ArrowRight,
  CircleStop,
  Cpu,
  HardDrive,
  MemoryStick,
  Play,
  RotateCcw,
  Search,
  Server as ServerIcon,
  Terminal,
} from 'lucide-react'
import { useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { api, fmt, type Dashboard, type Operation, type Vm, type VmList } from '../lib/api'
import { usePoll } from '../lib/poll'
import { useSession } from '../lib/session'
import { osLabel, uptimeLabel } from '../lib/vm-extras'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Input,
  Modal,
  Meter,
  PageHeader,
  SectionTitle,
  Skeleton,
  Stat,
  StateBadge,
  toast,
} from '../ui'

type AdminOverviewLite = {
  nodes: Array<{
    node: { id: string; name: string; status: string; cpu_cores: number | null }
    live: {
      cpu_fraction: number | null
      cores: number
      mem_used_bytes: number
      mem_total_bytes: number
      disk_used_bytes: number
      disk_total_bytes: number
    } | null
  }>
  capacity: {
    cores: number
    mem_bytes: number
    mem_used_bytes: number
    disk_bytes: number
    disk_used_bytes: number
  }
  vms: {
    total: number
    running: number
    stopped: number
    paused: number
    unassigned: number
    allocated_cores: number
    allocated_mem_mib: number
    allocated_disk_gib: number
  }
  customers: number
}

export function DashboardPage() {
  const { user } = useSession()
  const isAdmin = user?.role === 'admin'
  const scope = isAdmin ? 'all' : 'mine'
  const [data, setData] = useState<Dashboard | null>(null)
  const [adminOverview, setAdminOverview] = useState<AdminOverviewLite | null>(null)
  const [vms, setVms] = useState<Vm[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [version, setVersion] = useState(0)

  usePoll(async (signal) => {
    try {
      const [d, list, ov] = await Promise.all([
        api.get<Dashboard>('/dashboard', signal),
        api.get<VmList>(`/vms?scope=${scope}&limit=8`, signal),
        isAdmin
          ? api.get<AdminOverviewLite>('/admin/overview', signal)
          : Promise.resolve(null),
      ])
      if (signal.aborted) return
      setData(d)
      setVms(list.vms)
      setAdminOverview(ov)
      setError(null)
    } catch (e) {
      if (!signal.aborted) setError(e instanceof Error ? e.message : 'Failed to load the dashboard')
    }
  }, 15000, true, `${scope}:${version}`)

  async function power(vm: Vm, action: 'start' | 'shutdown' | 'reboot') {
    setBusy(`${vm.id}:${action}`)
    try {
      await api.post(`/vms/${vm.id}/power`, { action, confirm: true })
      toast(
        `${vm.name}: ${action === 'start' ? 'start' : action === 'shutdown' ? 'shutdown' : 'reboot'} queued`,
        'ok',
      )
      setVersion((v) => v + 1)
    } catch (e) {
      toast(e instanceof Error ? e.message : `${action} failed`, 'bad')
    } finally {
      setBusy(null)
    }
  }

  if (error && !data) return <div className="space-y-3"><ErrorNote>{error}</ErrorNote><Button onClick={() => setVersion(v => v + 1)}>Retry</Button></div>
  if (!data || !vms) return <DashboardSkeleton />

  const counts =
    isAdmin && adminOverview
      ? {
          total: adminOverview.vms.total,
          running: adminOverview.vms.running,
          stopped: adminOverview.vms.stopped,
          paused: adminOverview.vms.paused,
        }
      : data.counts
  const allocated =
    isAdmin && adminOverview
      ? {
          vcpus: adminOverview.vms.allocated_cores,
          memory_mib: adminOverview.vms.allocated_mem_mib,
          disk_gib: adminOverview.vms.allocated_disk_gib,
        }
      : data.allocated
  const nodes =
    isAdmin && adminOverview
      ? adminOverview.nodes.map((n) => ({
          id: n.node.id,
          name: n.node.name,
          status: n.node.status,
          cores: n.live?.cores ?? n.node.cpu_cores ?? 0,
          cpu_fraction: n.live?.cpu_fraction ?? null,
          mem_used_bytes: n.live?.mem_used_bytes ?? 0,
          mem_total_bytes: n.live?.mem_total_bytes ?? 0,
          disk_used_bytes: n.live?.disk_used_bytes ?? 0,
          disk_total_bytes: n.live?.disk_total_bytes ?? 0,
        }))
      : data.nodes
  const live =
    isAdmin && adminOverview
      ? {
          cpu_fraction: nodes.length
            ? nodes.reduce((sum, n) => sum + (n.cpu_fraction ?? 0), 0) / nodes.length
            : 0,
          mem_used_bytes: adminOverview.capacity.mem_used_bytes,
          mem_total_bytes: adminOverview.capacity.mem_bytes,
        }
      : data.live
  const usage =
    isAdmin && adminOverview
      ? {
          ...data.usage,
          vms: counts.total,
          cores: allocated.vcpus,
          ram_mib: allocated.memory_mib,
          disk_gib: allocated.disk_gib,
        }
      : data.usage
  const runningPct = counts.total ? (counts.running / counts.total) * 100 : 0
  const onlineNodes = nodes.filter((n) => n.status === 'online').length

  return (
    <div className="space-y-7">
      <PageHeader
        title={
          isAdmin
            ? 'Fleet overview'
            : data.account.display_name
              ? `Welcome back, ${data.account.display_name.split(' ')[0]}`
              : 'Overview'
        }
        subtitle={
          <>
            {counts.total === 0 ? (
              isAdmin ? (
                <>
                  <span className="tnum">{onlineNodes}/{nodes.length}</span> nodes online · no servers provisioned
                </>
              ) : (
                'No servers provisioned yet'
              )
            ) : (
              <>
                <span className="tnum font-medium text-ink">{counts.running}</span> of{' '}
                <span className="tnum font-medium text-ink">{counts.total}</span>{' '}
                {counts.total === 1 ? 'server is' : 'servers are'} running
              </>
            )}
            {data.account.last_login_at && <> · last sign-in {fmt.ago(data.account.last_login_at)}</>}
          </>
        }
        actions={
          <>
            <Button onClick={() => setVersion((v) => v + 1)}>
              <RotateCcw size={14} /> Refresh
            </Button>
            <Link to="/servers" className="panel-link panel-link-primary">
              <ServerIcon size={14} /> All servers
            </Link>
          </>
        }
      />

      {error && <ErrorNote>{error}</ErrorNote>}

      {data.announcements.length > 0 && (
        <div className="space-y-2">
          {data.announcements.map((a) => (
            <div
              key={a.id}
              className={`flex items-start gap-3 rounded-md border bg-panel px-4 py-3 ${
                a.level === 'critical'
                  ? 'border-bad/30'
                  : a.level === 'warning'
                    ? 'border-warn/30'
                    : 'border-line'
              }`}
            >
              <Badge tone={a.level === 'critical' ? 'bad' : a.level === 'warning' ? 'warn' : 'neutral'}>
                {a.level}
              </Badge>
              <div className="min-w-0">
                <div className="text-[13.5px] font-medium text-ink">{a.title}</div>
                <div className="mt-0.5 text-[13px] leading-relaxed text-muted">{a.body}</div>
              </div>
            </div>
          ))}
        </div>
      )}

      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Stat
          label="Total servers"
          value={counts.total}
          sub={counts.total === 0 ? 'Nothing provisioned' : `${counts.paused} paused · ${counts.stopped} stopped`}
        />
        <Stat
          label="Running"
          value={counts.running}
          sub={counts.total === 0 ? undefined : `${runningPct.toFixed(0)}% of the fleet online`}
        />
        <Stat
          label="Stopped"
          value={counts.stopped}
          sub={
            counts.total === 0
              ? undefined
              : counts.stopped
                ? 'Not consuming runtime resources'
                : 'No stopped servers'
          }
        />
        <Stat
          label="Allocated vCPU"
          value={allocated.vcpus}
          unit="vCPU"
          sub={
            counts.total === 0
              ? 'Nothing allocated yet'
              : data.limits?.max_cores
                ? `of ${data.limits.max_cores} vCPU in your plan`
                : `${counts.total} server${counts.total === 1 ? '' : 's'} in total`
          }
        />
      </div>

      <div className="grid min-w-0 items-start gap-4 lg:grid-cols-[minmax(0,1fr)_320px]">
        <section className="min-w-0 space-y-4">
          <div className="flex flex-wrap items-end justify-between gap-2">
            <div>
              <h2 className="text-[16px] font-semibold tracking-[-0.015em] text-ink">
                {isAdmin ? 'Fleet' : 'Your servers'}
              </h2>
              <p className="mt-0.5 text-[12.5px] text-muted">
                {counts.total > vms.length ? `Showing ${vms.length} of ${counts.total} servers` : 'Status and allocated resources'}
              </p>
            </div>
            {counts.total > vms.length && (
              <Link
                to="/servers"
                className="inline-flex min-h-[28px] items-center text-[12.5px] font-medium text-accent hover:underline"
              >
                View all {counts.total}
              </Link>
            )}
          </div>

          {vms.length === 0 ? (
            <>
              <Card>
                <EmptyState
                  icon={<ServerIcon size={18} />}
                  title={isAdmin ? 'No virtual machines on this host yet' : 'No servers assigned yet'}
                  body={
                    isAdmin
                      ? 'Register an OS template and connect a plan, then create or import servers. Clients will see only the servers assigned to them.'
                      : 'When an administrator assigns a VPS to your account it will appear here with live metrics and a console.'
                  }
                  action={
                    isAdmin ? (
                      <Link to="/admin" className="panel-link">Open administration</Link>
                    ) : undefined
                  }
                />
              </Card>
              {isAdmin && counts.total === 0 && (
                <Card>
                  <div className="text-[10.5px] font-semibold uppercase tracking-[0.12em] text-dim">
                    Getting started
                  </div>
                  <ol className="mt-4 grid gap-5 sm:grid-cols-3">
                    {[
                      {
                        n: '01',
                        title: 'Register an OS template',
                        body: 'Add a cloud-init template under OS images so new servers can be cloned.',
                      },
                      {
                        n: '02',
                        title: 'Create a plan',
                        body: 'Set the vCPU, memory and disk limits customers can deploy within.',
                      },
                      {
                        n: '03',
                        title: 'Create or import a server',
                        body: 'Assign it to a customer and it appears on their dashboard instantly.',
                      },
                    ].map((step) => (
                      <li key={step.n} className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="font-mono text-[10.5px] text-dim">{step.n}</span>
                          <span className="h-px flex-1 bg-line" />
                        </div>
                        <div className="mt-2.5 text-[13px] font-medium text-ink">{step.title}</div>
                        <p className="mt-1 text-[12px] leading-relaxed text-muted">{step.body}</p>
                      </li>
                    ))}
                  </ol>
                </Card>
              )}
            </>
          ) : (
            <div className="server-grid">
              {vms.map(vm => (
                <ServerCard
                  key={vm.id}
                  vm={vm}
                  busy={busy}
                  onPower={power}
                />
              ))}
            </div>
          )}

            <Card padded={false}>
              <div className="px-4 pt-4 sm:px-5">
                <SectionTitle right={<Link to="/activity" className="text-sm text-accentInk hover:underline">View all</Link>}>Recent activity</SectionTitle>
              </div>
              {data.recent_activity.length === 0 ? (
                <div className="flex items-start gap-2.5 px-4 pb-5 sm:px-5">
                  <Activity size={14} className="mt-[2px] shrink-0 text-dim" />
                  <div>
                    <p className="max-w-[38ch] text-[12.5px] leading-relaxed text-muted">
                      Power actions, snapshots and backups will appear here as they happen.
                    </p>
                    <Link
                      to="/activity"
                      className="mt-1 inline-flex min-h-[32px] items-center rounded px-1 -mx-1 text-[12px] font-medium text-accent hover:bg-hover/60 hover:underline"
                    >
                      View activity
                    </Link>
                  </div>
                </div>
              ) : (
                <div className="divide-y divide-line">
                  {data.recent_activity.map((op) => (
                    <div
                      key={op.id}
                      className="flex items-center justify-between gap-3 px-4 py-2.5 sm:px-5"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <OpBadge state={op.state} />
                        <span className="min-w-0 truncate font-mono text-[12px] text-ink">
                          {op.kind}
                        </span>
                        {op.error_message && (
                          <span className="min-w-0 text-[12px] leading-snug text-bad line-clamp-2">
                            {op.error_message}
                          </span>
                        )}
                      </div>
                      <span className="tnum shrink-0 text-[11.5px] text-dim">
                        {fmt.ago(op.created_at)}
                      </span>
                    </div>
                  ))}
                </div>
              )}
            </Card>
        </section>


        <aside className="min-w-0 space-y-4">
          <div className="space-y-4">
            {!isAdmin ? (
              <Card>
                <SectionTitle hint="your servers only">Your resources</SectionTitle>
                <div className="space-y-3">
                  <div className="grid grid-cols-3 gap-3">
                    <MiniMetric label="vCPU" value={String(allocated.vcpus)} />
                    <MiniMetric label="RAM" value={fmt.bytes(allocated.memory_mib * 1024 * 1024)} />
                    <MiniMetric label="Disk" value={`${allocated.disk_gib} GiB`} />
                  </div>
                  <div>
                    <div className="flex items-center justify-between text-[12px] text-muted">
                      <span>Servers running</span>
                      <span className="tnum font-medium text-ink">
                        {counts.running} / {counts.total}
                      </span>
                    </div>
                    <div className="mt-2">
                      <Meter value={runningPct} tone={runningPct >= 50 ? 'ok' : 'warn'} />
                    </div>
                    <p className="mt-2 text-[11.5px] leading-relaxed text-dim">
                      Live CPU, memory and disk for each server are on its own page. Host capacity is
                      managed by your provider.
                    </p>
                  </div>
                </div>
              </Card>
            ) : (
              <Card>
                <SectionTitle hint={`${onlineNodes}/${nodes.length} nodes online`}>
                  Infrastructure
                </SectionTitle>
                {nodes.length === 0 ? (
                  <p className="text-[12.5px] leading-relaxed text-muted">No nodes are connected yet.</p>
                ) : (
                  <div className="space-y-4">
                    {nodes.map((n) => {
                      const memPct = n.mem_total_bytes
                        ? (n.mem_used_bytes / n.mem_total_bytes) * 100
                        : 0
                      return (
                        <div key={n.id}>
                          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1">
                            <span className="flex min-w-0 items-center gap-2 text-[13px] font-medium text-ink">
                              <span
                                className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                                  n.status === 'online' ? 'bg-ok' : 'bg-bad'
                                }`}
                              />
                              <span className="truncate">{n.name}</span>
                              <span className="tnum text-[11.5px] font-normal text-dim">
                                {n.cores} cores
                              </span>
                            </span>
                            <span
                              className={`tnum text-[11.5px] font-medium ${
                                memPct > 90 ? 'text-bad' : memPct > 80 ? 'text-warn' : 'text-muted'
                              }`}
                            >
                              {n.mem_total_bytes ? `${memPct.toFixed(0)}%` : 'Unavailable'}
                            </span>
                          </div>
                          <div className="mt-2">
                            <Meter
                              value={memPct}
                              tone={memPct > 90 ? 'bad' : memPct > 80 ? 'warn' : 'ok'}
                            />
                          </div>
                          <div className="mt-1.5 flex justify-between text-[11px] text-dim">
                            <span>Memory</span>
                            <span className="tnum">
                              {fmt.bytes(n.mem_used_bytes)} / {fmt.bytes(n.mem_total_bytes)}
                            </span>
                          </div>
                        </div>
                      )
                    })}
                    {live.mem_total_bytes > 0 && <div className="grid grid-cols-3 gap-3 border-t border-line pt-4">
                      <MiniMetric label="Host CPU" value={fmt.pct(live.cpu_fraction)} />
                      <MiniMetric label="RAM used" value={fmt.bytes(live.mem_used_bytes)} />
                      <MiniMetric label="Capacity" value={fmt.bytes(live.mem_total_bytes)} />
                    </div>}
                  </div>
                )}
              </Card>
            )}

            {(!isAdmin || counts.total > 0) && (
              <Card>
              <SectionTitle
                hint={isAdmin ? 'fleet allocation' : data.limits ? 'against plan limits' : 'no quota'}
                right={
                  data.limits ? (
                    <Link to="/billing" className="text-[11.5px] font-medium text-accent hover:underline">
                      Plan
                    </Link>
                  ) : undefined
                }
              >
                Resource usage
              </SectionTitle>
              <div className="space-y-3">
                <UsageRow
                  label="Servers"
                  used={usage.vms}
                  limit={isAdmin ? null : data.limits?.max_vms}
                />
                <UsageRow
                  label="vCPU"
                  used={usage.cores}
                  limit={isAdmin ? null : data.limits?.max_cores}
                />
                <UsageRow
                  label="Memory"
                  used={usage.ram_mib}
                  limit={isAdmin ? null : data.limits?.max_ram_mib}
                  fmtFn={fmt.mib}
                />
                <UsageRow
                  label="Disk"
                  used={usage.disk_gib}
                  limit={isAdmin ? null : data.limits?.max_disk_gib}
                  unit="GiB"
                />
              </div>
              <p className="mt-3 border-t border-line pt-3 text-[11.5px] text-dim">
                Includes allocations for stopped servers.
              </p>
              </Card>
            )}
          </div>
        </aside>
      </div>

    </div>
  )
}

// ---------------------------------------------------------------- VPS card

function Resource({ icon, value, label }: { icon: React.ReactNode; value: string; label: string }) {
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-1 text-dim">
        {icon}
        <span className="text-[10.5px] uppercase tracking-[0.05em]">{label}</span>
      </div>
      <div className="tnum mt-0.5 truncate pl-[15px] text-[12px] font-medium text-ink">{value}</div>
    </div>
  )
}

function MiniMetric({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <div className="text-[10.5px] uppercase tracking-[0.05em] text-dim">{label}</div>
      <div className="tnum mt-1 truncate text-[12.5px] font-medium text-ink">{value}</div>
    </div>
  )
}

function UsageRow({
  label,
  used,
  limit,
  unit = '',
  fmtFn,
}: {
  label: string
  used: number
  limit: number | null | undefined
  unit?: string
  fmtFn?: (n: number) => string
}) {
  const fmtVal = (n: number) => (fmtFn ? fmtFn(n) : `${n}${unit ? ` ${unit}` : ''}`)
  if (!limit) {
    return (
      <div className="flex items-center justify-between text-[12.5px]">
        <span className="text-muted">{label}</span>
        <span className="tnum font-medium text-ink">{fmtVal(used)}</span>
      </div>
    )
  }
  const pct = Math.min(100, (used / limit) * 100)
  return (
    <div>
      <div className="flex items-center justify-between text-[12.5px]">
        <span className="text-muted">{label}</span>
        <span className="tnum font-medium text-ink">
          {fmtVal(used)} <span className="font-normal text-dim">/ {fmtVal(limit)}</span>
        </span>
      </div>
      <div className="mt-1.5">
        <Meter value={pct} tone={pct > 90 ? 'bad' : pct > 75 ? 'warn' : 'ok'} />
      </div>
    </div>
  )
}

export function OpBadge({ state }: { state: string }) {
  const tone =
    state === 'succeeded'
      ? 'ok'
      : state === 'failed'
        ? 'bad'
        : state === 'running'
          ? 'accent'
          : 'neutral'
  return <Badge tone={tone as 'ok' | 'bad' | 'accent' | 'neutral'}>{state}</Badge>
}

// ---------------------------------------------------------------- servers

export function ServersPage() {
  const { user } = useSession()
  const isAdmin = user?.role === 'admin'
  const [data, setData] = useState<VmList | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  // An operator starts on the whole fleet: "mine" is normally empty for them.
  const [scope, setScope] = useState<'all' | 'mine' | 'unassigned'>(isAdmin ? 'all' : 'mine')
  const [version, setVersion] = useState(0)
  const [query, setQuery] = useState('')
  const [term, setTerm] = useState('')
  const [page, setPage] = useState(0)
  const pageSize = 12
  useEffect(() => {
    if (query.trim() === term) return
    const handle = setTimeout(() => {
      setPage(0)
      setData(null)
      setTerm(query.trim())
    }, 250)
    return () => clearTimeout(handle)
  }, [query, term])
  const params = new URLSearchParams({ scope, q: term, limit: String(pageSize), offset: String(page * pageSize) })

  usePoll(async (signal) => {
    try {
      const d = await api.get<VmList>(`/vms?${params}`, signal)
      if (signal.aborted) return
      if (!d.vms.length && page > 0) {
        setPage(Math.max(0, Math.ceil(d.total / pageSize) - 1))
        return
      }
      setData(d)
      setError(null)
    } catch (e) {
      if (!signal.aborted) setError(e instanceof Error ? e.message : 'Failed to load')
    }
  }, 15000, true, `${params}:${version}`)
  const goTo = (n: number) => {
    setPage(n)
    setData(null)
    window.scrollTo(0, 0)
  }

  return (
    <div className="space-y-5">
      <PageHeader
        title={scope === 'all' ? 'All servers' : scope === 'unassigned' ? 'Unassigned servers' : 'Servers'}
        subtitle={<span role="status">{data ? `${data.total} server${data.total === 1 ? '' : 's'} ${term ? 'matching your search' : 'in this view'}` : error ? 'Inventory unavailable' : 'Loading servers…'}</span>}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Button onClick={() => setVersion((v) => v + 1)} title="Refresh server list">
              <RotateCcw size={14} /> Refresh
            </Button>
            {isAdmin && (
              <div className="flex rounded-md border border-line bg-panel p-0.5">
                {(
                  [
                    ['all', 'All'],
                    ['unassigned', 'Unassigned'],
                    ['mine', 'Mine'],
                  ] as const
                ).map(([id, label]) => (
                  <button
                    key={id}
                    aria-pressed={scope === id}
                    onClick={() => { if (scope !== id) { setScope(id); goTo(0) } }}
                    className={`min-h-8 rounded px-3 py-1 text-[13px] font-medium transition-colors ${
                      scope === id
                        ? 'bg-accent-soft text-accentInk'
                        : 'text-muted hover:bg-hover hover:text-ink'
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}
          </div>
        }
      />

      <div className="relative max-w-md">
        <Search className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-dim" size={16} />
        <Input type="search" className="!pl-10" aria-label="Search inventory" placeholder="Name, hostname or VM ID"
          maxLength={64} value={query} onChange={e => setQuery(e.target.value)} />
      </div>
      {error && <ErrorNote>{error}</ErrorNote>}
      {!data ? !error && <ServersSkeleton /> : !data.vms.length && term ? (
        <Card>
          <EmptyState icon={<Search size={18} />} title="No matching servers" body="Check the spelling or search for a different server."
            action={<Button onClick={() => setQuery('')}>Clear search</Button>} />
        </Card>
      ) : data.vms.length === 0 ? (
        <Card>
          <EmptyState
            icon={<ServerIcon size={18} />}
            title={
              isAdmin
                ? scope === 'mine'
                  ? 'No servers assigned to you'
                  : scope === 'unassigned'
                    ? 'No unassigned servers'
                    : 'No servers on this node yet'
                : 'No servers assigned yet'
            }
            body={
              isAdmin
                ? scope === 'all'
                  ? 'Create or import servers from Administration once an OS template is registered.'
                  : 'There are no servers in this view. Switch the filter to find other machines.'
                : 'Once an administrator assigns a VPS to your account it appears here with live metrics and a console.'
            }
            action={
              isAdmin ? (
                <Link to="/admin" className="panel-link">Open administration</Link>
              ) : undefined
            }
          />
        </Card>
      ) : (
        <div className="server-grid">
          {data.vms.map(vm => (
            <ServerCard
              key={vm.id}
              vm={vm}
              busy={busy}
              onPower={async (v, action) => {
                setBusy(`${v.id}:${action}`)
                try {
                  await api.post(`/vms/${v.id}/power`, { action, confirm: true })
                  toast(`${v.name}: ${action} queued`, 'ok')
                  setVersion((n) => n + 1)
                } catch (e) {
                  toast(e instanceof Error ? e.message : `${action} failed`, 'bad')
                } finally {
                  setBusy(null)
                }
              }}
            />
          ))}
        </div>
      )}
      {data && data.total > pageSize && (
        <nav aria-label="Server pages" className="flex flex-wrap items-center justify-between gap-2 border-t border-line pt-4">
          <Button disabled={!page} onClick={() => goTo(page - 1)}>Previous</Button>
          <span className="tnum text-[13px] text-muted">Page {page + 1} of {Math.ceil(data.total / pageSize)}</span>
          <Button disabled={(page + 1) * pageSize >= data.total} onClick={() => goTo(page + 1)}>Next</Button>
        </nav>
      )}
    </div>
  )
}

function ServerCard({
  vm,
  busy,
  onPower,
}: {
  vm: Vm
  busy: string | null
  onPower: (vm: Vm, action: 'start' | 'shutdown') => void
}) {
  const [confirm, setConfirm] = useState(false)
  const state = vm.state
  const running = state === 'running'
  return (
    <article
      className="bubble-card flex min-w-0 flex-col justify-between rounded-xl2 transition-colors hover:border-line-strong"
    >
      <Link to={`/servers/${vm.id}`} className="block rounded-xl2 p-4">
        <div className="flex items-start justify-between gap-2">
          <div className="flex min-w-0 items-start gap-2.5">
            <span className="mt-0.5 grid h-8 w-8 shrink-0 place-items-center rounded-md border border-line bg-raised text-muted">
              <ServerIcon size={15} strokeWidth={1.8} />
            </span>
            <div className="min-w-0">
              <div className="truncate text-[14px] font-semibold text-ink">{vm.name}</div>
              <div className="truncate font-mono text-[11.5px] text-dim">
                #{vm.vmid}
                {vm.hostname && vm.hostname !== vm.name ? ` · ${vm.hostname}` : ''}
              </div>
            </div>
          </div>
          <StateBadge state={state} />
        </div>

        <div className="mt-3 grid grid-cols-3 gap-2 border-t border-line pt-3">
          <Resource icon={<Cpu size={11} />} value={`${vm.vcpus}`} label="vCPU" />
          <Resource icon={<MemoryStick size={11} />} value={fmt.mib(vm.memory_mib)} label="RAM" />
          <Resource icon={<HardDrive size={11} />} value={`${vm.disk_gib} GiB`} label="Disk" />
        </div>

        <dl className="mt-3 grid grid-cols-2 gap-x-3 gap-y-2 border-t border-line pt-3 text-[11.5px]">
          <div className="min-w-0">
            <dt className="text-dim">IP address</dt>
            <dd
              className={`truncate text-[12px] ${vm.primary_ip ? 'font-mono text-ink' : 'text-dim'}`}
              title={vm.primary_ip ?? 'Open the server to check guest interfaces'}
            >
              {vm.primary_ip ?? 'View interfaces'}
            </dd>
          </div>
          <div className="min-w-0">
            <dt className="text-dim">Operating system</dt>
            <dd className="truncate text-ink">{osLabel(vm.ostemplate)}</dd>
          </div>
          <div className="min-w-0">
            <dt className="text-dim">Node</dt>
            <dd className="truncate text-ink">{vm.node ?? '—'}</dd>
          </div>
          <div className="min-w-0">
            <dt className="text-dim">Uptime</dt>
            <dd className="tnum truncate text-ink">
              {running ? uptimeLabel(vm.uptime_secs ?? null) : '—'}
            </dd>
          </div>
          {vm.owner_email && (
            <div className="col-span-2 min-w-0">
              <dt className="text-dim">Owner</dt>
              <dd className="truncate text-[12px] text-ink">{vm.owner_email}</dd>
            </div>
          )}
        </dl>
      </Link>

      <div className="flex flex-wrap items-center justify-between gap-1 border-t border-line px-3 py-2">
        {running ? (
          <Button
            size="sm"
            variant="danger"
            loading={busy === `${vm.id}:shutdown`}
            disabled={!!busy}
            onClick={() => setConfirm(true)}
          >
            <CircleStop size={12} /> Stop
          </Button>
        ) : (
          <Button
            size="sm"
            variant="primary"
            loading={busy === `${vm.id}:start`}
            disabled={!!busy || state !== 'stopped'}
            onClick={() => onPower(vm, 'start')}
          >
            <Play size={12} /> Start
          </Button>
        )}
        <div className="flex items-center gap-1">
          <Link to={`/servers/${vm.id}/console`} className="panel-link panel-link-quiet">
            <Terminal size={12} /> Console
          </Link>
          <Link to={`/servers/${vm.id}`} className="panel-link panel-link-quiet">
            Open <ArrowRight size={12} />
          </Link>
        </div>
      </div>
      <Modal open={confirm} title="Shut down server?" onClose={() => setConfirm(false)}
        footer={<><Button onClick={() => setConfirm(false)}>Cancel</Button>
          <Button variant="dangerSolid" disabled={!running || !!busy} onClick={() => { setConfirm(false); onPower(vm, 'shutdown') }}>Shut down</Button></>}>
        Shutting down <strong>{vm.name}</strong> (#{vm.vmid}) interrupts services until the server is started again.
      </Modal>
    </article>
  )
}

function DashboardSkeleton() {
  return (
    <div className="space-y-5">
      <div className="space-y-2 border-b border-line pb-5">
        <Skeleton className="h-8 w-64" />
        <Skeleton className="h-4 w-72" />
      </div>
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        {[0, 1, 2, 3].map((i) => (
          <Skeleton key={i} className="h-[116px]" />
        ))}
      </div>
      <div className="grid gap-4 xl:grid-cols-[1.5fr_0.82fr]">
        <Skeleton className="h-[360px]" />
        <Skeleton className="h-[360px]" />
      </div>
    </div>
  )
}

function ServersSkeleton() {
  return (
    <div className="space-y-5">
      <div className="server-grid">
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <Skeleton key={i} className="h-[248px]" />
        ))}
      </div>
    </div>
  )
}

// `Operation` is used by the activity page that shares this module.
export type { Operation }
