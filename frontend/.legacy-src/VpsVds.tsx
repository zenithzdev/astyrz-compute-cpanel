import { useMemo } from 'react'
import { Link } from 'react-router-dom'
import { Boxes, Layers } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { bytes, gib } from '../lib/format'
import { Card, CardHeader, EmptyState, ErrorState, PageHeader, Skeleton, StateBadge } from '../components/ui'

function classOf(server: { cpu: number; memory: number }): 'vds' | 'vps' {
  // Derived from the real allocation, not stored as a separate product type.
  return server.cpu >= 16 || server.memory >= 64 * 1024 ** 3 ? 'vds' : 'vps'
}

export default function VpsVds() {
  const { servers, loading, error, refresh } = useFleet()

  const groups = useMemo(() => {
    const vds = servers.filter((s) => classOf(s) === 'vds')
    const vps = servers.filter((s) => classOf(s) === 'vps')
    return { vds, vps }
  }, [servers])

  return (
    <>
      <PageHeader
        title="VPS / VDS"
        sub="Virtual servers grouped by their real allocation. The panel does not store a plan type, so the class is derived from vCPU and memory — it is a view, not a billing product."
      />

      {error ? <ErrorState error={error} onRetry={refresh} /> : null}

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card>
          <CardHeader title="Virtual dedicated" sub="≥ 16 vCPU or ≥ 64 GiB memory" />
          <div style={{ fontSize: 26, fontWeight: 600, letterSpacing: '-0.03em' }}>{loading ? <Skeleton h={28} w={50} /> : groups.vds.length}</div>
          <p className="muted" style={{ fontSize: 11.5, marginTop: 4 }}>{gib(groups.vds.reduce((a, s) => a + s.memory, 0))} memory allocated</p>
        </Card>
        <Card>
          <CardHeader title="Standard virtual" sub="Below the dedicated threshold" />
          <div style={{ fontSize: 26, fontWeight: 600, letterSpacing: '-0.03em' }}>{loading ? <Skeleton h={28} w={50} /> : groups.vps.length}</div>
          <p className="muted" style={{ fontSize: 11.5, marginTop: 4 }}>{gib(groups.vps.reduce((a, s) => a + s.memory, 0))} memory allocated</p>
        </Card>
        <Card>
          <CardHeader title="Total allocation" sub="CPU, memory and disk across the fleet" />
          <div className="row" style={{ gap: 16, marginTop: 8, flexWrap: 'wrap' }}>
            <div><span className="muted" style={{ fontSize: 10.5 }}>VCPU</span><div style={{ fontSize: 16, fontWeight: 500 }}>{servers.reduce((a, s) => a + s.cpu, 0)}</div></div>
            <div><span className="muted" style={{ fontSize: 10.5 }}>MEMORY</span><div style={{ fontSize: 16, fontWeight: 500 }}>{gib(servers.reduce((a, s) => a + s.memory, 0))}</div></div>
            <div><span className="muted" style={{ fontSize: 10.5 }}>DISK</span><div style={{ fontSize: 16, fontWeight: 500 }}>{bytes(servers.reduce((a, s) => a + s.disk, 0))}</div></div>
          </div>
        </Card>
        <Card>
          <CardHeader title="Live" sub="Power state from Proxmox" />
          <div style={{ fontSize: 26, fontWeight: 600, letterSpacing: '-0.03em' }}>{loading ? <Skeleton h={28} w={50} /> : servers.filter((s) => s.state === 'running').length}</div>
          <p className="muted" style={{ fontSize: 11.5, marginTop: 4 }}>running now</p>
        </Card>
      </div>

      {loading ? (
        <Card><div className="skel-rows">{Array.from({ length: 4 }).map((_, i) => <div className="skel-row" key={i}><Skeleton h={12} w="40%" /><Skeleton h={12} w="20%" /><Skeleton h={12} w="12%" /></div>)}</div></Card>
      ) : servers.length === 0 ? (
        <Card><EmptyState icon={<Boxes size={18} />} title="No virtual servers" body="Nothing is assigned to this account yet." /></Card>
      ) : (
        <div className="stack">
          {(['vds', 'vps'] as const).map((key) => {
            const list = groups[key]
            if (list.length === 0) return null
            return (
              <Card key={key} tight>
                <div style={{ padding: '14px 16px 0' }}>
                  <CardHeader
                    title={key === 'vds' ? 'Virtual dedicated servers' : 'Standard virtual servers'}
                    sub={`${list.length} server${list.length === 1 ? '' : 's'}`}
                    action={<Layers size={14} />}
                  />
                </div>
                <div className="table-wrap">
                  <table className="responsive">
                    <thead><tr><th>Server</th><th>State</th><th className="num">vCPU</th><th className="num">Memory</th><th className="num">Disk</th><th className="num">Address</th><th></th></tr></thead>
                    <tbody>
                      {list.map((s) => (
                        <tr key={s.id}>
                          <td data-label="Server"><Link to={`/servers/${s.id}/overview`} style={{ fontWeight: 500 }}>{s.name}</Link><span className="sub">VM {s.vmid}</span></td>
                          <td data-label="State"><StateBadge state={s.stateKnown ? s.state : 'unknown'} /></td>
                          <td data-label="vCPU" className="num">{s.cpu}</td>
                          <td data-label="Memory" className="num">{gib(s.memory)}</td>
                          <td data-label="Disk" className="num">{gib(s.disk)}</td>
                          <td data-label="Address" className="num mono">{s.ip ?? '—'}</td>
                          <td data-label=""><div className="row-actions"><Link className="btn btn-ghost btn-sm" to={`/servers/${s.id}/overview`}>Open</Link></div></td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </Card>
            )
          })}
        </div>
      )}
    </>
  )
}
