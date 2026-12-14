import { useEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { NavLink, useLocation, useNavigate } from 'react-router-dom'
import {
  Activity, Archive, Bell, ChevronsLeft, ChevronsRight, CircleDollarSign, Command, Database, Gauge,
  HardDrive, LayoutDashboard, LogOut, Menu, Network, Search, Server as ServerIcon, Settings, Shield,
  Sparkles, UserRound, X,
} from 'lucide-react'
import { useAuth } from '../lib/session'
import { useFleet } from '../lib/fleet'
import { useToast } from './Toasts'
import { Button, StateBadge } from './ui'

interface NavItem {
  to: string
  label: string
  icon: ReactNode
  admin?: boolean
}

const PLATFORM: NavItem[] = [
  { to: '/', label: 'Overview', icon: <LayoutDashboard size={16} /> },
  { to: '/servers', label: 'Servers', icon: <ServerIcon size={16} /> },
  { to: '/vps', label: 'VPS / VDS', icon: <Sparkles size={16} /> },
]

const INFRA: NavItem[] = [
  { to: '/databases', label: 'Databases', icon: <Database size={16} /> },
  { to: '/networking', label: 'Networking', icon: <Network size={16} /> },
  { to: '/storage', label: 'Storage', icon: <HardDrive size={16} /> },
  { to: '/backups', label: 'Backups', icon: <Archive size={16} /> },
]

const ORG: NavItem[] = [
  { to: '/activity', label: 'Activity', icon: <Activity size={16} /> },
  { to: '/billing', label: 'Billing', icon: <CircleDollarSign size={16} /> },
  { to: '/account', label: 'Account Settings', icon: <Settings size={16} /> },
]

const PAGES = [...PLATFORM, ...INFRA, ...ORG, { to: '/admin', label: 'Administration', icon: <Shield size={16} /> }]

function NavGroup({ label, items, collapsed, onNavigate }: { label: string; items: NavItem[]; collapsed: boolean; onNavigate: () => void }) {
  return (
    <div className="nav-group">
      {!collapsed ? <div className="nav-label">{label}</div> : <div className="nav-rule" />}
      <nav>
        {items.map((item) => (
          <NavLink
            key={item.to}
            to={item.to}
            end={item.to === '/'}
            onClick={onNavigate}
            className={({ isActive }) => `nav-item ${isActive ? 'active' : ''}`}
            title={collapsed ? item.label : undefined}
          >
            <span className="nav-icon">{item.icon}</span>
            {!collapsed ? <span>{item.label}</span> : null}
          </NavLink>
        ))}
      </nav>
    </div>
  )
}

function SearchPalette({ open, onClose, onNavigate }: { open: boolean; onClose: () => void; onNavigate: (to: string) => void }) {
  const { servers } = useFleet()
  const [query, setQuery] = useState('')
  const [index, setIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (!open) return
    setQuery('')
    setIndex(0)
    window.setTimeout(() => inputRef.current?.focus(), 20)
  }, [open])

  const results = useMemo(() => {
    const q = query.trim().toLowerCase()
    const pages = PAGES.filter((p) => !q || p.label.toLowerCase().includes(q)).map((p) => ({ kind: 'Page', label: p.label, to: p.to, meta: '' }))
    const srv = servers
      .filter((s) => !q || [s.name, s.hostname, s.ip || '', String(s.vmid), s.id].some((v) => v.toLowerCase().includes(q)))
      .map((s) => ({ kind: 'Server', label: s.name, to: `/servers/${s.id}/overview`, meta: `VM ${s.vmid}${s.ip ? ` · ${s.ip}` : ''}` }))
    return [...srv.slice(0, 8), ...pages.slice(0, 6)]
  }, [query, servers])

  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        setIndex((i) => Math.min(results.length - 1, i + 1))
      }
      if (e.key === 'ArrowUp') {
        e.preventDefault()
        setIndex((i) => Math.max(0, i - 1))
      }
      if (e.key === 'Enter' && results[index]) {
        onNavigate(results[index].to)
        onClose()
      }
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [open, results, index, onNavigate, onClose])

  if (!open) return null
  return (
    <div className="overlay palette-overlay" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose() }}>
      <div className="palette" role="dialog" aria-modal="true" aria-label="Search">
        <div className="palette-input">
          <Search size={16} />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => { setQuery(e.target.value); setIndex(0) }}
            placeholder="Search servers, VM IDs, IPs, pages…"
            aria-label="Search"
          />
          <kbd>esc</kbd>
        </div>
        <div className="palette-results">
          {results.length === 0 ? <div className="palette-empty">No matches.</div> : null}
          {results.map((r, i) => (
            <button
              key={`${r.kind}-${r.to}-${r.label}`}
              className={`palette-item ${i === index ? 'active' : ''}`}
              onMouseEnter={() => setIndex(i)}
              onClick={() => { onNavigate(r.to); onClose() }}
            >
              <span className="palette-kind">{r.kind}</span>
              <span className="palette-label">{r.label}</span>
              <span className="palette-meta">{r.meta}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  )
}

function Notifications({ open, onClose }: { open: boolean; onClose: () => void }) {
  if (!open) return null
  return (
    <div className="popover" onMouseLeave={onClose}>
      <header>
        <strong>Notifications</strong>
        <button className="icon-btn" onClick={onClose} aria-label="Close"><X size={14} /></button>
      </header>
      <div className="popover-empty">
        <Bell size={18} />
        <p>No notifications</p>
        <span>Persistent notifications arrive with the Rust event stream. This deployment does not emit them yet, so nothing is shown rather than a stand-in.</span>
      </div>
    </div>
  )
}

function ProfileMenu({ open, onClose, onLogout }: { open: boolean; onClose: () => void; onLogout: () => void }) {
  const { user } = useAuth()
  const navigate = useNavigate()
  if (!open || !user) return null
  return (
    <div className="popover profile-pop" onMouseLeave={onClose}>
      <div className="profile-head">
        <div className="avatar">{(user.name || user.email).slice(0, 2).toUpperCase()}</div>
        <div>
          <strong>{user.name}</strong>
          <span>{user.email}</span>
          <em>{user.root_admin ? 'Administrator' : 'Customer'}</em>
        </div>
      </div>
      <button className="menu-row" onClick={() => { navigate('/account'); onClose() }}><UserRound size={14} /> Account settings</button>
      {user.root_admin ? <button className="menu-row" onClick={() => { navigate('/admin'); onClose() }}><Shield size={14} /> Administration</button> : null}
      <a className="menu-row" href="/" target="_self"><ServerIcon size={14} /> Legacy panel</a>
      <button className="menu-row danger" onClick={onLogout}><LogOut size={14} /> Sign out</button>
    </div>
  )
}

export default function Shell({ children }: { children: ReactNode }) {
  const { user, logout } = useAuth()
  const { push } = useToast()
  const location = useLocation()
  const navigate = useNavigate()
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem('astyrz.collapsed') === '1')
  const [drawer, setDrawer] = useState(false)
  const [palette, setPalette] = useState(false)
  const [bell, setBell] = useState(false)
  const [profile, setProfile] = useState(false)
  const { servers } = useFleet()

  useEffect(() => {
    localStorage.setItem('astyrz.collapsed', collapsed ? '1' : '0')
  }, [collapsed])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setPalette(true)
      }
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [])

  useEffect(() => {
    setDrawer(false)
    setProfile(false)
    setBell(false)
  }, [location.pathname])

  const section = useMemo(() => {
    const path = location.pathname
    const found = PAGES.find((p) => (p.to === '/' ? path === '/' : path.startsWith(p.to)))
    if (path.startsWith('/servers/')) return 'Server'
    return found?.label ?? 'Overview'
  }, [location.pathname])

  const onLogout = async () => {
    try {
      await logout()
      push('Signed out', 'Your session has been closed.', 'ok')
    } catch {
      push('Sign out failed', 'The session could not be closed. Try again.', 'err')
    }
  }

  const go = (to: string) => navigate(to)

  return (
    <div className={`shell ${collapsed ? 'collapsed' : ''} ${drawer ? 'drawer-open' : ''}`}>
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark" aria-hidden="true"><span /><span /><span /></div>
          {!collapsed ? (
            <div className="brand-text">
              <strong>ASTYRZ</strong>
              <span>Control Plane</span>
            </div>
          ) : null}
          <button className="collapse-btn" onClick={() => setCollapsed((c) => !c)} title={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}>
            {collapsed ? <ChevronsRight size={14} /> : <ChevronsLeft size={14} />}
          </button>
        </div>

        <div className="sidebar-scroll">
          <NavGroup label="Platform" items={PLATFORM} collapsed={collapsed} onNavigate={() => setDrawer(false)} />
          <NavGroup label="Infrastructure" items={INFRA} collapsed={collapsed} onNavigate={() => setDrawer(false)} />
          <NavGroup label="Organisation" items={ORG} collapsed={collapsed} onNavigate={() => setDrawer(false)} />
          {user?.root_admin ? <NavGroup label="Admin" items={[{ to: '/admin', label: 'Administration', icon: <Shield size={16} /> }]} collapsed={collapsed} onNavigate={() => setDrawer(false)} /> : null}
        </div>

        <div className="sidebar-foot">
          {!collapsed ? (
            <div className="fleet-mini">
              <span className="nav-label">Fleet</span>
              <div><strong>{servers.filter((s) => s.state === 'running').length}</strong> running <span>/ {servers.length}</span></div>
            </div>
          ) : null}
          {!collapsed ? <div className="build-tag">Astyrz UI · v1</div> : null}
        </div>
      </aside>

      {drawer ? <button className="scrim" aria-label="Close navigation" onClick={() => setDrawer(false)} /> : null}

      <div className="main">
        <header className="topbar">
          <div className="topbar-left">
            <button className="icon-btn only-mobile" onClick={() => setDrawer(true)} aria-label="Open navigation"><Menu size={18} /></button>
            <div className="crumb">
              <span>Astyrz</span>
              <i>/</i>
              <strong>{section}</strong>
            </div>
          </div>
          <div className="topbar-right">
            <button className="search-trigger" onClick={() => setPalette(true)}>
              <Search size={15} />
              <span>Search</span>
              <kbd><Command size={11} />K</kbd>
            </button>
            <div className="popover-wrap">
              <button className="icon-btn" onClick={() => { setBell((v) => !v); setProfile(false) }} aria-label="Notifications"><Bell size={17} /></button>
              <Notifications open={bell} onClose={() => setBell(false)} />
            </div>
            <div className="popover-wrap">
              <button className="avatar-btn" onClick={() => { setProfile((v) => !v); setBell(false) }} aria-label="Account menu">
                <span className="avatar small">{(user?.name || user?.email || 'A').slice(0, 2).toUpperCase()}</span>
              </button>
              <ProfileMenu open={profile} onClose={() => setProfile(false)} onLogout={onLogout} />
            </div>
          </div>
        </header>

        <main className="content">{children}</main>

        <footer className="foot">
          <span>Astyrz Compute · control plane</span>
          <span className="foot-meta">
            <Gauge size={12} /> {servers.length} servers · {user?.root_admin ? 'administrator' : 'customer'} session
          </span>
        </footer>
      </div>

      <SearchPalette open={palette} onClose={() => setPalette(false)} onNavigate={go} />
      {drawer ? (
        <button className="drawer-close" onClick={() => setDrawer(false)} aria-label="Close navigation"><X size={18} /></button>
      ) : null}
    </div>
  )
}

export function ServerPicker({ value, onChange, label = 'Server' }: { value: string; onChange: (id: string) => void; label?: string }) {
  const { servers } = useFleet()
  return (
    <label className="field inline-field">
      <span className="field-label">{label}</span>
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">Select a server…</option>
        {servers.map((s) => (
          <option key={s.id} value={s.id}>{s.name} · VM {s.vmid}</option>
        ))}
      </select>
    </label>
  )
}

export function ServerChip({ id }: { id: string }) {
  const { servers } = useFleet()
  const server = servers.find((s) => s.id === id)
  if (!server) return <span className="muted">—</span>
  return <span className="server-chip"><StateBadge state={server.state} /> {server.name}</span>
}

export { Button }
