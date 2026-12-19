import { useCallback, useEffect, useRef, useState } from 'react'
import { NavLink, useLocation, useOutlet, useOutletContext, useParams } from 'react-router-dom'
import { usePoll } from '../../lib/poll'
import {
  Activity,
  Archive,
  Camera,
  Cpu,
  Disc3,
  FileClock,
  Globe,
  HardDrive,
  KeyRound,
  LayoutDashboard,
  LifeBuoy,
  Lock,
  Monitor,
  MonitorPlay,
  Network,
  Power,
  RefreshCcw,
  Settings,
  Terminal,
  Timer,
} from 'lucide-react'
import { api, ApiFailure, type Operation } from '../../lib/api'
import { Badge, Button, ErrorNote, PageHeader, SectionHeader, Skeleton, StateBadge } from '../../ui'
import { motion } from 'framer-motion'
import { FadeSlot } from '../../components/PageFade'
import { Link } from 'react-router-dom'

export type VmDetail = {
  vm: {
    id: string
    vmid: number
    name: string
    hostname: string | null
    node: string | null
    state: string
    vcpus: number
    memory_mib: number
    disk_gib: number
    ostemplate: string | null
    created_at: string
  }
  live: {
    state: string
    uptime_secs: number | null
    mem_bytes: number | null
    max_mem_bytes: number | null
    cpu_fraction: number | null
    cpus: number | null
  } | null
  allocation: { vcpus: number; memory_mib: number; disk_gib: number }
  owner_email: string | null
  config: {
    name: string | null
    cores: number | null
    sockets: number | null
    total_vcpus: number
    memory_mib: number | null
    ostype: string | null
    machine: string | null
    bios: string | null
  } | null
  network: Array<{
    id: string
    address: string
    prefix_len: number
    family: number
    is_primary: boolean
    gateway: string | null
    rdns: string | null
  }>
  /** What the QEMU guest agent reports from the node (real observation). */
  guest_network?:
    | Array<{ name: string; mac?: string | null; addresses: Array<{ address: string; family: number; prefix?: number | null }> }>
    | null
  recent_operations: Operation[]
  expires_at?: string | null
  plan_name?: string | null
  billing_state?: string | null
}

export type ServerContext = {
  detail: VmDetail
  reload: () => Promise<void>
  canWrite: boolean
}

export function useServer() {
  return useOutletContext<ServerContext>()
}

type Section = {
  to: string
  label: string
  icon: typeof Cpu
  end?: boolean
  description: string
}

const SECTIONS: Array<{ group: string; items: Section[] }> = [
  {
    group: 'General',
    items: [
      {
        to: '',
        label: 'Overview',
        icon: LayoutDashboard,
        end: true,
        description: 'Live state, resource allocation and the actions you use most.',
      },
      {
        to: 'console',
        label: 'Console',
        icon: MonitorPlay,
        description: 'A browser console connected through the node, with a single-use ticket.',
      },
      {
        to: 'power',
        label: 'Power management',
        icon: Power,
        description: 'Start, shut down, reboot or force-stop this server.',
      },
    ],
  },
  {
    group: 'Operating system',
    items: [
      {
        to: 'reinstall',
        label: 'Reinstall OS',
        icon: RefreshCcw,
        description: 'Replace the system disk with an operator-approved image.',
      },
      {
        to: 'credentials',
        label: 'Access credentials',
        icon: KeyRound,
        description: 'Read and rotate the root password stored for this server.',
      },
      {
        to: 'hostname',
        label: 'Hostname',
        icon: Terminal,
        description: 'Read and change the hostname inside the guest operating system.',
      },
      {
        to: 'iso',
        label: 'ISO management',
        icon: Disc3,
        description: 'Mount or unmount an approved installation image.',
      },
      {
        to: 'rescue',
        label: 'Rescue mode',
        icon: LifeBuoy,
        description: 'Boot a live image instead of the installed system.',
      },
    ],
  },
  {
    group: 'Network',
    items: [
      {
        to: 'networking',
        label: 'Networking',
        icon: Network,
        description: 'Assigned addresses, reverse DNS and the virtual interface.',
      },
      {
        to: 'dns',
        label: 'DNS settings',
        icon: Globe,
        description: 'Nameservers and search domain applied inside the guest.',
      },
      {
        to: 'firewall',
        label: 'Firewall',
        icon: Lock,
        description: 'Inbound and outbound rules enforced on the node.',
      },
      {
        to: 'ssh-keys',
        label: 'SSH keys',
        icon: KeyRound,
        description: 'Install the public keys from your account into the guest.',
      },
    ],
  },
  {
    group: 'Data',
    items: [
      {
        to: 'backups',
        label: 'Backups',
        icon: Archive,
        description: 'Full disk backups stored on the node, with restore.',
      },
      {
        to: 'snapshots',
        label: 'Snapshots',
        icon: Camera,
        description: 'Point-in-time disk state you can roll back to.',
      },
      {
        to: 'storage',
        label: 'Storage',
        icon: HardDrive,
        description: 'Disk allocation and the data protection footprint for this server.',
      },
    ],
  },
  {
    group: 'Resources',
    items: [
      {
        to: 'monitoring',
        label: 'Monitoring',
        icon: Activity,
        description: 'CPU, memory, disk and network samples from the node.',
      },
      {
        to: 'hardware',
        label: 'Hardware & resources',
        icon: Cpu,
        description: 'vCPU, memory and firmware read from the hypervisor.',
      },
      {
        to: 'schedules',
        label: 'Schedules',
        icon: Timer,
        description: 'Automated power actions and backups.',
      },
    ],
  },
  {
    group: 'Server',
    items: [
      {
        to: 'activity',
        label: 'Activity & tasks',
        icon: FileClock,
        description: 'Every operation recorded against this server.',
      },
      {
        to: 'settings',
        label: 'Server settings',
        icon: Settings,
        description: 'Display name, service state and cancellation requests.',
      },
    ],
  },
]

const FLAT = SECTIONS.flatMap((g) => g.items)

export function ServerLayout() {
  const { id = '' } = useParams()
  const location = useLocation()
  const [detail, setDetail] = useState<VmDetail | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [stale, setStale] = useState(false)
  const request = useRef<AbortController | null>(null)
  const fullRefresh = useRef(0)

  const load = useCallback(async () => {
    request.current?.abort()
    const controller = new AbortController()
    request.current = controller
    try {
      const d = await api.get<VmDetail>(`/vms/${id}`, controller.signal)
      if (controller.signal.aborted) return
      setDetail(d)
      fullRefresh.current = Date.now()
      setStale(!d.live)
      setError(null)
    } catch (e) {
      if (controller.signal.aborted) return
      setError(e instanceof Error ? e.message : 'Could not load this server')
      setDetail(null)
    } finally {
      if (request.current === controller) request.current = null
    }
  }, [id])

  // Sections are rendered through the same outlet context, but wrapped so a section switch
  // fades the content only: the header, badges and section rail stay put.
  const section = useOutlet({ detail: detail as VmDetail, reload: load, canWrite: true })

  useEffect(() => {
    void load()
    return () => request.current?.abort()
  }, [load])

  // Status needs a single provider read. Config, interfaces and activity change less often.
  usePoll(async signal => {
    if (request.current) return
    if (!detail || Date.now() - fullRefresh.current >= 60000) return load()
    const stamp = fullRefresh.current
    try {
      const live = await api.get<NonNullable<VmDetail['live']>>(`/vms/${id}/status`, signal)
      if (signal.aborted || stamp !== fullRefresh.current || request.current) return
      setDetail(prev => prev?.vm.id === id ? { ...prev, live } : prev)
      setStale(false)
    } catch (e) {
      if (signal.aborted || stamp !== fullRefresh.current || request.current) return
      if (e instanceof ApiFailure && [401, 403, 404].includes(e.status)) {
        setDetail(null)
        setError(e.message)
      } else setStale(true)
    }
  }, detail?.live ? 6000 : 20000, true)

  if (error) {
    return (
      <div className="space-y-4">
        <ErrorNote>{error}</ErrorNote>
        <Link to="/servers" className="inline-flex text-[13px] font-medium text-accent hover:underline">
          ← Back to servers
        </Link>
      </div>
    )
  }

  if (!detail || detail.vm.id !== id) {
    return (
      <div className="space-y-4">
        <Skeleton className="h-9 w-64" />
        <div className="grid gap-4 lg:grid-cols-[228px_1fr]">
          <Skeleton className="h-80" />
          <Skeleton className="h-80" />
        </div>
      </div>
    )
  }

  const state = detail.live?.state ?? detail.vm.state
  const online = state === 'running'
  const activeKey = location.pathname.replace(`/servers/${id}`, '').replace(/^\//, '')
  const active = FLAT.find((s) => s.to === activeKey) ?? FLAT[0]
  const primaryIp =
    detail.network.find((n) => n.is_primary && n.family === 4) ??
    detail.network.find((n) => n.family === 4) ??
    detail.network.find(() => true) ??
    (detail.guest_network ?? [])
      .flatMap((i) => i.addresses)
      .find((a) => a.family === 4) ??
    (detail.guest_network ?? []).flatMap((i) => i.addresses)[0] ??
    null

  return (
    <div className="space-y-5">
      <div>
        <Link
          to="/servers"
          className="mb-3 inline-flex min-h-[28px] items-center gap-1 text-[12px] font-medium text-muted transition-colors hover:text-ink"
        >
          ← Servers
        </Link>
        <PageHeader
          title={detail.vm.name}
          subtitle={
            <span className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
              <StateBadge state={online ? 'running' : state} />
              <span className="font-mono text-[12px] text-muted">VMID {detail.vm.vmid}</span>
              {detail.vm.hostname && detail.vm.hostname !== detail.vm.name && (
                <span className="font-mono text-[12px] text-muted">{detail.vm.hostname}</span>
              )}
              {primaryIp && (
                <span className="font-mono text-[12px] text-muted">
                  {"prefix_len" in primaryIp && primaryIp.prefix_len != null
                    ? `${primaryIp.address}/${primaryIp.prefix_len}`
                    : primaryIp.address}
                </span>
              )}
              {detail.vm.node && (
                <span className="inline-flex items-center gap-1 text-[12px] text-muted">
                  <Monitor size={12} /> {detail.vm.node}
                </span>
              )}
              {detail.owner_email && (
                <span className="font-mono text-[12px] text-muted">{detail.owner_email}</span>
              )}
            </span>
          }
          actions={
            <>
              <Link to={`/servers/${id}/console`} className="panel-link">
                <MonitorPlay size={14} /> Console
              </Link>
              <Link to={`/servers/${id}/power`} className="panel-link panel-link-primary">
                <Power size={14} /> Power
              </Link>
            </>
          }
        />
        {stale && <div role="status" className="mt-3 flex flex-wrap items-center gap-3 text-sm text-muted">
          Live status unavailable. Showing the last known state.
          <Button size="sm" onClick={() => void load()}>Retry</Button>
        </div>}
      </div>

      {/* Phone: the section list scrolls sideways as chips, so all destinations stay one
          gesture away instead of pushing the content a screen and a half down. */}
      <div className="sticky top-[60px] z-20 -mx-4 border-y border-line bg-side sm:-mx-6 lg:hidden">
        <div className="pointer-events-none absolute inset-y-0 right-0 z-10 w-8 bg-gradient-to-l from-side to-transparent" />
        <nav
          className="flex gap-1 overflow-x-auto px-4 py-2 [-ms-overflow-style:none] [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
          aria-label="Server sections"
        >
          {FLAT.map((s2) => (
            <NavLink
              key={s2.to || 'overview'}
              to={s2.to ? `/servers/${id}/${s2.to}` : `/servers/${id}`}
              end={s2.end}
              className={({ isActive }) =>
                `relative flex shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 py-1.5 text-[12.5px] font-medium transition-colors ${
                  isActive ? 'text-accentInk' : 'text-muted'
                }`
              }
            >
              {({ isActive }) => (
                <>
                  {isActive && (
                    <motion.span
                      layoutId="srv-chip"
                      transition={{ type: 'spring', stiffness: 420, damping: 38, mass: 0.7 }}
                      className="absolute inset-0 rounded-md border border-accent/25 bg-accent-soft"
                    />
                  )}
                  <s2.icon size={13} className="relative shrink-0" />
                  <span className="relative">{s2.label}</span>
                </>
              )}
            </NavLink>
          ))}
        </nav>
      </div>

      <div className="lg:grid lg:grid-cols-[228px_minmax(0,1fr)] lg:gap-5">
        <nav aria-label="Server sections" className="hidden min-w-0 lg:block">
          <div className="bubble-card scroll-thin space-y-5 rounded-xl2 p-3 lg:sticky lg:top-[80px] lg:max-h-[calc(100dvh-100px)] lg:overflow-y-auto">
            {SECTIONS.map((group) => (
              <div key={group.group}>
                <p className="mb-1.5 px-2 text-[10.5px] font-semibold uppercase tracking-[0.09em] text-dim">
                  {group.group}
                </p>
                <ul className="space-y-0.5">
                  {group.items.map((s2) => (
                    <li key={s2.to || 'overview'}>
                      <NavLink
                        to={s2.to ? `/servers/${id}/${s2.to}` : `/servers/${id}`}
                        end={s2.end}
                        className={({ isActive }) =>
                          `relative flex items-center gap-2 rounded-md px-2 py-[7px] text-[12.5px] font-medium transition-colors ${
                            isActive
                              ? 'bg-accent-soft text-accentInk'
                              : 'text-muted hover:bg-hover hover:text-ink'
                          }`
                        }
                      >
                        {({ isActive }) => (
                          <>
                            {isActive && (
                              <span className="absolute left-0 top-1/2 h-4 w-[2px] -translate-y-1/2 rounded-r bg-accent" />
                            )}
                            <s2.icon size={14} className="shrink-0" />
                            <span className="truncate">{s2.label}</span>
                          </>
                        )}
                      </NavLink>
                    </li>
                  ))}
                </ul>
              </div>
            ))}
          </div>
        </nav>

        <div className="min-w-0">
          <SectionHeader title={active.label} description={active.description} className="mb-4" />
          <FadeSlot id={location.pathname}>{section}</FadeSlot>
        </div>
      </div>
    </div>
  )
}
