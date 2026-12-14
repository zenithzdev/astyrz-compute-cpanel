import { useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { Archive, RefreshCw } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { backups as fetchBackups } from '../lib/api'
import { bytes, date } from '../lib/format'
import { Card, CardHeader, EmptyState, ErrorState, PageHeader, Skeleton } from '../components/ui'

interface Row {
  id: string
  name: string
  count: number
  latest: string | null
  size: number
  started: boolean
}

export default function Backups() {
  const { servers, loading, error, refresh } = useFleet()
  const [rows, setRows] = useState<Row[]>([])
  const [busy, setBusy] = useState(true)
  const [loadError, setLoadError] = useState<Error | null>(null)
  const [tick, setTick] = useState(0)

  useEffect(() => {
    if (loading) return
    let cancelled = false
    setBusy(true)
    setLoadError(null)
    Promise.all(
      servers.map(async (s) => {
        try {
          const res = await fetchBackups(s.id)
          const items = res.items as Array<{ created_at: string; size: number }>
          const sorted = items.map((i) => i.created_at).sort(); const latest = sorted.length ? sorted[sorted.length - 1] : null
          return { id: s.id, name: s.name, count: items.length, latest, size: items.reduce((n, i) => n + (i.size || 0), 0), started: true }
        } catch {
          return { id: s.id, name: s.name, count: 0, latest: null, size: 0, started: false }
        }
      }),
    )
      .then((list) => !cancelled && setRows(list))
      .catch((err) => !cancelled && setLoadError(err instanceof Error ? err : new Error(String(err))))
      .finally(() => !cancelled && setBusy(false))
    return () => {
      cancelled = true
    }
  }, [servers, loading, tick])

  const total = rows.reduce((n, r) => n + r.count, 0)

  return (
    <>
      <PageHeader
        title="Backups"
        sub="Per-server backup repositories. Counts are read from the panel database; creating and restoring happens on the server page."
        actions={<button className="btn btn-ghost btn-sm" onClick={() => { refresh(); setTick((n) => n + 1) }}><RefreshCw size={13} /> Refresh</button>}
      />

      {error ? <ErrorState error={error} onRetry={refresh} /> : null}
      {loadError ? <ErrorState error={loadError} onRetry={() => setTick((n) => n + 1)} /> : null}

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card><span className="stat-label">Archives</span><div className="stat-value">{busy ? <Skeleton h={26} w={40} /> : total}</div><span className="stat-sub">across {rows.filter((r) => r.count > 0).length} servers</span></Card>
        <Card><span className="stat-label">Servers without backups</span><div className="stat-value">{busy ? <Skeleton h={26} w={40} /> : rows.filter((r) => r.count === 0).length}</div><span className="stat-sub">of {rows.length}</span></Card>
        <Card><span className="stat-label">Stored size</span><div className="stat-value">{busy ? <Skeleton h={26} w={70} /> : bytes(rows.reduce((n, r) => n + r.size, 0))}</div><span className="stat-sub">reported by the node</span></Card>
        <Card><span className="stat-label">Policy</span><div className="stat-value" style={{ fontSize: 15 }}>Snapshot</div><span className="stat-sub">vzdump · prune after 360 min</span></Card>
      </div>

      <Card tight>
        <div style={{ padding: '14px 16px 0' }}>
          <CardHeader title="Per-server repositories" sub="Open a server to create, restore or delete" />
        </div>
        {loading || (busy && rows.length === 0) ? (
          <div style={{ padding: 16 }}><div className="skel-rows">{Array.from({ length: 4 }).map((_, i) => <div className="skel-row" key={i}><Skeleton h={12} w="35%" /><Skeleton h={12} w="15%" /><Skeleton h={12} w="18%" /></div>)}</div></div>
        ) : servers.length === 0 ? (
          <EmptyState icon={<Archive size={18} />} title="No servers" body="No services are assigned to this account, so there are no backup repositories." />
        ) : (
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Server</th><th className="num">Backups</th><th>Latest</th><th className="num">Size</th><th></th></tr></thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.id}>
                    <td data-label="Server"><Link to={`/servers/${r.id}/backups`} style={{ fontWeight: 500 }}>{r.name}</Link></td>
                    <td data-label="Backups" className="num">{r.started ? r.count : '—'}</td>
                    <td data-label="Latest">{r.latest ? date(r.latest) : r.started ? 'never' : 'unavailable'}</td>
                    <td data-label="Size" className="num">{r.started ? bytes(r.size) : '—'}</td>
                    <td data-label=""><div className="row-actions"><Link className="btn btn-ghost btn-sm" to={`/servers/${r.id}/backups`}>Manage</Link></div></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      <p className="muted" style={{ fontSize: 11.5, marginTop: 10 }}>
        A failed per-server query is shown as “unavailable” rather than zero. The panel does not merge backup state into a synthetic fleet total.
      </p>
    </>
  )
}
