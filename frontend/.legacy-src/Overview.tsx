import { useMemo, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { Activity, ArrowUpRight, Cpu, Database, HardDrive, MemoryStick, RefreshCw, Server as ServerIcon, ShieldCheck, Zap } from 'lucide-react'
import { useAuth } from '../lib/session'
import { useFleet } from '../lib/fleet'
import { power, adminOverview } from '../lib/api'
import { useApi } from '../lib/hooks'
import { bytes, gib } from '../lib/format'
import { useToast } from '../components/Toasts'
import { Bar, Button, Card, CardHeader, EmptyState, ErrorState, PageHeader, Skeleton, Stat } from '../components/ui'
import { ServerCard } from '../components/ServerCard'

export default function Overview() {
  const { user } = useAuth()
  const { servers, loading, error, refresh, lastUpdated, isAdmin } = useFleet()
  const { push } = useToast()
  const navigate = useNavigate()
  const [busy, setBusy] = useState('')
  const admin = useApi(isAdmin ? adminOverview : null, [isAdmin], 30000)

  const running = servers.filter((s) => s.state === 'running')
  const statesKnown = servers.some((s) => s.stateKnown)
  const cpu = useMemo(() => {
    const values = running.map((s) => s.cpuUsed).filter((v): v is number => v !== null)
    if (!values.length) return null
    return values.reduce((a, b) => a + b, 0) / values.length
  }, [running])
  const ramUsed = servers.reduce((sum, s) => sum + (s.memoryUsed ?? 0), 0)
  const ramTotal = servers.reduce((sum, s) => sum + s.memory, 0)
  const diskAllocated = servers.reduce((sum, s) => sum + s.disk, 0)
  const ramPct = ramTotal ? Math.round((ramUsed / ramTotal) * 100) : 0

  const doPower = async (id: string, action: 'start' | 'shutdown' | 'restart' | 'kill') => {
    setBusy(`${id}:${action}`)
    try {
      await power(id, action)
      push('Command sent', `${action} was accepted for this server. State refreshes automatically.`, 'ok')
      window.setTimeout(refresh, 1200)
    } catch (err) {
      push('Command failed', err instanceof Error ? err.message : 'The server rejected the command.', 'err')
    } finally {
      setBusy('')
    }
  }

  const greeting = (() => {
    const h = new Date().getHours()
    return h < 6 ? 'Good night' : h < 12 ? 'Good morning' : h < 18 ? 'Good afternoon' : 'Good evening'
  })()
  const first = (user?.name || '').split(' ')[0] || 'there'

  return (
    <>
      <PageHeader
        title="Overview"
        sub={<>Live power state and allocations for your fleet. {lastUpdated ? `Updated ${new Date(lastUpdated).toLocaleTimeString()}.` : 'Connecting…'}</>}
        actions={
          <>
            <Button onClick={refresh} variant="ghost" size="sm"><RefreshCw size={13} /> Refresh</Button>
            <Button onClick={() => navigate('/servers')} variant="primary" size="sm"><ServerIcon size={13} /> All servers</Button>
          </>
        }
      />

      <div className="card" style={{ marginBottom: 12 }}>
        <div className="spread" style={{ flexWrap: 'wrap' }}>
          <div>
            <div className="eyebrow">Control plane</div>
            <h2 style={{ fontSize: 18, fontWeight: 600, letterSpacing: '-0.02em' }}>{greeting}, {first}.</h2>
            <p className="muted" style={{ marginTop: 4, fontSize: 12 }}>
              {servers.length === 0 ? 'No services are assigned to this account yet.' : `${running.length} of ${servers.length} services are running${statesKnown && cpu !== null ? `, averaging ${Math.round(cpu)}% CPU` : ''}.`}
            </p>
          </div>
          <div className="row">
            <Link className="btn btn-secondary btn-sm" to="/backups">Backups</Link>
            <Link className="btn btn-secondary btn-sm" to="/networking">Networking</Link>
            {isAdmin ? <Link className="btn btn-secondary btn-sm" to="/admin">Administration</Link> : null}
            <a className="btn btn-ghost btn-sm" href="/">Legacy panel <ArrowUpRight size={12} /></a>
          </div>
        </div>
      </div>

      {error ? <ErrorState error={error} onRetry={refresh} /> : null}

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Stat
          label="Active services"
          value={loading ? <Skeleton h={24} w={60} /> : `${running.length}`}
          sub={loading ? '—' : `of ${servers.length} assigned`}
          foot={<span className="state state-ok"><i />{servers.length ? `${running.length}/${servers.length} running` : 'no services'}</span>}
        />
        <Stat
          label="CPU utilisation"
          value={loading ? <Skeleton h={24} w={60} /> : cpu === null ? '—' : `${Math.round(cpu)}%`}
          sub={cpu === null ? 'no live sample' : 'mean across running servers'}
          foot={<Bar value={cpu ?? 0} label="CPU utilisation" />}
        />
        <Stat
          label="Memory in use"
          value={loading ? <Skeleton h={24} w={80} /> : `${ramPct}%`}
          sub={ramTotal ? `${gib(ramUsed)} of ${gib(ramTotal)}` : 'no allocation'}
          foot={<Bar value={ramPct} label="Memory utilisation" />}
        />
        <Stat
          label="Storage allocated"
          value={loading ? <Skeleton h={24} w={80} /> : bytes(diskAllocated)}
          sub="sum of assigned disks"
          foot={<span className="stat-sub">allocated capacity</span>}
        />
      </div>

      {isAdmin && admin.data ? (
        <Card className="card" >
          <CardHeader
            title="Fleet capacity"
            sub={`Node totals from the panel database · generated ${new Date(admin.data.generated_at).toLocaleTimeString()}`}
            action={<Link className="btn btn-ghost btn-sm" to="/admin">Admin <ArrowUpRight size={12} /></Link>}
          />
          <div className="split-even">
            <div className="res-line">
              <div className="res-head"><span>Memory allocated / node total</span><strong>{admin.data.capacity.memory.percent.toFixed(1)}%</strong></div>
              <Bar value={admin.data.capacity.memory.percent} tone={admin.data.capacity.memory.percent > 100 ? 'warn' : 'accent'} />
              <div className="res-head" style={{ color: 'var(--muted-2)' }}>
                <span>{gib(admin.data.capacity.memory.allocated)} allocated</span><span>{gib(admin.data.capacity.memory.total)} physical</span>
              </div>
            </div>
            <div className="res-line">
              <div className="res-head"><span>Disk allocated / node total</span><strong>{admin.data.capacity.disk.percent.toFixed(1)}%</strong></div>
              <Bar value={admin.data.capacity.disk.percent} tone={admin.data.capacity.disk.percent > 100 ? 'warn' : 'accent'} />
              <div className="res-head" style={{ color: 'var(--muted-2)' }}>
                <span>{bytes(admin.data.capacity.disk.allocated)} allocated</span><span>{bytes(admin.data.capacity.disk.total)} physical</span>
              </div>
            </div>
          </div>
          <div className="row" style={{ marginTop: 14, gap: 18, color: 'var(--muted)', fontSize: 11.5 }}>
            <span><ShieldCheck size={12} /> {admin.data.servers.ready} ready</span>
            <span><Zap size={12} /> {admin.data.attention.failed_servers.length} failed</span>
            <span><Database size={12} /> {admin.data.addresses.assigned}/{admin.data.addresses.total} addresses assigned</span>
            <span><HardDrive size={12} /> {admin.data.backups.total} backups</span>
          </div>
        </Card>
      ) : null}

      <div className="split" style={{ marginTop: 12 }}>
        <Card>
          <CardHeader title="Infrastructure health" sub="Power state is read from Proxmox; it is never inferred from a stored flag." />
          {loading ? (
            <div className="skel-rows">{Array.from({ length: 5 }).map((_, i) => <div className="skel-row" key={i}><Skeleton h={12} w="45%" /><Skeleton h={12} w="18%" /></div>)}</div>
          ) : servers.length === 0 ? (
            <EmptyState icon={<ServerIcon size={18} />} title="No servers assigned" body="This account has no virtual servers yet. An administrator can create one in the legacy panel." action={<a className="btn btn-secondary btn-sm" href="/">Open legacy panel</a>} />
          ) : (
            <div className="table-wrap">
              <table className="responsive">
                <thead><tr><th>Server</th><th>State</th><th className="num">CPU</th><th className="num">Memory</th><th className="num">Uptime</th></tr></thead>
                <tbody>
                  {servers.slice(0, 7).map((s) => (
                    <tr key={s.id}>
                      <td data-label="Server"><Link to={`/servers/${s.id}/overview`} style={{ fontWeight: 500 }}>{s.name}</Link><span className="sub">VM {s.vmid} · {s.ip ?? 'no address'}</span></td>
                      <td data-label="State"><span className={`state state-${s.state === 'running' ? 'ok' : s.stateKnown ? 'muted' : 'warn'}`}><i />{s.stateKnown ? s.state : 'unknown'}</span></td>
                      <td data-label="CPU" className="num">{s.cpuUsed === null ? '—' : `${Math.round(s.cpuUsed)}%`}</td>
                      <td data-label="Memory" className="num">{s.memoryUsed === null ? '—' : `${bytes(s.memoryUsed)} / ${gib(s.memory)}`}</td>
                      <td data-label="Uptime" className="num">{s.uptime ? `${Math.floor(s.uptime / 3600)}h` : '—'}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>

        <div className="stack stretch">
          <Card>
            <CardHeader title="Recent activity" sub="Audit events" />
            <EmptyState
              icon={<Activity size={17} />}
              title="No audit events yet"
              body="The backend does not emit audit events yet, so none are shown."
            />
          </Card>
          <Card>
            <CardHeader title="Quick actions" />
            <div className="stack" style={{ gap: 6 }}>
              <Link className="menu-row" to="/servers"><ServerIcon size={14} /> Browse servers</Link>
              <Link className="menu-row" to="/backups"><HardDrive size={14} /> Backups and restores</Link>
              <Link className="menu-row" to="/networking"><Cpu size={14} /> Network allocations</Link>
              {isAdmin ? <Link className="menu-row" to="/admin"><MemoryStick size={14} /> Users, nodes and IPAM</Link> : null}
              <a className="menu-row" href="/"><ArrowUpRight size={14} /> Legacy panel</a>
            </div>
          </Card>
        </div>
      </div>

      <div className="spread" style={{ margin: '22px 0 12px' }}>
        <div>
          <h2 style={{ fontSize: 14, fontWeight: 600 }}>Your services</h2>
          <p className="muted" style={{ fontSize: 11.5, marginTop: 2 }}>{servers.length} virtual servers</p>
        </div>
        <Link className="btn btn-ghost btn-sm" to="/servers">View all <ArrowUpRight size={12} /></Link>
      </div>

      {loading ? (
        <div className="server-grid">
          {Array.from({ length: 3 }).map((_, i) => (
            <div className="server-card" key={i}>
              <Skeleton h={16} w="55%" /><Skeleton h={10} w="35%" />
              <Skeleton h={40} /><Skeleton h={26} w="60%" />
            </div>
          ))}
        </div>
      ) : servers.length === 0 ? (
        <Card><EmptyState icon={<ServerIcon size={18} />} title="Nothing deployed yet" body="Servers created for this account will appear here with their real allocation and live power state." /></Card>
      ) : (
        <div className="server-grid">
          {servers.slice(0, 6).map((s) => (
            <ServerCard
              key={s.id}
              server={s}
              busy={busy.startsWith(`${s.id}:`) ? busy.split(':')[1] : undefined}
              onPower={(action) => doPower(s.id, action)}
            />
          ))}
        </div>
      )}
    </>
  )
}
