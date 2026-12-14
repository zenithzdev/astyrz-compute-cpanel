import { useEffect, useState } from 'react'
import { ArrowDown, ArrowUp, HardDrive, Save } from 'lucide-react'
import type { BootDevice, Server } from '../../lib/types'
import { bootOrder, saveBootOrder } from '../../lib/api'
import { bytes } from '../../lib/format'
import { useToast } from '../../components/Toasts'
import { Button, Card, CardHeader, EmptyState, ErrorState, InlineNote, Skeleton } from '../../components/ui'

export default function StartupTab({ server }: { server: Server }) {
  const { push } = useToast()
  const [boot, setBoot] = useState<BootDevice[]>([])
  const [unused, setUnused] = useState<BootDevice[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<Error | null>(null)
  const [saving, setSaving] = useState(false)

  const load = async () => {
    setLoading(true)
    setError(null)
    try {
      const res = await bootOrder(server.id)
      setBoot(res.boot)
      setUnused(res.unused)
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

  const move = (index: number, delta: number) => {
    const next = [...boot]
    const target = index + delta
    if (target < 0 || target >= next.length) return
    ;[next[index], next[target]] = [next[target], next[index]]
    setBoot(next)
  }

  const save = async () => {
    setSaving(true)
    try {
      await saveBootOrder(server.id, boot.map((b) => b.interface))
      push('Boot order saved', 'The device order was written to the virtual machine.', 'ok')
    } catch (err) {
      push('Could not save boot order', err instanceof Error ? err.message : 'The node rejected the change.', 'err')
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="split">
      <Card>
        <CardHeader
          title="Boot order"
          sub="Read from the VM configuration; saving is applied through Proxmox."
          action={<Button size="sm" variant="ghost" onClick={load} disabled={loading}>Reload</Button>}
        />
        {error ? <ErrorState error={error} onRetry={load} /> : null}
        {loading ? (
          <div className="stack"><Skeleton h={40} /><Skeleton h={40} /><Skeleton h={40} /></div>
        ) : boot.length === 0 ? (
          <EmptyState icon={<HardDrive size={18} />} title="No boot devices" body="The node returned an empty boot order for this VM." />
        ) : (
          <div className="stack">
            {boot.map((device, index) => (
              <div key={device.interface} className="device-row">
                <div className="device-order">{index + 1}</div>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ fontWeight: 500 }}>{device.media_name || device.interface}</div>
                  <div className="muted" style={{ fontSize: 11 }}>
                    {device.interface} · {device.is_primary_disk ? 'primary disk' : device.is_media ? 'media' : 'device'} · {bytes(device.size)}
                  </div>
                </div>
                <div className="mini-actions">
                  <button className="icon-btn" onClick={() => move(index, -1)} disabled={index === 0} aria-label="Move up"><ArrowUp size={14} /></button>
                  <button className="icon-btn" onClick={() => move(index, 1)} disabled={index === boot.length - 1} aria-label="Move down"><ArrowDown size={14} /></button>
                </div>
              </div>
            ))}
            <div className="row" style={{ marginTop: 4 }}>
              <Button size="sm" variant="primary" onClick={save} loading={saving}><Save size={13} /> Save order</Button>
              <span className="muted" style={{ fontSize: 11 }}>Changes apply on the next boot.</span>
            </div>
          </div>
        )}
      </Card>

      <div className="stack">
        <Card>
          <CardHeader title="Not in boot order" />
          {loading ? <Skeleton h={30} /> : unused.length === 0 ? (
            <p className="muted" style={{ fontSize: 12 }}>Every attached device is already in the boot order.</p>
          ) : (
            <div className="stack" style={{ gap: 8 }}>
              {unused.map((d) => (
                <div key={d.interface} className="spread" style={{ fontSize: 12 }}>
                  <span>{d.media_name || d.interface}</span>
                  <span className="muted mono">{d.interface}</span>
                </div>
              ))}
            </div>
          )}
        </Card>
        <InlineNote>
          ISO mounting and media changes are managed by the existing hardware settings. <a href={`/server/${server.id}/settings`} style={{ color: 'var(--text)', textDecoration: 'underline' }}>Open in legacy panel</a>.
        </InlineNote>
      </div>
    </div>
  )
}
