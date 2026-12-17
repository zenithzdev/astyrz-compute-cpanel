import { Suspense, lazy, useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import {
  Activity,
  CircleStop,
  Cpu,
  Database,
  Globe,
  HardDrive,
  MemoryStick,
  Power,
  RotateCcw,
  ShieldAlert,
  Terminal,
  Timer,
} from 'lucide-react'
import { api, fmt, type Operation, type RrdPoint } from '../../lib/api'
import { osLabel } from '../../lib/vm-extras'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Modal,
  Rows,
  SectionTitle,
  Skeleton,
  Stat,
  StateBadge,
  toast,
} from '../../ui'
import { useServer } from './ServerLayout'

function uptime(secs: number): string {
  const d = Math.floor(secs / 86400)
  const h = Math.floor((secs % 86400) / 3600)
  const m = Math.floor((secs % 3600) / 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  return `${m}m`
}

const RANGES = [
  { id: 'hour', label: '1h' },
  { id: 'day', label: '24h' },
  { id: 'week', label: '7d' },
  { id: 'month', label: '30d' },
] as const

// Charts (and recharts) load in their own chunk, fetched only when a chart renders.
const MetricChart = lazy(() =>
  import('./charts').then((m) => ({ default: m.MetricChart })),
)
const OverviewCpuChart = lazy(() =>
  import('./charts').then((m) => ({ default: m.OverviewCpuChart })),
)

function ChartFallback() {
  return <Skeleton className="h-[150px] w-full" />
}

// ---------------------------------------------------------------- overview

export function OverviewSection() {
  const { detail, reload } = useServer()
  const [points, setPoints] = useState<RrdPoint[]>([])
  const [ops, setOps] = useState<Operation[]>([])
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [confirm, setConfirm] = useState<'shutdown' | 'reboot' | null>(null)

  useEffect(() => {
    api
      .get<{ points: RrdPoint[] }>(`/vms/${detail.vm.id}/metrics?timeframe=hour`)
      .then((r) => setPoints(r.points))
      .catch((e) => setError(e instanceof Error ? e.message : 'Metrics unavailable'))
    api
      .get<{ operations: Operation[] }>(`/vms/${detail.vm.id}/operations`)
      .then((r) => setOps(r.operations.slice(0, 6)))
      .catch(() => setOps([]))
  }, [detail.vm.id])

  async function power(action: string) {
    setBusy(action)
    setError(null)
    // Close the dialog immediately: the request is queued server-side and the state badge
    // updates from the 4 s poll. A failure still surfaces as an inline error note.
    setConfirm(null)
    try {
      await api.post(`/vms/${detail.vm.id}/power`, { action, confirm: true })
      toast(`${action === 'start' ? 'Starting' : action} queued`, 'ok')
      // Do not block the dialog on a full detail refetch (it also asks the guest agent):
      // the 4 s poll in the layout publishes the hypervisor's real state as it changes.
      void reload()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Power action failed')
    } finally {
      setBusy(null)
    }
  }

  const state = detail.live?.state ?? detail.vm.state
  const online = state === 'running'
  const cpu = (detail.live?.cpu_fraction ?? 0) * 100
  const memUsed = detail.live?.mem_bytes ?? 0
  const memMax = detail.live?.max_mem_bytes ?? detail.allocation.memory_mib * 1024 * 1024
  const memPct = memMax > 0 ? (memUsed / memMax) * 100 : 0
  const v4 = detail.network.filter((n) => n.family === 4)
  const v6 = detail.network.filter((n) => n.family === 6)

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      <Card padded={false}>
        <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
          <span className="mr-1 text-[12.5px] font-medium text-muted">Quick actions</span>
          {online ? (
            <>
              <Button
                size="sm"
                loading={busy === 'shutdown'}
                onClick={() => setConfirm('shutdown')}
                title="Graceful shutdown"
              >
                <Power size={12} /> Shut down
              </Button>
              <Button
                size="sm"
                loading={busy === 'reboot'}
                onClick={() => setConfirm('reboot')}
                title="Graceful reboot"
              >
                <RotateCcw size={12} /> Reboot
              </Button>
              <Link to={`/servers/${detail.vm.id}/power`}>
                <Button size="sm" variant="danger">
                  <Power size={12} /> Force stop
                </Button>
              </Link>
            </>
          ) : (
            <Button
              size="sm"
              variant="primary"
              loading={busy === 'start'}
              disabled={online}
              onClick={() => void power('start')}
            >
              <Power size={12} /> Start server
            </Button>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-x-5 gap-y-1.5 px-4 py-2.5 text-[12px] text-muted">
          <span className="inline-flex items-center gap-1">
            <Cpu size={12} /> {detail.allocation.vcpus} vCPU
          </span>
          <span className="inline-flex items-center gap-1">
            <MemoryStick size={12} /> {fmt.mib(detail.allocation.memory_mib)}
          </span>
          <span className="inline-flex items-center gap-1">
            <HardDrive size={12} /> {detail.allocation.disk_gib} GiB
          </span>
          <span className="inline-flex items-center gap-1">
            <Timer size={12} /> {online ? uptime(detail.live?.uptime_secs ?? 0) : 'not running'}
          </span>
        </div>
      </Card>

      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat
          label="CPU"
          value={`${cpu.toFixed(1)}%`}
          unit={`of ${detail.allocation.vcpus} vCPU`}
          sub={online ? 'live from the node' : 'offline'}
          icon={<Cpu size={14} strokeWidth={1.8} />}
        />
        <Stat
          label="Memory"
          value={fmt.bytes(memUsed)}
          unit={`of ${fmt.bytes(memMax)}`}
          sub={`${memPct.toFixed(0)}% used`}
          icon={<MemoryStick size={14} strokeWidth={1.8} />}
        />
        <Stat
          label="Disk"
          value={`${detail.allocation.disk_gib} GiB`}
          sub="allocated"
          icon={<HardDrive size={14} strokeWidth={1.8} />}
        />
        <Stat
          label="Uptime"
          value={online ? uptime(detail.live?.uptime_secs ?? 0) : 'Stopped'}
          sub={online ? 'since last boot' : 'no uptime data'}
          icon={<Timer size={14} strokeWidth={1.8} />}
        />
      </div>

      <Card>
        <SectionTitle hint="Proxmox RRD, 1 hour">CPU and memory</SectionTitle>
        {points.length === 0 ? (
          <Skeleton className="h-[150px] w-full" />
        ) : points.every((p) => !p.cpu && !p.mem) ? (
          <EmptyState
            icon={<Timer size={18} />}
            title="No usage recorded in this window"
            body="CPU and memory samples appear once the server has been running and the node has collected data."
          />
        ) : (
          <div className="h-[150px] w-full">
            <Suspense fallback={<ChartFallback />}>
              <OverviewCpuChart points={points} />
            </Suspense>
          </div>
        )}
      </Card>

      <div className="grid gap-4 lg:grid-cols-2">
        <Card>
          <SectionTitle hint="assigned to this VM">Server</SectionTitle>
          <Rows
            items={[
              { label: 'Name', value: detail.vm.name },
              ...(detail.vm.hostname ? [{ label: 'OS hostname', value: detail.vm.hostname, mono: true }] : []),
              { label: 'VMID', value: String(detail.vm.vmid), mono: true },
              ...(detail.vm.node ? [{ label: 'Node', value: detail.vm.node }] : []),
              ...(detail.vm.ostemplate ? [{ label: 'Template', value: detail.vm.ostemplate, mono: true }] : []),
              ...(v4.length
                ? [{
                    label: 'IPv4',
                    value: v4.map((n) => `${n.address}/${n.prefix_len}`).join(', '),
                    mono: true,
                  }]
                : []),
              ...(v6.length
                ? [{ label: 'IPv6', value: v6.map((n) => n.address).join(', '), mono: true }]
                : []),
              ...(detail.expires_at
                ? [{ label: 'Expires', value: new Date(detail.expires_at).toLocaleDateString() }]
                : []),
              ...(detail.plan_name ? [{ label: 'Plan', value: detail.plan_name }] : []),
              { label: 'Created', value: new Date(detail.vm.created_at).toLocaleDateString() },
            ]}
          />
        </Card>

        <Card>
          <SectionTitle
            hint="most recent first"
            right={
              <Link
                to={`/servers/${detail.vm.id}/activity`}
                className="inline-flex min-h-[24px] items-center rounded px-1 -mx-1 text-[11.5px] font-medium text-accent hover:bg-hover/60 hover:underline"
              >
                All activity
              </Link>
            }
          >
            Recent activity
          </SectionTitle>
          {ops.length === 0 ? (
            <EmptyState
              icon={<Activity size={17} />}
              title="No operations yet"
              body="Power, backup and snapshot actions appear here as they run."
            />
          ) : (
            <div className="divide-y divide-line">
              {ops.map((o) => (
                <div key={o.id} className="flex items-center gap-2 py-2.5 text-[12px]">
                  <Badge
                    tone={o.state === 'succeeded' ? 'ok' : o.state === 'failed' ? 'bad' : 'neutral'}
                  >
                    {o.state}
                  </Badge>
                  <span className="truncate text-muted">{o.kind}</span>
                  <span className="ml-auto shrink-0 text-[11px] text-dim">
                    {new Date(o.created_at).toLocaleString()}
                  </span>
                </div>
              ))}
            </div>
          )}
        </Card>
      </div>

      <Modal
        open={confirm !== null}
        onClose={() => setConfirm(null)}
        title={confirm === 'reboot' ? 'Reboot server' : 'Shut down server'}
      >
        <div className="space-y-4">
          <p className="text-[13px] leading-relaxed text-muted">
            {confirm === 'reboot'
              ? 'The guest will restart through ACPI. Running services are interrupted until it boots again.'
              : 'The guest will be asked to shut down cleanly through ACPI. Unsaved work can be lost if the guest does not respond.'}
          </p>
          <div className="flex justify-end gap-2">
            <Button onClick={() => setConfirm(null)}>Cancel</Button>
            <Button
              variant="primary"
              loading={busy === confirm}
              onClick={() => confirm && void power(confirm)}
            >
              {confirm === 'reboot' ? 'Reboot' : 'Shut down'}
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}

// ---------------------------------------------------------------- hardware

export function HardwareSection() {
  const { detail } = useServer()
  const c = detail.config
  return (
    <div className="space-y-4">
      <div className="grid gap-3 sm:grid-cols-3">
        <Stat label="vCPU" value={String(detail.allocation.vcpus)} icon={<Cpu size={14} />} />
        <Stat
          label="Memory"
          value={`${detail.allocation.memory_mib} MiB`}
          icon={<MemoryStick size={14} />}
        />
        <Stat label="Disk" value={`${detail.allocation.disk_gib} GiB`} icon={<HardDrive size={14} />} />
      </div>
      <Card>
        <SectionTitle hint="read from the node">Configuration</SectionTitle>
        <Rows
          items={[
            { label: 'Cores per socket', value: c?.cores != null ? String(c.cores) : '—' },
            { label: 'Sockets', value: c?.sockets != null ? String(c.sockets) : '—' },
            {
              label: 'Total vCPU',
              value: c?.total_vcpus != null ? String(c.total_vcpus) : String(detail.allocation.vcpus),
            },
            { label: 'Machine type', value: c?.machine ?? '—', mono: true },
            { label: 'Firmware', value: c?.bios ?? '—', mono: true },
            { label: 'Guest OS type', value: c?.ostype ? osLabel(c.ostype) : '—', mono: true },
            { label: 'Disk size', value: `${detail.allocation.disk_gib} GiB`, mono: true },
            { label: 'Virtualisation', value: 'KVM (hardware virtualised)', mono: false },
          ]}
        />
        <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
          CPU type, storage pools and other hypervisor-level settings belong to the operator. Resource
          upgrades follow your plan and billing status — ask support to change the package.
        </p>
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------- storage

export function StorageSection() {
  const { detail } = useServer()
  const [counts, setCounts] = useState<{ snapshots: number; backups: number } | null>(null)

  useEffect(() => {
    let alive = true
    Promise.all([
      api.get<{ snapshots: Array<{ name: string }> }>(`/vms/${detail.vm.id}/snapshots`),
      api.get<{ backups: Array<{ id: string }> }>(`/vms/${detail.vm.id}/backups`),
    ])
      .then(([s, b]) => {
        if (!alive) return
        setCounts({
          snapshots: s.snapshots.filter((x) => !x.name.startsWith('current')).length,
          backups: b.backups.length,
        })
      })
      .catch(() => alive && setCounts(null))
    return () => {
      alive = false
    }
  }, [detail.vm.id])

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat
          label="Allocated disk"
          value={`${detail.allocation.disk_gib}`}
          unit="GiB"
          sub="system disk"
          icon={<HardDrive size={14} />}
        />
        <Stat
          label="Snapshots"
          value={counts ? counts.snapshots : '—'}
          sub="point-in-time copies"
          icon={<Database size={14} />}
        />
        <Stat
          label="Backups"
          value={counts ? counts.backups : '—'}
          sub="stored on the node"
          icon={<ShieldAlert size={14} />}
        />
        <Stat
          label="OS type"
          value={detail.config?.ostype ? osLabel(detail.config.ostype) : '—'}
          sub="reported by the node"
          icon={<Terminal size={14} />}
        />
      </div>

      <Card>
        <SectionTitle hint="assigned by your provider">Disk allocation</SectionTitle>
        <Rows
          items={[
            { label: 'System disk', value: `${detail.allocation.disk_gib} GiB`, mono: true },
            {
              label: 'Disk driver',
              value: 'VirtIO SCSI (provider-managed)',
              mono: false,
            },
            {
              label: 'Storage pool',
              value: 'managed on the node · ask support for expansion',
              mono: false,
            },
          ]}
        />
        <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
          Storage is provisioned on the hypervisor. The panel exposes the allocation and the data
          protection tools; it does not add raw volumes that the node has not prepared.
        </p>
      </Card>

      <div className="grid gap-4 sm:grid-cols-2">
        <Card>
          <SectionTitle hint="recover the whole disk">Backups</SectionTitle>
          <p className="text-[12.5px] leading-relaxed text-muted">
            Create a full backup before risky changes and restore it if the guest stops booting.
          </p>
          <Link to={`/servers/${detail.vm.id}/backups`} className="mt-3 inline-flex">
            <Button size="sm">Open backups</Button>
          </Link>
        </Card>
        <Card>
          <SectionTitle hint="fast rollback">Snapshots</SectionTitle>
          <p className="text-[12.5px] leading-relaxed text-muted">
            Snapshots capture the disk at a point in time. Roll back to undo an upgrade or a bad
            configuration change.
          </p>
          <Link to={`/servers/${detail.vm.id}/snapshots`} className="mt-3 inline-flex">
            <Button size="sm">Open snapshots</Button>
          </Link>
        </Card>
      </div>
    </div>
  )
}

// ---------------------------------------------------------------- monitoring

export function MonitoringSection() {
  const { detail } = useServer()
  const [range, setRange] = useState<(typeof RANGES)[number]['id']>('hour')
  const [points, setPoints] = useState<RrdPoint[] | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    setPoints(null)
    setError(null)
    try {
      const r = await api.get<{ points: RrdPoint[] }>(
        `/vms/${detail.vm.id}/metrics?timeframe=${range}`,
      )
      setPoints(r.points)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Metrics unavailable')
    }
  }, [detail.vm.id, range])

  useEffect(() => {
    void load()
  }, [load])

  const latest = points && points.length > 0 ? points[points.length - 1] : null

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      <div className="flex flex-wrap items-center gap-1.5">
        <span className="mr-1 text-[12px] text-muted">Range</span>
        {RANGES.map((r) => (
          <Button
            key={r.id}
            size="sm"
            variant={range === r.id ? 'primary' : 'default'}
            onClick={() => setRange(r.id)}
          >
            {r.label}
          </Button>
        ))}
      </div>

      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat
          label="CPU"
          value={latest ? `${(latest.cpu ?? 0).toFixed(1)}%` : '—'}
          icon={<Cpu size={14} />}
        />
        <Stat
          label="Memory"
          value={latest ? `${((latest.mem ?? 0) / 1048576).toFixed(0)} MiB` : '—'}
          icon={<MemoryStick size={14} />}
        />
        <Stat label="Net in" value={latest ? fmt.bytes(latest.netin) : '—'} icon={<Globe size={14} />} />
        <Stat
          label="Net out"
          value={latest ? fmt.bytes(latest.netout) : '—'}
          icon={<Activity size={14} />}
        />
      </div>

      <Suspense fallback={<ChartFallback />}><MetricChart title="CPU %" points={points} dataKey="cpu" range={range} unit="%" /></Suspense>
      <Suspense fallback={<ChartFallback />}><MetricChart title="Memory (MiB)" points={points} dataKey="mem" range={range} unit=" MiB" /></Suspense>
      <Suspense fallback={<ChartFallback />}><MetricChart
        title="Disk read / write (B/s)"
        points={points}
        dataKey="diskread"
        range={range}
        unit=" B/s"
        secondary="diskwrite"
      /></Suspense>
      <Suspense fallback={<ChartFallback />}><MetricChart
        title="Network in / out (B/s)"
        points={points}
        dataKey="netin"
        range={range}
        unit=" B/s"
        secondary="netout"
      /></Suspense>
    </div>
  )
}

// ---------------------------------------------------------------- activity

export function ActivitySection() {
  const { detail } = useServer()
  const [ops, setOps] = useState<Operation[] | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    api
      .get<{ operations: Operation[] }>(`/vms/${detail.vm.id}/operations`)
      .then((r) => setOps(r.operations))
      .catch((e) => setError(e instanceof Error ? e.message : 'Could not load history'))
  }, [detail.vm.id])

  return (
    <Card>
      <SectionTitle hint="every action is audited">Activity &amp; task history</SectionTitle>
      {error && <ErrorNote>{error}</ErrorNote>}
      {!ops ? (
        <Skeleton className="h-16 w-full" />
      ) : ops.length === 0 ? (
        <EmptyState
          icon={<Activity size={18} />}
          title="Nothing yet"
          body="Power, reinstall, backup and snapshot actions appear here."
        />
      ) : (
        <div className="divide-y divide-line">
          {ops.map((o) => (
            <div key={o.id} className="py-2.5">
              <div className="flex flex-wrap items-center gap-2">
                <Badge
                  tone={o.state === 'succeeded' ? 'ok' : o.state === 'failed' ? 'bad' : 'neutral'}
                >
                  {o.state}
                </Badge>
                <span className="text-[12.5px] font-medium text-ink">{o.kind}</span>
                <span className="ml-auto font-mono text-[11px] text-dim">
                  {new Date(o.created_at).toLocaleString()}
                </span>
              </div>
              {o.error_message && (
                <p className="mt-1 font-mono text-[11px] text-bad/90">{o.error_message}</p>
              )}
            </div>
          ))}
        </div>
      )}
    </Card>
  )
}
