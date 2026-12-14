import { useEffect, useState } from 'react'
import { Network, Save } from 'lucide-react'
import type { Server } from '../../lib/types'
import { networkSettings, saveNetworkSettings } from '../../lib/api'
import { useToast } from '../../components/Toasts'
import { Button, Card, CardHeader, ErrorState, InlineNote, Skeleton } from '../../components/ui'

export default function NetworkTab({ server }: { server: Server }) {
  const { push } = useToast()
  const [nameservers, setNameservers] = useState('')
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<Error | null>(null)
  const [saving, setSaving] = useState(false)

  const load = async () => {
    setLoading(true)
    setError(null)
    try {
      const ns = await networkSettings(server.id)
      setNameservers(ns.join('\n'))
    } catch (err) {
      setError(err instanceof Error ? err : new Error(String(err)))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void load()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [server.id])

  const save = async () => {
    const list = nameservers.split(/[\s,]+/).map((v) => v.trim()).filter(Boolean)
    const invalid = list.filter((ip) => !/^[0-9a-fA-F:.]+$/.test(ip))
    if (invalid.length) {
      push('Check the resolvers', `Not an address: ${invalid.join(', ')}`, 'err')
      return
    }
    setSaving(true)
    try {
      await saveNetworkSettings(server.id, list)
      push('Network settings saved', 'Resolver configuration was written to the guest.', 'ok')
    } catch (err) {
      push('Could not save', err instanceof Error ? err.message : 'The node rejected the change.', 'err')
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="split">
      <Card>
        <CardHeader title="Network" sub="Addresses are assigned from the pool; resolvers are written through the panel." action={<Button size="sm" variant="ghost" onClick={load} disabled={loading}>Reload</Button>} />
        {error ? <ErrorState error={error} onRetry={load} /> : null}
        {loading ? (
          <div className="stack"><Skeleton h={12} w="30%" /><Skeleton h={70} /><Skeleton h={30} w="30%" /></div>
        ) : (
          <div className="stack">
            {server.addresses.length === 0 ? (
              <InlineNote tone="warn">No IP address is assigned to this server in the panel database.</InlineNote>
            ) : (
              <div className="table-wrap">
                <table className="responsive">
                  <thead><tr><th>Address</th><th>Gateway</th><th>MAC</th><th>Type</th></tr></thead>
                  <tbody>
                    {server.addresses.map((a) => (
                      <tr key={a.address}>
                        <td data-label="Address" className="mono">{a.address}/{a.cidr}</td>
                        <td data-label="Gateway" className="mono">{a.gateway}</td>
                        <td data-label="MAC" className="mono">{a.mac_address}</td>
                        <td data-label="Type">{a.type}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <label className="field">
              <span className="field-label">DNS resolvers</span>
              <textarea rows={4} value={nameservers} onChange={(e) => setNameservers(e.target.value)} placeholder={'1.1.1.1\n8.8.8.8'} />
              <span className="field-hint">One address per line. Writes to the guest network configuration.</span>
            </label>
            <div><Button size="sm" variant="primary" onClick={save} loading={saving}><Save size={13} /> Save resolvers</Button></div>
          </div>
        )}
      </Card>

      <div className="stack">
        <Card>
          <CardHeader title="Rate limits" />
          {server.bandwidthLimit ? (
            <dl className="kv">
              <dt>Limit</dt><dd>{server.bandwidthLimit} bytes</dd>
              <dt>Used</dt><dd>{server.bandwidthUsed} bytes</dd>
            </dl>
          ) : (
            <p className="muted" style={{ fontSize: 12 }}>No bandwidth limit is configured for this server.</p>
          )}
          <InlineNote>Rate limits are synchronised from the node every 10 minutes by the existing scheduler.</InlineNote>
        </Card>
        <InlineNote tone="warn">
          Primary address changes and port speed are privileged operations. <a href={`/server/${server.id}/settings/network`} style={{ color: 'var(--text)', textDecoration: 'underline' }}>Open legacy network settings</a>.
        </InlineNote>
      </div>
    </div>
  )
}
