import { useState } from 'react'
import { Link, Navigate, useNavigate, useParams } from 'react-router-dom'
import {
  ChevronLeft, ExternalLink, HardDrive, MemoryStick, Play, Power, RotateCw, Square, Terminal, XCircle,
} from 'lucide-react'
import { useFleet, useServer } from '../lib/fleet'
import { power, serverDetail } from '../lib/api'
import { useApi } from '../lib/hooks'
import { bytes, gib, percent, uptime } from '../lib/format'
import { useToast } from '../components/Toasts'
import { Bar, Button, Card, CardHeader, EmptyState, ErrorState, InlineNote, Modal, PageHeader, Skeleton, StateBadge } from '../components/ui'
import ConsoleTab from './server/ConsoleTab'
import StartupTab from './server/StartupTab'
import NetworkTab from './server/NetworkTab'
import BackupsTab from './server/BackupsTab'
import SettingsTab from './server/SettingsTab'
import UnavailableTab from './server/UnavailableTab'

const TABS = [
  ['overview', 'Overview'],
  ['console', 'Console'],
  ['files', 'Files'],
  ['startup', 'Startup'],
  ['resources', 'Resources'],
  ['backups', 'Backups'],
  ['schedules', 'Schedules'],
  ['databases', 'Databases'],
  ['allocations', 'Allocations'],
  ['network', 'Network'],
  ['settings', 'Settings'],
] as const

type TabKey = (typeof TABS)[number][0]

export default function ServerDetail() {
  const { id, tab } = useParams()
  const navigate = useNavigate()
  const { loading } = useFleet()
  const server = useServer(id)
  const { push } = useToast()
  const [busy, setBusy] = useState('')
  const [killOpen, setKillOpen] = useState(false)
  const active = (TABS.find(([key]) => key === tab)?.[0] ?? 'overview') as TabKey

  if (!server) {
    if (loading) {
      return (
        <div className="stack">
          <Skeleton h={24} w="30%" /><Skeleton h={12} w="55%" />
          <div className="stats grid" style={{ marginTop: 12 }}>{Array.from({ length: 4 }).map((_, i) => <div className="stat" key={i}><Skeleton h={12} w="40%" /><Skeleton h={26} w="50%" /></div>)}</div>
          <Skeleton h={220} />
        </div>
      )
    }
    return (
      <Card>
        <EmptyState
          icon={<XCircle size={18} />}
          title="Server not found"
          body="This server does not exist, or it belongs to another account. The panel returns the same answer for both cases."
          action={<Link className="btn btn-secondary btn-sm" to="/servers">Back to servers</Link>}
        />
      </Card>
    )
  }

  const doPower = async (action: 'start' | 'shutdown' | 'restart' | 'kill') => {
    setBusy(action)
    try {
      await power(server.id, action)
      push('Command sent', `${action} accepted. State refreshes automatically.`, 'ok')
      setKillOpen(false)
      window.setTimeout(() => window.location.reload(), 1500)
    } catch (err) {
      push('Command failed', err instanceof Error ? err.message : 'The node rejected the command.', 'err')
    } finally {
      setBusy('')
    }
  }

  const running = server.state === 'running'

  return (
    <>
      <div className="row" style={{ marginBottom: 12 }}>
        <Link to="/servers" className="btn btn-ghost btn-sm"><ChevronLeft size={13} /> Servers</Link>
      </div>

      <div className="detail-head">
        <div className="detail-title">
          <h1>{server.name} <StateBadge state={server.stateKnown ? server.state : 'unknown'} /></h1>
          <div className="detail-sub">
            <span className="mono">VM {server.vmid}</span>
            <span className="mono">ID {server.id}</span>
            <span>IP {server.ip ?? 'unassigned'}</span>
            <span>{server.hostname || 'no hostname'}</span>
            <span>node {server.nodeId}</span>
            {server.uptime ? <span>up {uptime(server.uptime)}</span> : null}
          </div>
        </div>
        <div className="detail-actions">
          <Link className="btn btn-secondary btn-sm" to={`/servers/${server.id}/console`}><Terminal size={13} /> Console</Link>
          {running ? (
            <>
              <Button size="sm" onClick={() => doPower('restart')} loading={busy === 'restart'}><RotateCw size={13} /> Restart</Button>
              <Button size="sm" onClick={() => doPower('shutdown')} loading={busy === 'shutdown'}><Square size={12} /> Shut down</Button>
              <Button size="sm" variant="danger" onClick={() => setKillOpen(true)} disabled={busy !== ''}><Power size={13} /> Force off</Button>
            </>
          ) : (
            <Button size="sm" variant="primary" onClick={() => doPower('start')} loading={busy === 'start'} disabled={!server.stateKnown}><Play size={13} /> Start</Button>
          )}
          <a className="btn btn-ghost btn-sm" href={`/server/${server.id}`}>Legacy <ExternalLink size={12} /></a>
        </div>
      </div>

      <div className="tabbar" role="tablist">
        {TABS.map(([key, label]) => (
          <Link key={key} role="tab" aria-selected={active === key} className={`tab ${active === key ? 'active' : ''}`} to={`/servers/${server.id}/${key}`}>{label}</Link>
        ))}
      </div>

      {active === 'overview' ? <OverviewTab server={server} /> : null}
      {active === 'console' ? <ConsoleTab server={server} /> : null}
      {active === 'startup' ? <StartupTab server={server} /> : null}
      {active === 'resources' ? <ResourcesTab server={server} /> : null}
      {active === 'backups' ? <BackupsTab server={server} /> : null}
      {active === 'network' ? <NetworkTab server={server} /> : null}
      {active === 'settings' ? <SettingsTab server={server} /> : null}
      {active === 'allocations' ? <AllocationsTab server={server} /> : null}
      {active === 'files' ? (
        <UnavailableTab
          title="File manager is not available on this deployment"
          body="The panel exposes no file API and no guest agent is configured for this node. Files cannot be listed, edited or uploaded from here."
          detail="This is a real capability gap, not a loading state. Nothing is mocked. Server-scoped file operations require an authenticated agent with a path jail and an audit trail, which the current backend does not have."
        />
      ) : null}
      {active === 'schedules' ? (
        <UnavailableTab
          title="No scheduled tasks are configured"
          body="The current backend has no scheduler model for per-server tasks, so there is nothing to list and no task can be created."
          detail="Creating schedules needs a job model, execution locking and an audit trail. These are planned for the Rust worker service, not fabricated in the interface."
        />
      ) : null}
      {active === 'databases' ? (
        <UnavailableTab
          title="Managed databases are not part of this deployment"
          body="No database instances are provisioned for this server, and the panel has no database API or credentials vault."
          detail="A database surface requires a provisioning model and a secret store. Until those exist, this page stays empty rather than showing invented instances."
        />
      ) : null}

      <Modal
        open={killOpen}
        onClose={() => setKillOpen(false)}
        title="Force power off"
        footer={<><Button size="sm" onClick={() => setKillOpen(false)}>Cancel</Button><Button size="sm" variant="danger" onClick={() => doPower('kill')} loading={busy === 'kill'}>Force off</Button></>}
      >
        <p style={{ fontSize: 12.5 }}>This is equivalent to pulling the plug on <strong>{server.name}</strong>. The guest operating system will not shut down cleanly and unsaved data can be lost.</p>
      </Modal>
    </>
  )
}

function LiveCard({ server }: { server: NonNullable<ReturnType<typeof useServer>> }) {
  const memPct = server.memoryUsed !== null ? percent(server.memoryUsed, server.memory) : 0
  const cpu = server.cpuUsed
  return (
    <Card>
      <CardHeader
        title="Live state"
        sub={server.stateKnown ? `Read from Proxmox · uptime ${uptime(server.uptime)}` : 'The node did not return a state sample'}
        action={<StateBadge state={server.stateKnown ? server.state : 'unknown'} />}
      />
      {!server.stateKnown ? (
        <InlineNote tone="warn">Live metrics are unavailable. The panel will not substitute allocation for usage.</InlineNote>
      ) : (
        <div className="stack">
          <div className="res-line">
            <div className="res-head"><span>CPU</span><strong>{cpu === null ? '—' : `${Math.round(cpu)}%`}</strong></div>
            <Bar value={cpu ?? 0} label="CPU" />
          </div>
          <div className="res-line">
            <div className="res-head"><span>Memory</span><strong>{server.memoryUsed === null ? '—' : `${bytes(server.memoryUsed)} / ${gib(server.memory)}`}</strong></div>
            <Bar value={memPct} label="Memory" />
          </div>
          <div className="row" style={{ color: 'var(--muted)', fontSize: 11.5, marginTop: 2 }}>
            <span><MemoryStick size={12} /> {memPct}% of allocation</span>
            <span>·</span>
            <span>{server.cpu} vCPU</span>
          </div>
        </div>
      )}
    </Card>
  )
}

function OverviewTab({ server }: { server: NonNullable<ReturnType<typeof useServer>> }) {
  return (
    <div className="split">
      <div className="stack">
        <LiveCard server={server} />
        <Card>
          <CardHeader title="Allocation" sub="Assigned limits, not measured usage" />
          <div className="stack">
            <div className="res-line">
              <div className="res-head"><span>Memory</span><strong>{gib(server.memory)}</strong></div>
              <Bar value={0} />
            </div>
            <div className="res-line">
              <div className="res-head"><span>Disk</span><strong>{gib(server.disk)}</strong></div>
              <Bar value={0} />
            </div>
            <div className="res-line">
              <div className="res-head"><span>Bandwidth used</span><strong>{bytes(server.bandwidthUsed)}{server.bandwidthLimit ? ` / ${bytes(server.bandwidthLimit)}` : ''}</strong></div>
              <Bar value={server.bandwidthLimit ? percent(server.bandwidthUsed, server.bandwidthLimit) : 0} />
            </div>
          </div>
        </Card>
      </div>
      <div className="stack">
        <Card>
          <CardHeader title="Addresses" />
          {server.addresses.length === 0 ? (
            <p className="muted" style={{ fontSize: 12 }}>No address is assigned in the panel database.</p>
          ) : (
            <dl className="kv">
              {server.addresses.map((a) => (
                <>
                  <dt key={`${a.address}-a`}>IPv4</dt>
                  <dd key={`${a.address}-b`} className="mono">{a.address}/{a.cidr}</dd>
                  <dt key={`${a.address}-c`}>Gateway</dt>
                  <dd key={`${a.address}-d`} className="mono">{a.gateway}</dd>
                  <dt key={`${a.address}-e`}>MAC</dt>
                  <dd key={`${a.address}-f`} className="mono">{a.mac_address}</dd>
                </>
              ))}
            </dl>
          )}
        </Card>
        <Card>
          <CardHeader title="Quick actions" />
          <div className="stack" style={{ gap: 6 }}>
            <Link className="menu-row" to={`/servers/${server.id}/console`}><Terminal size={14} /> Open console</Link>
            <Link className="menu-row" to={`/servers/${server.id}/backups`}><HardDrive size={14} /> Backups</Link>
            <Link className="menu-row" to={`/servers/${server.id}/network`}><Power size={14} /> Network settings</Link>
            <a className="menu-row" href={`/server/${server.id}/settings`}><ExternalLink size={14} /> Legacy settings</a>
          </div>
        </Card>
      </div>
    </div>
  )
}

function ResourcesTab({ server }: { server: NonNullable<ReturnType<typeof useServer>> }) {
  const memPct = server.memoryUsed !== null ? percent(server.memoryUsed, server.memory) : 0
  return (
    <div className="stack">
      <div className="grid stats">
        <Card><CardHeader title="CPU" sub="Live, from the node" /><div className="stat-value" style={{ fontSize: 28 }}>{server.cpuUsed === null ? '—' : `${Math.round(server.cpuUsed)}%`}</div><Bar value={server.cpuUsed ?? 0} /></Card>
        <Card><CardHeader title="Memory" sub={`${gib(server.memory)} allocated`} /><div className="stat-value" style={{ fontSize: 28 }}>{server.memoryUsed === null ? '—' : `${memPct}%`}</div><Bar value={memPct} /></Card>
        <Card><CardHeader title="Disk" sub="Allocated" /><div className="stat-value" style={{ fontSize: 28 }}>{gib(server.disk)}</div><p className="muted" style={{ fontSize: 11 }}>Guest filesystem usage is not sampled.</p></Card>
        <Card><CardHeader title="Uptime" sub="Current boot" /><div className="stat-value" style={{ fontSize: 28 }}>{uptime(server.uptime)}</div><p className="muted" style={{ fontSize: 11 }}>{server.stateKnown ? server.state : 'unknown'}</p></Card>
      </div>
      <Card>
        <CardHeader title="History" sub="Sampled series" />
        <EmptyState
          icon={<MemoryStick size={18} />}
          title="No metric history"
          body="The current backend exposes point-in-time state only. A sampler with 30-day retention is planned for the Rust worker; this page will not draw a line from invented samples."
        />
      </Card>
    </div>
  )
}

function AllocationsTab({ server }: { server: NonNullable<ReturnType<typeof useServer>> }) {
  const detail = useApi(() => serverDetail(server.id), [server.id])
  const disks = detail.data?.data?.config?.disks ?? []
  return (
    <div className="split">
      <Card>
        <CardHeader title="Address allocations" sub="From the panel IPAM records" />
        {server.addresses.length === 0 ? (
          <EmptyState icon={<XCircle size={17} />} title="No allocations" body="No IP address is linked to this server." />
        ) : (
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Address</th><th>CIDR</th><th>Gateway</th><th>MAC</th></tr></thead>
              <tbody>
                {server.addresses.map((a) => (
                  <tr key={a.address}>
                    <td data-label="Address" className="mono">{a.address}</td>
                    <td data-label="CIDR" className="mono">/{a.cidr}</td>
                    <td data-label="Gateway" className="mono">{a.gateway}</td>
                    <td data-label="MAC" className="mono">{a.mac_address}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
      <Card>
        <CardHeader title="Attached disks" sub="From the VM configuration" />
        {detail.error ? <ErrorState error={detail.error} onRetry={detail.refresh} /> : null}
        {detail.loading ? <Skeleton h={60} /> : disks.length === 0 ? (
          <p className="muted" style={{ fontSize: 12 }}>No disks reported by the node.</p>
        ) : (
          <div className="stack">
            {disks.map((d) => (
              <div key={d.interface} className="spread" style={{ fontSize: 12 }}>
                <span>{d.media_name || d.interface}<span className="sub muted" style={{ display: 'block' }}>{d.interface} · {d.is_primary_disk ? 'primary' : d.is_media ? 'media' : 'device'}</span></span>
                <span className="mono">{bytes(d.size)}</span>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}
