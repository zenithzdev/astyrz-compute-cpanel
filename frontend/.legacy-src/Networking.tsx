import { useMemo } from 'react'
import { Network, RefreshCw } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { useAuth } from '../lib/session'
import { adminPools, poolAddresses } from '../lib/api'
import { useApi } from '../lib/hooks'
import { Card, CardHeader, EmptyState, ErrorState, PageHeader, Skeleton, StateBadge } from '../components/ui'

export default function Networking() {
  const { servers, loading, error, refresh } = useFleet()
  const { user } = useAuth()
  const isAdmin = Boolean(user?.root_admin)
  const pools = useApi(isAdmin ? adminPools : null, [isAdmin])
  const firstPool = pools.data?.[0]
  const addresses = useApi(isAdmin && firstPool ? () => poolAddresses(firstPool.id) : null, [isAdmin, firstPool?.id])

  const assigned = useMemo(() => servers.filter((s) => s.addresses.length > 0).length, [servers])
  const total = servers.reduce((n, s) => n + s.addresses.length, 0)

  return (
    <>
      <PageHeader
        title="Networking"
        sub="Address allocations from the panel IPAM database, joined to each server."
        actions={<button className="btn btn-ghost btn-sm" onClick={refresh}><RefreshCw size={13} /> Refresh</button>}
      />

      {error ? <ErrorState error={error} onRetry={refresh} /> : null}

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card><span className="stat-label">Addresses assigned</span><div className="stat-value">{loading ? <Skeleton h={26} w={40} /> : total}</div><span className="stat-sub">{assigned} servers with an address</span></Card>
        <Card><span className="stat-label">Servers</span><div className="stat-value">{loading ? <Skeleton h={26} w={40} /> : servers.length}</div><span className="stat-sub">in this account</span></Card>
        <Card><span className="stat-label">Pools</span><div className="stat-value">{pools.loading ? <Skeleton h={26} w={40} /> : pools.data?.length ?? '—'}</div><span className="stat-sub">{isAdmin ? 'administrator view' : 'visible to administrators'}</span></Card>
        <Card><span className="stat-label">Unassigned</span><div className="stat-value">{loading ? <Skeleton h={26} w={40} /> : servers.filter((s) => s.addresses.length === 0).length}</div><span className="stat-sub">servers without an address</span></Card>
      </div>

      <Card tight>
        <div style={{ padding: '14px 16px 0' }}>
          <CardHeader title="Server addresses" sub="Primary IPv4, gateway and MAC" />
        </div>
        {loading ? (
          <div style={{ padding: 16 }}><div className="skel-rows">{Array.from({ length: 4 }).map((_, i) => <div className="skel-row" key={i}><Skeleton h={12} w="35%" /><Skeleton h={12} w="20%" /><Skeleton h={12} w="18%" /></div>)}</div></div>
        ) : servers.length === 0 ? (
          <EmptyState icon={<Network size={18} />} title="No network allocations" body="No servers are assigned to this account, so there is nothing to address." />
        ) : (
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Server</th><th>State</th><th>Address</th><th>Gateway</th><th>MAC</th></tr></thead>
              <tbody>
                {servers.map((s) => (
                  <tr key={s.id}>
                    <td data-label="Server"><span style={{ fontWeight: 500 }}>{s.name}</span><span className="sub">VM {s.vmid}</span></td>
                    <td data-label="State"><StateBadge state={s.stateKnown ? s.state : 'unknown'} /></td>
                    <td data-label="Address" className="mono">{s.addresses.length ? s.addresses.map((a) => `${a.address}/${a.cidr}`).join(', ') : '—'}</td>
                    <td data-label="Gateway" className="mono">{s.gateway ?? '—'}</td>
                    <td data-label="MAC" className="mono">{s.mac ?? '—'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      {isAdmin ? (
        <Card style={{ marginTop: 12 }}>
          <CardHeader title="Address pools" sub="Administrator IPAM" />
          {pools.error ? <ErrorState error={pools.error} onRetry={pools.refresh} /> : null}
          {pools.loading ? <Skeleton h={40} /> : (pools.data ?? []).length === 0 ? (
            <p className="muted" style={{ fontSize: 12 }}>No pools configured.</p>
          ) : (
            <div className="stack">
              <div className="table-wrap">
                <table className="responsive">
                  <thead><tr><th>Pool</th><th className="num">Addresses</th><th className="num">Nodes</th></tr></thead>
                  <tbody>
                    {(pools.data ?? []).map((p) => (
                      <tr key={p.id}>
                        <td data-label="Pool">{p.name}</td>
                        <td data-label="Addresses" className="num">{p.addresses_count}</td>
                        <td data-label="Nodes" className="num">{p.nodes_count}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {firstPool ? (
                <div>
                  <div className="eyebrow">Pool {firstPool.name}</div>
                  {addresses.error ? <ErrorState error={addresses.error} onRetry={addresses.refresh} /> : null}
                  {addresses.loading ? <Skeleton h={40} /> : (
                    <div className="table-wrap">
                      <table className="responsive">
                        <thead><tr><th>Address</th><th>Gateway</th><th>MAC</th><th>Server</th></tr></thead>
                        <tbody>
                          {(addresses.data ?? []).map((a) => (
                            <tr key={a.id}>
                              <td data-label="Address" className="mono">{a.address}/{a.cidr}</td>
                              <td data-label="Gateway" className="mono">{a.gateway}</td>
                              <td data-label="MAC" className="mono">{a.mac_address}</td>
                              <td data-label="Server">{a.server_id ?? 'unassigned'}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                </div>
              ) : null}
            </div>
          )}
          <p className="muted" style={{ fontSize: 11.5, marginTop: 10 }}>Allocation changes, pool editing and rate limits are performed in the legacy panel until the Rust network service is cut over.</p>
        </Card>
      ) : null}
    </>
  )
}
