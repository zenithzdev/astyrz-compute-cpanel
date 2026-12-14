import { useMemo, useState } from 'react'
import { Navigate, useParams } from 'react-router-dom'
import { ExternalLink, HardDrive, KeyRound, MapPin, Network, RefreshCw, Server as ServerIcon, Shield, Users } from 'lucide-react'
import { useAuth } from '../lib/session'
import { useFleet } from '../lib/fleet'
import { adminLocations, adminNodes, adminOverview, adminPools, adminTokens, adminUsers, deleteToken, poolAddresses } from '../lib/api'
import { useApi } from '../lib/hooks'
import { bytes, date, gib } from '../lib/format'
import { useToast } from '../components/Toasts'
import { Bar, Button, Card, CardHeader, EmptyState, ErrorState, PageHeader, Skeleton } from '../components/ui'

const TABS = [
  ['overview', 'Overview'],
  ['users', 'Users'],
  ['servers', 'Servers'],
  ['nodes', 'Nodes'],
  ['ipam', 'IPAM'],
  ['locations', 'Locations'],
  ['keys', 'API keys'],
] as const

export default function Admin() {
  const { user } = useAuth()
  const { tab } = useParams()
  const active = TABS.find(([key]) => key === tab)?.[0] ?? 'overview'
  const { push } = useToast()
  const { servers } = useFleet()
  const isAdmin = Boolean(user?.root_admin)
  const [tick, setTick] = useState(0)

  const overview = useApi(isAdmin ? adminOverview : null, [isAdmin, tick])
  const users = useApi(isAdmin ? adminUsers : null, [isAdmin, tick])
  const nodes = useApi(isAdmin ? adminNodes : null, [isAdmin, tick])
  const pools = useApi(isAdmin ? adminPools : null, [isAdmin, tick])
  const locations = useApi(isAdmin ? adminLocations : null, [isAdmin, tick])
  const tokens = useApi(isAdmin ? adminTokens : null, [isAdmin, tick])
  const firstPool = pools.data?.[0]
  const addresses = useApi(isAdmin && firstPool ? () => poolAddresses(firstPool.id) : null, [isAdmin, firstPool?.id, tick])

  const revoke = async (id: number, name: string) => {
    try {
      await deleteToken(id)
      push('Key revoked', name, 'ok')
      setTick((n) => n + 1)
    } catch (err) {
      push('Could not revoke', err instanceof Error ? err.message : 'Rejected.', 'err')
    }
  }

  const refreshAll = () => setTick((n) => n + 1)
  const totals = useMemo(() => ({
    memory: servers.reduce((n, s) => n + s.memory, 0),
    disk: servers.reduce((n, s) => n + s.disk, 0),
  }), [servers])

  if (!isAdmin) return <Navigate to="/" replace />

  return (
    <>
      <PageHeader
        title="Administration"
        sub="Fleet-wide data from the panel database and the Proxmox node records. Editing remains in the legacy panel for now."
        actions={<><Button size="sm" variant="ghost" onClick={refreshAll}><RefreshCw size={13} /> Refresh</Button><a className="btn btn-ghost btn-sm" href="/admin">Legacy admin <ExternalLink size={12} /></a></>}
      />

      <div className="tabbar">
        {TABS.map(([key, label]) => (
          <a key={key} className={`tab ${active === key ? 'active' : ''}`} href={`#/admin/${key}`}>{label}</a>
        ))}
      </div>

      {active === 'overview' ? (
        <>
          {overview.error ? <ErrorState error={overview.error} onRetry={overview.refresh} /> : null}
          <div className="grid stats" style={{ marginBottom: 12 }}>
            <Card><span className="stat-label">Servers</span><div className="stat-value">{overview.loading ? <Skeleton h={26} w={40} /> : overview.data?.summary.servers ?? '—'}</div><span className="stat-sub">{overview.data?.servers.ready ?? 0} ready</span></Card>
            <Card><span className="stat-label">Users</span><div className="stat-value">{overview.loading ? <Skeleton h={26} w={40} /> : overview.data?.summary.users ?? '—'}</div><span className="stat-sub">{users.data?.filter((u) => u.root_admin).length ?? 0} administrators</span></Card>
            <Card><span className="stat-label">Nodes</span><div className="stat-value">{overview.loading ? <Skeleton h={26} w={40} /> : overview.data?.summary.nodes ?? '—'}</div><span className="stat-sub">{overview.data?.summary.locations ?? 0} locations</span></Card>
            <Card><span className="stat-label">Addresses</span><div className="stat-value">{overview.loading ? <Skeleton h={26} w={40} /> : overview.data?.addresses.assigned ?? '—'}</div><span className="stat-sub">of {overview.data?.addresses.total ?? 0} in pools</span></Card>
          </div>

          <div className="split">
            <Card>
              <CardHeader title="Capacity" sub="Allocated against physical, as stored by the panel" />
              {overview.loading ? <Skeleton h={80} /> : overview.data ? (
                <div className="stack">
                  <div className="res-line">
                    <div className="res-head"><span>Memory</span><strong>{overview.data.capacity.memory.percent.toFixed(1)}%</strong></div>
                    <Bar value={overview.data.capacity.memory.percent} tone={overview.data.capacity.memory.percent > 100 ? 'err' : 'accent'} />
                    <div className="res-head" style={{ color: 'var(--muted-2)' }}><span>{gib(overview.data.capacity.memory.allocated)} allocated</span><span>{gib(overview.data.capacity.memory.total)} physical</span></div>
                  </div>
                  <div className="res-line">
                    <div className="res-head"><span>Disk</span><strong>{overview.data.capacity.disk.percent.toFixed(1)}%</strong></div>
                    <Bar value={overview.data.capacity.disk.percent} tone={overview.data.capacity.disk.percent > 100 ? 'err' : 'accent'} />
                    <div className="res-head" style={{ color: 'var(--muted-2)' }}><span>{bytes(overview.data.capacity.disk.allocated)} allocated</span><span>{bytes(overview.data.capacity.disk.total)} physical</span></div>
                  </div>
                  <div className="row" style={{ gap: 14, color: 'var(--muted)', fontSize: 11.5 }}>
                    <span>{overview.data.backups.total} backups</span>
                    <span>{overview.data.isos.total} ISOs</span>
                    <span>{overview.data.attention.failed_servers.length} failed servers</span>
                  </div>
                </div>
              ) : null}
            </Card>
            <Card>
              <CardHeader title="Nodes" />
              {overview.loading ? <Skeleton h={60} /> : (
                <div className="stack">
                  {(overview.data?.nodes ?? []).map((n) => (
                    <div key={n.id} className="stack" style={{ gap: 4 }}>
                      <div className="spread"><strong style={{ fontSize: 12.5 }}>{n.name}</strong><span className="muted mono" style={{ fontSize: 11 }}>{n.cluster}</span></div>
                      <div className="muted" style={{ fontSize: 11 }}>{n.servers} servers · {n.memory.percent.toFixed(0)}% memory · {n.disk.percent.toFixed(0)}% disk</div>
                    </div>
                  ))}
                </div>
              )}
            </Card>
          </div>
        </>
      ) : null}

      {active === 'users' ? (
        <Card tight>
          <div style={{ padding: '14px 16px 0' }}><CardHeader title="Users" sub="Accounts in the panel database" action={<Users size={14} />} /></div>
          {users.error ? <div style={{ padding: 16 }}><ErrorState error={users.error} onRetry={users.refresh} /></div> : null}
          {users.loading ? <div style={{ padding: 16 }}><Skeleton h={80} /></div> : (
            <div className="table-wrap">
              <table className="responsive">
                <thead><tr><th>Name</th><th>Email</th><th>Role</th><th className="num">Servers</th><th>Verified</th><th></th></tr></thead>
                <tbody>
                  {(users.data ?? []).map((u) => (
                    <tr key={u.id}>
                      <td data-label="Name">{u.name}</td>
                      <td data-label="Email" className="mono">{u.email}</td>
                      <td data-label="Role">{u.root_admin ? <span className="badge badge-accent">administrator</span> : <span className="badge">customer</span>}</td>
                      <td data-label="Servers" className="num">{u.servers_count}</td>
                      <td data-label="Verified">{u.email_verified_at ? date(u.email_verified_at) : '—'}</td>
                      <td data-label=""><div className="row-actions"><a className="btn btn-ghost btn-sm" href={`/admin/users/${u.id}`}>Edit</a></div></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      ) : null}

      {active === 'servers' ? (
        <Card tight>
          <div style={{ padding: '14px 16px 0' }}><CardHeader title="All servers" sub={`${servers.length} across all tenants`} action={<ServerIcon size={14} />} /></div>
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Server</th><th>Owner</th><th>VM</th><th className="num">vCPU</th><th className="num">Memory</th><th className="num">Disk</th><th>Address</th><th></th></tr></thead>
              <tbody>
                {servers.map((s) => (
                  <tr key={s.id}>
                    <td data-label="Server"><a href={`#/servers/${s.id}/overview`} style={{ fontWeight: 500 }}>{s.name}</a></td>
                    <td data-label="Owner">{s.ownerId ?? '—'}</td>
                    <td data-label="VM" className="mono">{s.vmid}</td>
                    <td data-label="vCPU" className="num">{s.cpu}</td>
                    <td data-label="Memory" className="num">{gib(s.memory)}</td>
                    <td data-label="Disk" className="num">{gib(s.disk)}</td>
                    <td data-label="Address" className="mono">{s.ip ?? '—'}</td>
                    <td data-label=""><div className="row-actions"><a className="btn btn-ghost btn-sm" href={`/admin/servers/${s.id}`}>Legacy</a></div></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div style={{ padding: '10px 16px', color: 'var(--muted-2)', fontSize: 11.5 }}>Fleet totals: {gib(totals.memory)} memory · {bytes(totals.disk)} disk</div>
        </Card>
      ) : null}

      {active === 'nodes' ? (
        <Card tight>
          <div style={{ padding: '14px 16px 0' }}><CardHeader title="Nodes" sub="Proxmox endpoints and storage mapping" action={<HardDrive size={14} />} /></div>
          {nodes.error ? <div style={{ padding: 16 }}><ErrorState error={nodes.error} onRetry={nodes.refresh} /></div> : null}
          {nodes.loading ? <div style={{ padding: 16 }}><Skeleton h={80} /></div> : (
            <div className="table-wrap">
              <table className="responsive">
                <thead><tr><th>Name</th><th>Endpoint</th><th>TLS</th><th>VM storage</th><th>Backup</th><th className="num">Servers</th><th className="num">Memory</th><th className="num">Disk</th></tr></thead>
                <tbody>
                  {(nodes.data ?? []).map((n) => (
                    <tr key={n.id}>
                      <td data-label="Name">{n.name}<span className="sub">{n.cluster}</span></td>
                      <td data-label="Endpoint" className="mono">{n.fqdn}:{n.port}</td>
                      <td data-label="TLS">{n.verify_tls ? 'verified' : <span className="badge badge-warn">disabled</span>}</td>
                      <td data-label="VM storage">{n.vm_storage}</td>
                      <td data-label="Backup">{n.backup_storage}</td>
                      <td data-label="Servers" className="num">{n.servers_count}</td>
                      <td data-label="Memory" className="num">{gib(n.memory_allocated)} / {gib(n.memory)}</td>
                      <td data-label="Disk" className="num">{bytes(n.disk_allocated)} / {bytes(n.disk)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      ) : null}

      {active === 'ipam' ? (
        <div className="stack">
          <Card>
            <CardHeader title="Address pools" action={<Network size={14} />} />
            {pools.error ? <ErrorState error={pools.error} onRetry={pools.refresh} /> : null}
            {pools.loading ? <Skeleton h={50} /> : (
              <div className="table-wrap">
                <table className="responsive">
                  <thead><tr><th>Pool</th><th className="num">Addresses</th><th className="num">Nodes</th></tr></thead>
                  <tbody>
                    {(pools.data ?? []).map((p) => (
                      <tr key={p.id}><td data-label="Pool">{p.name}</td><td data-label="Addresses" className="num">{p.addresses_count}</td><td data-label="Nodes" className="num">{p.nodes_count}</td></tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Card>
          <Card>
            <CardHeader title={`Addresses${firstPool ? ` — ${firstPool.name}` : ''}`} />
            {addresses.error ? <ErrorState error={addresses.error} onRetry={addresses.refresh} /> : null}
            {addresses.loading ? <Skeleton h={60} /> : (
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
          </Card>
        </div>
      ) : null}

      {active === 'locations' ? (
        <Card tight>
          <div style={{ padding: '14px 16px 0' }}><CardHeader title="Locations" action={<MapPin size={14} />} /></div>
          {locations.error ? <div style={{ padding: 16 }}><ErrorState error={locations.error} onRetry={locations.refresh} /></div> : null}
          {locations.loading ? <div style={{ padding: 16 }}><Skeleton h={50} /></div> : (
            <div className="table-wrap">
              <table className="responsive">
                <thead><tr><th>Code</th><th>Description</th><th className="num">Nodes</th><th className="num">Servers</th></tr></thead>
                <tbody>
                  {(locations.data ?? []).map((l) => (
                    <tr key={l.id}><td data-label="Code" className="mono">{l.short_code}</td><td data-label="Description">{l.description}</td><td data-label="Nodes" className="num">{l.nodes_count}</td><td data-label="Servers" className="num">{l.servers_count}</td></tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      ) : null}

      {active === 'keys' ? (
        <Card>
          <CardHeader title="Application keys" sub="Secrets are hashed; create and revoke them from Account settings." action={<KeyRound size={14} />} />
          {tokens.error ? <ErrorState error={tokens.error} onRetry={tokens.refresh} /> : null}
          {tokens.loading ? <Skeleton h={50} /> : (tokens.data ?? []).length === 0 ? (
            <EmptyState icon={<KeyRound size={17} />} title="No application keys" body="Create one from Account settings. The secret is shown once." action={<a className="btn btn-secondary btn-sm" href="#/account">Open account</a>} />
          ) : (
            <div className="table-wrap">
              <table className="responsive">
                <thead><tr><th>Name</th><th>Created</th><th>Last used</th><th></th></tr></thead>
                <tbody>
                  {(tokens.data ?? []).map((t: any) => (
                    <tr key={t.id}>
                      <td data-label="Name">{t.name}<span className="sub mono">id {t.id}</span></td>
                      <td data-label="Created">{t.created_at ? date(t.created_at) : '—'}</td>
                      <td data-label="Last used">{t.last_used_at ? date(t.last_used_at) : 'never'}</td>
                      <td data-label=""><div className="row-actions"><Button size="sm" variant="ghost" onClick={() => revoke(t.id, t.name)}>Revoke</Button></div></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      ) : null}

      <div style={{ marginTop: 14, color: 'var(--muted-2)', fontSize: 11.5, display: 'flex', gap: 6, alignItems: 'center' }}>
        <Shield size={12} /> Administrator view. Destructive account, node and server operations remain in the legacy panel.
      </div>
    </>
  )
}
