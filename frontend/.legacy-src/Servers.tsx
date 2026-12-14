import { useMemo, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { Grid2X2, List, RefreshCw, Search, Server as ServerIcon } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { power } from '../lib/api'
import { bytes, gib } from '../lib/format'
import { useToast } from '../components/Toasts'
import { Button, Card, EmptyState, ErrorState, PageHeader, Skeleton, StateBadge } from '../components/ui'
import { ServerCard } from '../components/ServerCard'

type Filter = 'all' | 'running' | 'stopped' | 'other'

export default function Servers() {
  const { servers, loading, error, refresh, lastUpdated } = useFleet()
  const { push } = useToast()
  const navigate = useNavigate()
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<Filter>('all')
  const [view, setView] = useState<'grid' | 'table'>('grid')
  const [busy, setBusy] = useState('')

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase()
    return servers.filter((s) => {
      if (q && ![s.name, s.hostname, s.ip ?? '', String(s.vmid), s.id].some((v) => v.toLowerCase().includes(q))) return false
      if (filter === 'running') return s.state === 'running'
      if (filter === 'stopped') return s.state === 'stopped'
      if (filter === 'other') return s.state !== 'running' && s.state !== 'stopped'
      return true
    })
  }, [servers, query, filter])

  const doPower = async (id: string, action: 'start' | 'shutdown' | 'restart' | 'kill') => {
    setBusy(`${id}:${action}`)
    try {
      await power(id, action)
      push('Command sent', `${action} accepted. Live state will update shortly.`, 'ok')
      window.setTimeout(refresh, 1200)
    } catch (err) {
      push('Command failed', err instanceof Error ? err.message : 'Rejected by the server.', 'err')
    } finally {
      setBusy('')
    }
  }

  return (
    <>
      <PageHeader
        title="Servers"
        sub={<>Every virtual server visible to this account, with live power state. {lastUpdated ? `Updated ${new Date(lastUpdated).toLocaleTimeString()}.` : ''}</>}
        actions={<Button onClick={refresh} variant="ghost" size="sm"><RefreshCw size={13} /> Refresh</Button>}
      />

      <div className="toolbar">
        <div className="field inline-field" style={{ flex: 1, minWidth: 200 }}>
          <Search size={14} style={{ color: 'var(--muted-2)' }} />
          <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter by name, hostname, VM ID or address…" aria-label="Filter servers" />
        </div>
        <select value={filter} onChange={(e) => setFilter(e.target.value as Filter)} aria-label="Filter state">
          <option value="all">All states</option>
          <option value="running">Running</option>
          <option value="stopped">Stopped</option>
          <option value="other">Other</option>
        </select>
        <div className="seg">
          <button className={view === 'grid' ? 'active' : ''} onClick={() => setView('grid')} aria-label="Grid view"><Grid2X2 size={13} /></button>
          <button className={view === 'table' ? 'active' : ''} onClick={() => setView('table')} aria-label="Table view"><List size={13} /></button>
        </div>
      </div>

      {error ? <ErrorState error={error} onRetry={refresh} /> : null}

      {loading ? (
        <div className="server-grid">
          {Array.from({ length: 6 }).map((_, i) => (
            <div className="server-card" key={i}><Skeleton h={16} w="55%" /><Skeleton h={10} w="35%" /><Skeleton h={40} /><Skeleton h={26} w="60%" /></div>
          ))}
        </div>
      ) : filtered.length === 0 ? (
        <Card>
          <EmptyState
            icon={<ServerIcon size={18} />}
            title={servers.length === 0 ? 'No servers assigned' : 'No servers match this filter'}
            body={servers.length === 0 ? 'Create a server in the legacy panel; it will appear here immediately with real state and allocation.' : 'Clear the filter or search for a different name.'}
            action={servers.length === 0 ? <a className="btn btn-secondary btn-sm" href="/">Open legacy panel</a> : <Button size="sm" onClick={() => { setQuery(''); setFilter('all') }}>Clear filters</Button>}
          />
        </Card>
      ) : view === 'grid' ? (
        <div className="server-grid">
          {filtered.map((s) => (
            <ServerCard key={s.id} server={s} busy={busy.startsWith(`${s.id}:`) ? busy.split(':')[1] : undefined} onPower={(a) => doPower(s.id, a)} />
          ))}
        </div>
      ) : (
        <Card tight>
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Server</th><th>State</th><th className="num">vCPU</th><th className="num">Memory</th><th className="num">Disk</th><th className="num">Bandwidth</th><th></th></tr></thead>
              <tbody>
                {filtered.map((s) => (
                  <tr key={s.id}>
                    <td data-label="Server"><Link to={`/servers/${s.id}/overview`} style={{ fontWeight: 500 }}>{s.name}</Link><span className="sub">VM {s.vmid} · {s.ip ?? 'no address'} · {s.hostname || '—'}</span></td>
                    <td data-label="State"><StateBadge state={s.stateKnown ? s.state : 'unknown'} /></td>
                    <td data-label="vCPU" className="num">{s.cpu}</td>
                    <td data-label="Memory" className="num">{gib(s.memory)}</td>
                    <td data-label="Disk" className="num">{gib(s.disk)}</td>
                    <td data-label="Bandwidth" className="num">{bytes(s.bandwidthUsed)}{s.bandwidthLimit ? ` / ${bytes(s.bandwidthLimit)}` : ''}</td>
                    <td data-label=""><div className="row-actions"><Button size="sm" variant="ghost" onClick={() => navigate(`/servers/${s.id}/overview`)}>Open</Button></div></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Card>
      )}
    </>
  )
}
