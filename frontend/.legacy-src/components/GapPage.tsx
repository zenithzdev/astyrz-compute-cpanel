import { Link } from 'react-router-dom'
import type { ReactNode } from 'react'
import { Ban } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { Card, CardHeader, EmptyState, InlineNote, PageHeader, Skeleton, StateBadge } from '../components/ui'

export default function GapPage({ title, sub, heading, body, detail, icon }: { title: string; sub: string; heading: string; body: string; detail: string; icon?: ReactNode }) {
  const { servers, loading } = useFleet()
  return (
    <>
      <PageHeader title={title} sub={sub} />

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card><span className="stat-label">Available</span><div className="stat-value" style={{ fontSize: 16 }}>No</div><span className="stat-sub">backend capability absent</span></Card>
        <Card><span className="stat-label">Servers</span><div className="stat-value">{loading ? <Skeleton h={26} w={40} /> : servers.length}</div><span className="stat-sub">visible to this account</span></Card>
        <Card><span className="stat-label">Mock data</span><div className="stat-value" style={{ fontSize: 16 }}>None</div><span className="stat-sub">deliberately</span></Card>
        <Card><span className="stat-label">Legacy equivalent</span><div className="stat-value" style={{ fontSize: 16 }}>None</div><span className="stat-sub">not in Convoy either</span></Card>
      </div>

      <Card>
        <EmptyState
          icon={icon ?? <Ban size={18} />}
          title={heading}
          body={body}
          action={<a className="btn btn-secondary btn-sm" href="/">Open legacy panel</a>}
        />
      </Card>

      <div style={{ marginTop: 12 }}>
        <InlineNote>{detail}</InlineNote>
      </div>

      <Card style={{ marginTop: 12 }}>
        <CardHeader title="Servers" sub="Choose a server to see its current state; the feature itself stays unavailable." />
        {loading ? <Skeleton h={50} /> : servers.length === 0 ? (
          <p className="muted" style={{ fontSize: 12 }}>No servers assigned.</p>
        ) : (
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Server</th><th>State</th><th className="num">VM</th><th></th></tr></thead>
              <tbody>
                {servers.map((s) => (
                  <tr key={s.id}>
                    <td data-label="Server">{s.name}</td>
                    <td data-label="State"><StateBadge state={s.stateKnown ? s.state : 'unknown'} /></td>
                    <td data-label="VM" className="num mono">{s.vmid}</td>
                    <td data-label=""><div className="row-actions"><Link className="btn btn-ghost btn-sm" to={`/servers/${s.id}/overview`}>Open server</Link></div></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </>
  )
}
