import { HardDrive, RefreshCw } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { useAuth } from '../lib/session'
import { adminNodes } from '../lib/api'
import { useApi } from '../lib/hooks'
import { bytes, gib } from '../lib/format'
import { Card, CardHeader, EmptyState, ErrorState, PageHeader, Skeleton } from '../components/ui'

export default function Storage() {
  const { servers, loading, error, refresh } = useFleet()
  const { user } = useAuth()
  const isAdmin = Boolean(user?.root_admin)
  const nodes = useApi(isAdmin ? adminNodes : null, [isAdmin])
  const totalDisk = servers.reduce((n, s) => n + s.disk, 0)

  return (
    <>
      <PageHeader
        title="Storage"
        sub="Assigned disk allocations per server. Guest filesystem usage is not sampled by the current backend, so it is not shown."
        actions={<button className="btn btn-ghost btn-sm" onClick={refresh}><RefreshCw size={13} /> Refresh</button>}
      />

      {error ? <ErrorState error={error} onRetry={refresh} /> : null}

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card><span className="stat-label">Allocated disk</span><div className="stat-value">{loading ? <Skeleton h={26} w={80} /> : bytes(totalDisk)}</div><span className="stat-sub">sum of server disks</span></Card>
        <Card><span className="stat-label">Servers</span><div className="stat-value">{loading ? <Skeleton h={26} w={40} /> : servers.length}</div><span className="stat-sub">{servers.filter((s) => s.disk > 0).length} with storage</span></Card>
        <Card><span className="stat-label">Backup storage</span><div className="stat-value">{nodes.loading ? <Skeleton h={26} w={50} /> : nodes.data?.[0]?.backup_storage ?? '—'}</div><span className="stat-sub">node storage</span></Card>
        <Card><span className="stat-label">VM storage</span><div className="stat-value">{nodes.loading ? <Skeleton h={26} w={50} /> : nodes.data?.[0]?.vm_storage ?? '—'}</div><span className="stat-sub">where disks live</span></Card>
      </div>

      <Card tight>
        <div style={{ padding: '14px 16px 0' }}>
          <CardHeader title="Disk allocation" sub="Assigned capacity, not measured usage" />
        </div>
        {loading ? (
          <div style={{ padding: 16 }}><Skeleton h={60} /></div>
        ) : servers.length === 0 ? (
          <EmptyState icon={<HardDrive size={18} />} title="No storage allocated" body="No servers are assigned to this account." />
        ) : (
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Server</th><th>VM</th><th className="num">Allocated</th><th>Node</th></tr></thead>
              <tbody>
                {servers.map((s) => (
                  <tr key={s.id}>
                    <td data-label="Server">{s.name}</td>
                    <td data-label="VM" className="mono">{s.vmid}</td>
                    <td data-label="Allocated" className="num">{gib(s.disk)}</td>
                    <td data-label="Node">{s.nodeId}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      {isAdmin && nodes.data?.length ? (
        <Card style={{ marginTop: 12 }}>
          <CardHeader title="Node storage" sub="Physical capacity and over-allocation from the panel database" />
          <div className="stack">
            {nodes.data.map((n) => (
              <div key={n.id} className="stack" style={{ gap: 6 }}>
                <div className="spread"><strong style={{ fontSize: 12.5 }}>{n.name}</strong><span className="muted mono" style={{ fontSize: 11 }}>{n.vm_storage} · backup {n.backup_storage}</span></div>
                <div className="res-head"><span>Disk allocated / physical</span><strong>{bytes(n.disk_allocated)} / {bytes(n.disk)}</strong></div>
                <div className="res-head"><span>Memory allocated / physical</span><strong>{gib(n.memory_allocated)} / {gib(n.memory)}</strong></div>
              </div>
            ))}
          </div>
        </Card>
      ) : null}
    </>
  )
}
