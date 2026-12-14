import {
  Activity,
  ChevronRight,
  CreditCard,
  LayoutDashboard,
  LifeBuoy,
  LogOut,
  Moon,
  Search,
  Server,
  Settings,
  ShieldCheck,
  Sun,
  UserRound,
} from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { Link, NavLink, useLocation, useNavigate, useOutlet } from 'react-router-dom'
import { AnimatePresence, motion, useReducedMotion } from 'framer-motion'
import { useSession } from './lib/session'
import { useTheme } from './lib/theme'
import { api, type Vm, type VmList } from './lib/api'
import { BrandMark, BrandRow } from './brand'
import { NotificationBell } from './pages/notifications'
import { PageFade } from './components/PageFade'

type NavItem = { to: string; label: string; icon: typeof Server; adminOnly?: boolean }

const WORKSPACE: NavItem[] = [
  { to: '/', label: 'Overview', icon: LayoutDashboard },
  { to: '/servers', label: 'Servers', icon: Server },
  { to: '/activity', label: 'Activity', icon: Activity },
  { to: '/billing', label: 'Billing', icon: CreditCard },
  { to: '/support', label: 'Support', icon: LifeBuoy },
]
const SYSTEM: NavItem[] = [
  { to: '/account', label: 'Account', icon: Settings },
  { to: '/admin', label: 'Administration', icon: ShieldCheck, adminOnly: true },
]

const SPRING = { type: 'spring' as const, stiffness: 400, damping: 38, mass: 0.75 }
const PAGE_LABELS: Record<string, string> = {
  '': 'Overview',
  servers: 'Servers',
  activity: 'Activity',
  billing: 'Billing',
  support: 'Support',
  account: 'Account',
  admin: 'Administration',
  console: 'Console',
  power: 'Power management',
  reinstall: 'Reinstall OS',
  credentials: 'Access credentials',
  hostname: 'Hostname',
  networking: 'Networking',
  dns: 'DNS settings',
  'ssh-keys': 'SSH keys',
  firewall: 'Firewall',
  backups: 'Backups',
  snapshots: 'Snapshots',
  monitoring: 'Monitoring',
  hardware: 'Hardware',
  iso: 'ISO management',
  rescue: 'Rescue mode',
  schedules: 'Schedules',
  settings: 'Settings',
  notifications: 'Notifications',
}

export function AppShell() {
  const { user, signOut } = useSession()
  const navigate = useNavigate()
  const location = useLocation()
  const outlet = useOutlet()
  const reduce = useReducedMotion()
  const [drawer, setDrawer] = useState(false)
  const [mobileSearch, setMobileSearch] = useState(false)

  useEffect(() => setDrawer(false), [location.pathname])
  useEffect(() => setMobileSearch(false), [location.pathname])

  useEffect(() => {
    if (!drawer) return
    const prev = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setDrawer(false)
    window.addEventListener('keydown', onKey)
    return () => {
      document.body.style.overflow = prev
      window.removeEventListener('keydown', onKey)
    }
  }, [drawer])

  const items = [...WORKSPACE, ...SYSTEM].filter((i) => !(i.adminOnly && user?.role !== 'admin'))
  const isActive = (to: string) => {
    if (to === '/') return location.pathname === '/'
    if (to === '/admin') return location.pathname === '/admin'
    return location.pathname === to || location.pathname.startsWith(`${to}/`)
  }

  // Server sections (/servers/<id>/<section>) keep the server shell alive and fade only the
  // section, so switching tabs does not refetch the server every time.
  const pageKey = (() => {
    const m = location.pathname.match(/^\/servers\/[^/]+/)
    return m ? m[0] : location.pathname
  })()

  return (
    <div className="min-h-full bg-transparent">
      <Sidebar
        items={items}
        isActive={isActive}
        userRole={user?.role}
        onSignOut={() => void signOut().then(() => navigate('/login'))}
      />

      <AnimatePresence>
        {drawer && (
          <div className="lg:hidden">
            <motion.div
              key="scrim"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.18 }}
              onClick={() => setDrawer(false)}
              className="fixed inset-0 z-40 bg-black/50 backdrop-blur-[2px]"
            />
            <motion.aside
              key="drawer"
              role="dialog"
              aria-label="Navigation"
              initial={{ x: '-102%' }}
              animate={{ x: 0 }}
              exit={{ x: '-102%' }}
              transition={reduce ? { duration: 0.01 } : { type: 'spring', stiffness: 340, damping: 34 }}
              className="fixed left-0 top-0 z-50 flex h-full w-[248px] flex-col border-r border-line bg-side shadow-overlay"
            >
              <SidebarBody
                items={items}
                isActive={isActive}
                userRole={user?.role}
                onSignOut={() => void signOut().then(() => navigate('/login'))}
                onClose={() => setDrawer(false)}
              />
            </motion.aside>
          </div>
        )}
      </AnimatePresence>

      <div className="flex min-h-screen flex-col lg:pl-[232px]">
        <header className="sticky top-2 z-30 mx-3 flex h-[60px] shrink-0 items-center gap-3 rounded-xl3 border border-line bg-panel px-4 shadow-card lg:mx-4">
          <button
            type="button"
            onClick={() => setDrawer(true)}
            aria-label="Open navigation"
            className="grid h-9 w-9 shrink-0 place-items-center rounded-md border border-line text-muted transition-colors hover:border-line-strong hover:bg-hover hover:text-ink lg:hidden"
          >
            <MenuIcon />
          </button>
          <span className="flex min-w-0 items-center gap-2.5 lg:hidden">
            <BrandMark size={26} />
            {/* The wordmark needs ~145px: below 400px only the mark fits beside the
                hamburger and the header controls without pushing the layout wide. */}
            <span className="hidden min-[400px]:block truncate text-[15px] font-semibold tracking-[-0.01em] text-ink">
              Astyrz<span className="text-accentInk">.</span>Compute
            </span>
          </span>
          <span className="hidden min-w-0 lg:block">
            <Breadcrumb />
          </span>

          <div className="ml-auto flex items-center gap-1.5 sm:gap-2">
            <div className="hidden md:block">
              <GlobalSearch className="w-[clamp(180px,22vw,300px)]" />
            </div>
            <button
              type="button"
              onClick={() => setMobileSearch(true)}
              aria-label="Search"
              className="grid h-10 w-10 place-items-center rounded-md text-muted transition-colors hover:bg-hover hover:text-ink md:hidden"
            >
              <Search size={17} />
            </button>
            <ThemeToggle />
            <SystemPill />
            <NotificationBell />
            {user?.role === 'admin' && (
              <span className="hidden rounded border border-accent/35 bg-accent-soft px-2 py-[2px] text-[10px] font-semibold uppercase tracking-[0.06em] text-accentInk sm:inline">
                admin
              </span>
            )}
            <AccountMenu onSignOut={() => void signOut().then(() => navigate('/login'))} />
          </div>
        </header>

        {mobileSearch && (
          <div className="fixed inset-0 z-40 bg-black/50 md:hidden" onClick={() => setMobileSearch(false)}>
            <div
              className="elevated mx-3 mt-3 rounded-lg p-2"
              onClick={(e) => e.stopPropagation()}
            >
              <GlobalSearch autoFocus onDone={() => setMobileSearch(false)} />
            </div>
          </div>
        )}

        <main className="mx-auto w-full max-w-[1440px] flex-1 px-4 py-6 sm:px-6 lg:px-8 lg:py-7">
          <PageFade id={pageKey}>{outlet}</PageFade>
        </main>

        <footer className="safe-bottom mx-auto flex w-full max-w-[1440px] flex-wrap items-center justify-between gap-2 border-t border-line px-4 py-4 text-[11.5px] text-dim sm:px-6 lg:px-8">
          <span>Astyrz Compute · control plane v1</span>
          <span>All actions are audited</span>
        </footer>
      </div>
    </div>
  )
}

// ---------------------------------------------------------------- sidebar

function Sidebar({
  items,
  isActive,
  userRole,
  onSignOut,
}: {
  items: NavItem[]
  isActive: (to: string) => boolean
  userRole?: string
  onSignOut: () => void
}) {
  return (
    <aside className="fixed inset-y-0 left-0 z-30 hidden w-[232px] flex-col border-r border-line bg-side lg:flex">
      <SidebarBody items={items} isActive={isActive} userRole={userRole} onSignOut={onSignOut} />
    </aside>
  )
}

function SidebarBody({
  items,
  isActive,
  userRole,
  onSignOut,
  onClose,
}: {
  items: NavItem[]
  isActive: (to: string) => boolean
  userRole?: string
  onSignOut: () => void
  onClose?: () => void
}) {
  const workspace = items.filter((i) => WORKSPACE.some((w) => w.to === i.to))
  const system = items.filter((i) => SYSTEM.some((s) => s.to === i.to))
  return (
    <>
      <div className="m-3 flex shrink-0 items-center justify-between rounded-xl3 border border-line bg-panel px-3.5 py-3">
        <Link to="/" className="transition-opacity hover:opacity-80" aria-label="Astyrz Compute home">
          <BrandRow size={34} />
        </Link>
        <span className="rounded-full border border-accent/30 bg-accent-soft px-1.5 py-[1px] text-[9.5px] font-semibold uppercase tracking-[0.06em] text-accentInk">
          v1
        </span>
        {onClose && (
          <button
            type="button"
            onClick={onClose}
            aria-label="Close navigation"
            className="rounded-md p-1.5 text-muted hover:bg-hover hover:text-ink"
          >
            <CloseIcon />
          </button>
        )}
      </div>

      <div className="flex-1 overflow-y-auto px-3 py-5 scroll-thin">
        <NavGroup label="Workspace" items={workspace} isActive={isActive} userRole={userRole} />
        <NavGroup label="System" items={system} isActive={isActive} userRole={userRole} />
      </div>

      <div className="shrink-0 border-t border-line p-3">
        <PlanFootnote />
        <UserChip onSignOut={onSignOut} />
      </div>
    </>
  )
}

function NavGroup({
  label,
  items,
  isActive,
  userRole,
}: {
  label: string
  items: NavItem[]
  isActive: (to: string) => boolean
  userRole?: string
}) {
  return (
    <div className="mb-6 last:mb-0">
      <div className="mb-1.5 px-3 text-[10px] font-semibold uppercase tracking-[0.12em] text-dim">
        {label}
      </div>
      <nav className="flex flex-col gap-0.5" aria-label={label}>
        {items
          .filter((i) => !(i.adminOnly && userRole !== 'admin'))
          .map((item) => (
            <NavRow key={item.to} item={item} active={isActive(item.to)} />
          ))}
      </nav>
    </div>
  )
}

function NavRow({ item, active }: { item: NavItem; active: boolean }) {
  return (
    <NavLink
      to={item.to}
      className={`group relative flex items-center gap-2.5 rounded-xl px-3 py-[10px] text-[13.5px] font-medium transition-colors duration-150 ${
        active ? 'text-accentInk' : 'text-muted hover:bg-hover hover:text-ink'
      }`}
    >
      {active && (
        <motion.span
          layoutId="nav-surface"
          transition={SPRING}
          className="absolute inset-0 rounded-lg border border-accent/25 bg-accent-soft"
        />
      )}
      <item.icon
        size={16}
        strokeWidth={1.8}
        className={`relative shrink-0 ${active ? 'text-accent' : 'text-dim group-hover:text-muted'}`}
      />
      <span className="relative truncate">{item.label}</span>
      {active && <ChevronRight size={13} className="relative ml-auto text-accent/70" />}
    </NavLink>
  )
}

function PlanFootnote() {
  const { me } = useSession()
  if (!me?.plan) return null
  return (
    <div className="mb-2 rounded-md border border-line bg-raised px-3 py-2">
      <div className="text-[10.5px] font-semibold uppercase tracking-[0.08em] text-dim">Plan</div>
      <div className="mt-0.5 truncate text-[13px] font-medium text-ink">{me.plan.name}</div>
    </div>
  )
}

function UserChip({ onSignOut }: { onSignOut: () => void }) {
  const { user } = useSession()
  if (!user) return null
  const initials = (user.display_name || user.email).slice(0, 2).toUpperCase()
  return (
    <div className="flex items-center gap-2.5 rounded-md border border-line bg-panel p-2">
      <span className="grid h-8 w-8 shrink-0 place-items-center rounded-md bg-accent-soft text-[11.5px] font-semibold text-accentInk">
        {initials}
      </span>
      <div className="min-w-0 flex-1">
        <div className="truncate text-[12.5px] font-medium text-ink">
          {user.display_name || user.email}
        </div>
        <div className="truncate text-[11.5px] text-dim">{user.email}</div>
      </div>
      <button
        onClick={onSignOut}
        title="Sign out"
        aria-label="Sign out"
        className="rounded p-1.5 text-dim transition-colors hover:bg-bad/10 hover:text-bad"
      >
        <LogOut size={14} />
      </button>
    </div>
  )
}

// ---------------------------------------------------------------- header chrome

function SystemPill() {
  // Reflects the API's own readiness rather than inventing an uptime number.
  const [ok, setOk] = useState<boolean | null>(null)
  useEffect(() => {
    let alive = true
    const check = () =>
      fetch('/api/v1/ready')
        .then((r) => r.ok)
        .catch(() => false)
        .then((v) => alive && setOk(v))
    void check()
    const t = setInterval(check, 30000)
    return () => {
      alive = false
      clearInterval(t)
    }
  }, [])

  const label = ok === null ? 'Checking' : ok ? 'Operational' : 'Degraded'
  return (
    <span
      className="hidden items-center gap-1.5 rounded border border-line bg-panel px-2 py-1 text-[11px] font-medium text-muted sm:inline-flex"
      title="Control plane readiness"
    >
      <span
        className={`h-1.5 w-1.5 rounded-full ${
          ok === null ? 'bg-dim' : ok ? 'bg-ok' : 'bg-bad'
        } ${ok ? 'pulse-ok' : ''}`}
      />
      {label}
    </span>
  )
}

function Breadcrumb() {
  const location = useLocation()
  const segments = location.pathname.split('/').filter(Boolean)
  const isUuid = (p: string) => /^[0-9a-f]{8}-[0-9a-f]{4}-/i.test(p)

  const crumbs: Array<{ label: string; to: string }> = []
  let acc = ''
  if (segments.length === 0) {
    crumbs.push({ label: 'Overview', to: '/' })
  } else if (segments[0] === 'servers') {
    crumbs.push({ label: 'Servers', to: '/servers' })
    if (segments[1]) {
      const isServerDetail = segments.length > 1
      if (isServerDetail) {
        crumbs.push({ label: 'Server', to: `/servers/${segments[1]}` })
      }
      if (segments[2]) {
        crumbs.push({
          label: PAGE_LABELS[segments[2]] ?? pretty(segments[2]),
          to: location.pathname,
        })
      }
    }
  } else {
    for (const p of segments) {
      acc += `/${p}`
      if (isUuid(p)) continue
      crumbs.push({ label: PAGE_LABELS[p] ?? pretty(p), to: acc })
    }
  }

  return (
    <nav aria-label="Breadcrumb" className="flex min-w-0 items-center gap-1.5 text-[12.5px]">
      {crumbs.map((c, i) => (
        <span key={`${c.label}-${i}`} className="flex min-w-0 items-center gap-1.5">
          {i > 0 && <ChevronRight size={12} className="shrink-0 text-dim/60" />}
          {i === crumbs.length - 1 ? (
            <span className="truncate font-medium text-ink">{c.label}</span>
          ) : (
            <Link to={c.to} className="truncate text-muted transition-colors hover:text-ink">
              {c.label}
            </Link>
          )}
        </span>
      ))}
    </nav>
  )
}

function pretty(s: string) {
  return s.replace(/-/g, ' ').replace(/^\w/, (c) => c.toUpperCase())
}

// ---------------------------------------------------------------- search

type SearchTarget = { label: string; hint: string; to: string; icon: typeof Server }

const QUICK_SEARCHES: SearchTarget[] = [
  { label: 'Overview', hint: 'Dashboard', to: '/', icon: LayoutDashboard },
  { label: 'Servers', hint: 'All virtual machines', to: '/servers', icon: Server },
  { label: 'Activity', hint: 'Operations and tasks', to: '/activity', icon: Activity },
  { label: 'Billing', hint: 'Invoices and payments', to: '/billing', icon: CreditCard },
  { label: 'Support', hint: 'Tickets', to: '/support', icon: LifeBuoy },
  { label: 'Account settings', hint: 'Profile and security', to: '/account', icon: Settings },
]

function GlobalSearch({
  className = '',
  autoFocus,
  onDone,
}: {
  className?: string
  autoFocus?: boolean
  onDone?: () => void
}) {
  const { user } = useSession()
  const navigate = useNavigate()
  const [query, setQuery] = useState('')
  const [open, setOpen] = useState(false)
  const [vms, setVms] = useState<Vm[]>([])
  const [loading, setLoading] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLInputElement>(null)
  const scope = user?.role === 'admin' ? 'all' : 'mine'

  useEffect(() => {
    if (autoFocus) window.setTimeout(() => input.current?.focus(), 40)
  }, [autoFocus])

  useEffect(() => {
    if (!open) return
    const onDoc = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', onDoc)
    return () => document.removeEventListener('mousedown', onDoc)
  }, [open])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = document.activeElement
      const typing =
        el instanceof HTMLInputElement ||
        el instanceof HTMLTextAreaElement ||
        el instanceof HTMLSelectElement
      if (e.key === '/' && !typing) {
        e.preventDefault()
        input.current?.focus()
        input.current?.select()
        setOpen(true)
      }
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [])

  useEffect(() => {
    const q = query.trim()
    if (q.length < 2) {
      setVms([])
      setLoading(false)
      return
    }
    let alive = true
    setLoading(true)
    const t = window.setTimeout(() => {
      api
        .get<VmList>(`/vms?scope=${scope}&q=${encodeURIComponent(q)}&limit=6`)
        .then((r) => alive && setVms(r.vms))
        .catch(() => alive && setVms([]))
        .finally(() => alive && setLoading(false))
    }, 220)
    return () => {
      alive = false
      window.clearTimeout(t)
    }
  }, [query, scope])

  const pages = useMemo(() => {
    const q = query.trim().toLowerCase()
    const allowed = QUICK_SEARCHES.filter(
      (p) => !(p.to.startsWith('/admin') && user?.role !== 'admin'),
    )
    if (!q) return allowed.slice(0, 5)
    return allowed.filter((p) => `${p.label} ${p.hint}`.toLowerCase().includes(q)).slice(0, 5)
  }, [query, user?.role])

  function go(to: string) {
    setOpen(false)
    setQuery('')
    onDone?.()
    navigate(to)
  }

  return (
    <div ref={box} className={`relative ${className}`}>
      <div className="relative">
        <Search
          size={15}
          className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-dim"
        />
        <input
          ref={input}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value)
            setOpen(true)
          }}
          onFocus={() => setOpen(true)}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              setOpen(false)
              input.current?.blur()
            }
            if (e.key === 'Enter') {
              if (vms[0]) go(`/servers/${vms[0].id}`)
              else if (pages[0]) go(pages[0].to)
            }
          }}
          placeholder="Search servers and pages"
          aria-label="Search servers and pages"
          className="h-9 w-full rounded-md border border-line-strong bg-panel pl-9 pr-12 text-[13px] text-ink placeholder:text-dim transition-[border-color,box-shadow] hover:border-line-strong focus:border-accent focus:outline-none focus:ring-2 focus:ring-accent/25"
        />
        <kbd className="pointer-events-none absolute right-2.5 top-1/2 hidden -translate-y-1/2 rounded border border-line bg-panel px-1.5 py-0.5 font-mono text-[10px] text-dim sm:block">
          /
        </kbd>
      </div>

      <AnimatePresence>
        {open && (
          <motion.div
            initial={{ opacity: 0, y: -4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.13 }}
            className="elevated absolute right-0 top-[42px] z-50 w-[min(92vw,380px)] overflow-hidden rounded-lg"
          >
            {query.trim().length >= 2 && (
              <div className="border-b border-line">
                <div className="flex items-center justify-between px-3 pt-2.5 pb-1">
                  <span className="text-[10.5px] font-semibold uppercase tracking-[0.08em] text-dim">
                    Servers
                  </span>
                  {loading && <span className="text-[11px] text-dim">Searching…</span>}
                </div>
                {vms.length === 0 ? (
                  <p className="px-3 pb-3 pt-1 text-[12.5px] text-muted">
                    {loading ? 'Looking up the fleet…' : 'No servers match.'}
                  </p>
                ) : (
                  <ul className="pb-1">
                    {vms.map((vm) => (
                      <li key={vm.id}>
                        <button
                          type="button"
                          onClick={() => go(`/servers/${vm.id}`)}
                          className="flex w-full items-center gap-2.5 px-3 py-2 text-left transition-colors hover:bg-hover"
                        >
                          <span className="grid h-7 w-7 shrink-0 place-items-center rounded border border-line bg-raised text-muted">
                            <Server size={13} />
                          </span>
                          <span className="min-w-0 flex-1">
                            <span className="block truncate text-[13px] font-medium text-ink">
                              {vm.name}
                            </span>
                            <span className="block truncate text-[11.5px] text-dim">
                              #{vm.vmid} · {vm.node ?? 'unassigned'} · {vm.state}
                            </span>
                          </span>
                          <span
                            className={`h-1.5 w-1.5 shrink-0 rounded-full ${
                              vm.state === 'running' ? 'bg-ok' : 'bg-dim'
                            }`}
                          />
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            )}

            <div>
              <div className="px-3 pt-2.5 pb-1 text-[10.5px] font-semibold uppercase tracking-[0.08em] text-dim">
                Pages
              </div>
              <ul className="pb-1">
                {pages.map((p) => (
                  <li key={p.to}>
                    <button
                      type="button"
                      onClick={() => go(p.to)}
                      className="flex w-full items-center gap-2.5 px-3 py-2 text-left transition-colors hover:bg-hover"
                    >
                      <span className="grid h-7 w-7 shrink-0 place-items-center rounded border border-line bg-raised text-muted">
                        <p.icon size={13} />
                      </span>
                      <span className="min-w-0">
                        <span className="block truncate text-[13px] font-medium text-ink">
                          {p.label}
                        </span>
                        <span className="block truncate text-[11.5px] text-dim">{p.hint}</span>
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  )
}

// ---------------------------------------------------------------- account menu

function AccountMenu({ onSignOut }: { onSignOut: () => void }) {
  const { user, me } = useSession()
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  const navigate = useNavigate()

  useEffect(() => {
    if (!open) return
    const onDoc = (e: MouseEvent) => {
      if (box.current && !box.current.contains(e.target as Node)) setOpen(false)
    }
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    document.addEventListener('mousedown', onDoc)
    window.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onDoc)
      window.removeEventListener('keydown', onKey)
    }
  }, [open])

  if (!user) return null
  const label = user.display_name || user.email
  const initials = label.slice(0, 2).toUpperCase()

  function go(to: string) {
    setOpen(false)
    navigate(to)
  }

  return (
    <div className="relative" ref={box}>
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        aria-label="Account menu"
        aria-expanded={open}
        className="flex h-9 items-center gap-2 rounded-md border border-transparent px-1 transition-colors hover:border-line hover:bg-raised"
      >
        <span className="grid h-7 w-7 place-items-center rounded-md bg-accent-soft text-[11px] font-semibold text-accentInk">
          {initials}
        </span>
        <span className="hidden max-w-[130px] truncate text-[12.5px] font-medium text-ink xl:block">
          {label}
        </span>
        <ChevronRight
          size={13}
          className={`hidden text-dim transition-transform xl:block ${open ? 'rotate-90' : ''}`}
        />
      </button>

      <AnimatePresence>
        {open && (
          <motion.div
            initial={{ opacity: 0, y: -4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.13 }}
            className="elevated absolute right-0 top-[44px] z-50 w-[248px] overflow-hidden rounded-lg"
          >
            <div className="border-b border-line px-3.5 py-3">
              <div className="truncate text-[13px] font-medium text-ink">{label}</div>
              <div className="truncate text-[11.5px] text-muted">{user.email}</div>
              <div className="mt-2 flex items-center gap-1.5">
                <span className="rounded border border-line bg-raised px-1.5 py-[1px] text-[10px] font-semibold uppercase tracking-[0.06em] text-muted">
                  {user.role}
                </span>
                {me?.plan && (
                  <span className="truncate text-[11px] text-dim">{me.plan.name}</span>
                )}
              </div>
            </div>
            <div className="p-1">
              {[
                { label: 'Account settings', to: '/account', icon: UserRound },
                { label: 'Billing', to: '/billing', icon: CreditCard },
                { label: 'Support', to: '/support', icon: LifeBuoy },
              ].map((i) => (
                <button
                  key={i.to}
                  type="button"
                  onClick={() => go(i.to)}
                  className="flex w-full items-center gap-2.5 rounded px-2.5 py-2 text-left text-[13px] text-muted transition-colors hover:bg-hover hover:text-ink"
                >
                  <i.icon size={14} className="text-dim" />
                  {i.label}
                </button>
              ))}
            </div>
            <div className="border-t border-line p-1">
              <button
                type="button"
                onClick={() => {
                  setOpen(false)
                  onSignOut()
                }}
                className="flex w-full items-center gap-2.5 rounded px-2.5 py-2 text-left text-[13px] text-muted transition-colors hover:bg-bad/10 hover:text-bad"
              >
                <LogOut size={14} />
                Sign out
              </button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  )
}

// ---------------------------------------------------------------- icons

function MenuIcon() {
  return (
    <svg width="18" height="14" viewBox="0 0 18 14" fill="none" aria-hidden="true">
      <path d="M1 1h16M1 7h16M1 13h16" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function CloseIcon() {
  return (
    <svg width="15" height="15" viewBox="0 0 15 15" fill="none" aria-hidden="true">
      <path d="M2 2l11 11M13 2L2 13" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  )
}

// Static brand mark is imported here so the sidebar keeps working if BrandRow changes.
export { BrandMark }

/** One tap between the dark (default) and light palettes; the choice is remembered. */
function ThemeToggle() {
  const { theme, toggle } = useTheme()
  const dark = theme === 'dark'
  return (
    <button
      type="button"
      onClick={toggle}
      aria-label={dark ? 'Switch to light theme' : 'Switch to dark theme'}
      title={dark ? 'Light mode' : 'Dark mode'}
      className="grid h-10 w-10 place-items-center rounded-md text-muted transition-colors hover:bg-hover hover:text-ink"
    >
      {dark ? <Sun size={17} /> : <Moon size={17} />}
    </button>
  )
}
