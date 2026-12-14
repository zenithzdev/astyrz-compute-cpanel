import { useEffect, useState } from 'react'
import { Archive, Plus, RefreshCw, RotateCcw, Trash2, TriangleAlert } from 'lucide-react'
import type { Server } from '../../lib/types'
import { backups as fetchBackups, createBackup, deleteBackup, restoreBackup } from '../../lib/api'
import { bytes, date } from '../../lib/format'
import { useToast } from '../../components/Toasts'
import { Button, Card, CardHeader, EmptyState, ErrorState, Input, InlineNote, Modal, Skeleton } from '../../components/ui'

interface Item {
  uuid: string
  name: string
  size: number
  is_successful: boolean
  is_locked: boolean
  created_at: string
  completed_at: string | null
}

export default function BackupsTab({ server }: { server: Server }) {
  const { push } = useToast()
  const [items, setItems] = useState<Item[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<Error | null>(null)
  const [limit, setLimit] = useState<number | null>(null)
  const [busy, setBusy] = useState('')
  const [createOpen, setCreateOpen] = useState(false)
  const [name, setName] = useState('')
  const [target, setTarget] = useState<Item | null>(null)
  const [mode, setMode] = useState<'restore' | 'delete' | null>(null)

  const load = async () => {
    setLoading(true)
    setError(null)
    try {
      const res = await fetchBackups(server.id)
      setItems((res.items as Item[]) ?? [])
      setLimit(res.limit)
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

  const create = async () => {
    if (!name.trim()) return
    setBusy('create')
    try {
      await createBackup(server.id, name.trim())
      push('Backup queued', 'The node accepted the job. Creation can take several minutes; refresh to see it.', 'ok')
      setCreateOpen(false)
      setName('')
      window.setTimeout(load, 4000)
    } catch (err) {
      push('Backup failed to queue', err instanceof Error ? err.message : 'The node rejected the request.', 'err')
    } finally {
      setBusy('')
    }
  }

  const remove = async (item: Item) => {
    setBusy(item.uuid)
    try {
      await deleteBackup(server.id, item.uuid)
      push('Backup deleted', item.name, 'ok')
      setMode(null)
      setTarget(null)
      await load()
    } catch (err) {
      push('Delete failed', err instanceof Error ? err.message : 'The node rejected the request.', 'err')
    } finally {
      setBusy('')
    }
  }

  const restore = async (item: Item) => {
    setBusy(item.uuid)
    try {
      await restoreBackup(server.id, item.uuid)
      push('Restore queued', 'The VM will be overwritten from this backup. Watch the state on the overview.', 'ok')
      setMode(null)
      setTarget(null)
    } catch (err) {
      push('Restore failed to queue', err instanceof Error ? err.message : 'The node rejected the request.', 'err')
    } finally {
      setBusy('')
    }
  }

  const atLimit = limit !== null && items.length >= limit

  return (
    <>
      <Card tight>
        <div style={{ padding: '14px 16px 12px' }}>
          <CardHeader
            title="Backups"
            sub={limit === null ? 'Stored on the node backup storage' : `${items.length} of ${limit} allowed`}
            action={
              <div className="row">
                <Button size="sm" variant="ghost" onClick={load} disabled={loading}><RefreshCw size={13} /> Refresh</Button>
                <Button size="sm" variant="primary" onClick={() => setCreateOpen(true)} disabled={atLimit} title={atLimit ? 'Backup limit reached' : undefined}><Plus size={13} /> New backup</Button>
              </div>
            }
          />
        </div>
        {error ? <div style={{ padding: 16 }}><ErrorState error={error} onRetry={load} /></div> : null}
        {loading ? (
          <div style={{ padding: 16 }}><div className="skel-rows">{Array.from({ length: 3 }).map((_, i) => <div className="skel-row" key={i}><Skeleton h={12} w="35%" /><Skeleton h={12} w="18%" /><Skeleton h={12} w="12%" /></div>)}</div></div>
        ) : items.length === 0 ? (
          <EmptyState
            icon={<Archive size={18} />}
            title="No backups yet"
            body="Create a backup to snapshot this virtual machine to the node backup storage. Nothing is fabricated: this list comes from the panel database."
            action={<Button size="sm" variant="secondary" onClick={() => setCreateOpen(true)}><Plus size={13} /> Create backup</Button>}
          />
        ) : (
          <div className="table-wrap">
            <table className="responsive">
              <thead><tr><th>Name</th><th>Created</th><th className="num">Size</th><th>Status</th><th></th></tr></thead>
              <tbody>
                {items.map((b) => (
                  <tr key={b.uuid}>
                    <td data-label="Name"><span style={{ fontWeight: 500 }}>{b.name}</span><span className="sub mono">{b.uuid.slice(0, 8)}</span></td>
                    <td data-label="Created">{date(b.created_at)}</td>
                    <td data-label="Size" className="num">{bytes(b.size)}</td>
                    <td data-label="Status"><span className={`state state-${b.is_successful ? 'ok' : 'warn'}`}><i />{b.is_successful ? 'successful' : 'incomplete'}{b.is_locked ? ' · locked' : ''}</span></td>
                    <td data-label="">
                      <div className="row-actions">
                        <Button size="sm" variant="ghost" onClick={() => { setTarget(b); setMode('restore') }} title="Restore" disabled={busy === b.uuid}><RotateCcw size={13} /></Button>
                        <Button size="sm" variant="ghost" onClick={() => { setTarget(b); setMode('delete') }} title="Delete" disabled={busy === b.uuid}><Trash2 size={13} /></Button>
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      <div style={{ marginTop: 12 }}>
        <InlineNote tone="warn">
          Restoring replaces the current disk contents with the backup. The VM is stopped during the operation. Limits and throttles are enforced by the existing panel configuration.
        </InlineNote>
      </div>

      <Modal open={createOpen} onClose={() => setCreateOpen(false)} title="Create backup" footer={<><Button size="sm" onClick={() => setCreateOpen(false)}>Cancel</Button><Button size="sm" variant="primary" onClick={create} loading={busy === 'create'} disabled={!name.trim()}>Queue backup</Button></>}>
        <Input label="Backup name" value={name} onChange={(e) => setName(e.target.value)} maxLength={40} placeholder={`${server.name}-manual`} autoFocus />
        <p className="muted" style={{ fontSize: 11.5 }}>Snapshot mode, zstd compression, stored on the node backup storage. The panel records the job immediately and monitors it in the background.</p>
      </Modal>

      <Modal open={mode === 'delete'} onClose={() => { setMode(null); setTarget(null) }} title="Delete backup" footer={<><Button size="sm" onClick={() => setMode(null)}>Cancel</Button><Button size="sm" variant="danger" onClick={() => target && remove(target)} loading={busy === target?.uuid}>Delete permanently</Button></>}>
        <p style={{ fontSize: 12.5 }}>Delete <strong>{target?.name}</strong>? This removes the archive from the node. It cannot be undone.</p>
      </Modal>

      <Modal open={mode === 'restore'} onClose={() => { setMode(null); setTarget(null) }} title="Restore backup" footer={<><Button size="sm" onClick={() => setMode(null)}>Cancel</Button><Button size="sm" variant="primary" onClick={() => target && restore(target)} loading={busy === target?.uuid}>Restore</Button></>}>
        <div className="row" style={{ color: 'var(--warn)' }}><TriangleAlert size={15} /> This overwrites the current disk.</div>
        <p style={{ fontSize: 12.5 }}>Restore <strong>{target?.name}</strong> ({bytes(target?.size)}) onto <strong>{server.name}</strong>? The VM will be stopped and restored from the archive.</p>
      </Modal>
    </>
  )
}
