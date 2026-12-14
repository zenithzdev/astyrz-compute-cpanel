import { useEffect, useMemo, useState } from 'react'
import { AlertTriangle, ExternalLink, Save, Wrench } from 'lucide-react'
import type { Server, TemplateGroup } from '../../lib/types'
import { reinstall, renameServer, templateGroups } from '../../lib/api'
import { gib, bytes } from '../../lib/format'
import { useToast } from '../../components/Toasts'
import { Button, Card, CardHeader, ErrorState, Input, InlineNote, Modal, Select, Skeleton } from '../../components/ui'

export default function SettingsTab({ server }: { server: Server }) {
  const { push } = useToast()
  const [name, setName] = useState(server.name)
  const [hostname, setHostname] = useState(server.hostname)
  const [saving, setSaving] = useState(false)
  const [groups, setGroups] = useState<TemplateGroup[]>([])
  const [groupsError, setGroupsError] = useState<Error | null>(null)
  const [groupsLoading, setGroupsLoading] = useState(true)
  const [reinstallOpen, setReinstallOpen] = useState(false)
  const [groupUuid, setGroupUuid] = useState('')
  const [templateUuid, setTemplateUuid] = useState('')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [working, setWorking] = useState(false)

  useEffect(() => {
    setName(server.name)
    setHostname(server.hostname)
  }, [server.name, server.hostname])

  useEffect(() => {
    let cancelled = false
    setGroupsLoading(true)
    templateGroups(server.id)
      .then((g) => {
        if (cancelled) return
        setGroups(g)
        setGroupUuid(g[0]?.uuid ?? '')
        setGroupsError(null)
      })
      .catch((err) => !cancelled && setGroupsError(err instanceof Error ? err : new Error(String(err))))
      .finally(() => !cancelled && setGroupsLoading(false))
    return () => {
      cancelled = true
    }
  }, [server.id])

  const activeTemplates = useMemo(() => groups.find((g) => g.uuid === groupUuid)?.templates ?? [], [groups, groupUuid])
  useEffect(() => {
    setTemplateUuid(activeTemplates[0]?.uuid ?? '')
  }, [groupUuid, activeTemplates])

  const saveName = async () => {
    setSaving(true)
    try {
      await renameServer(server.id, name.trim(), hostname.trim())
      push('Server updated', 'Name and hostname were saved.', 'ok')
    } catch (err) {
      push('Could not update', err instanceof Error ? err.message : 'The panel rejected the change.', 'err')
    } finally {
      setSaving(false)
    }
  }

  const doReinstall = async () => {
    if (confirm !== server.name) {
      push('Confirmation does not match', 'Type the exact server name to continue.', 'err')
      return
    }
    setWorking(true)
    try {
      await reinstall(server.id, templateUuid, password)
      push('Reinstall queued', 'The VM will be rebuilt. This can take several minutes.', 'ok')
      setReinstallOpen(false)
      setPassword('')
      setConfirm('')
    } catch (err) {
      push('Reinstall failed to queue', err instanceof Error ? err.message : 'The node rejected the request.', 'err')
    } finally {
      setWorking(false)
    }
  }

  const dirty = name !== server.name || hostname !== server.hostname

  return (
    <div className="split">
      <div className="stack">
        <Card>
          <CardHeader title="Identity" sub="Display name and guest hostname" action={<a className="btn btn-ghost btn-sm" href={`/server/${server.id}/settings`}>Legacy <ExternalLink size={12} /></a>} />
          <div className="stack">
            <div className="form-grid">
              <Input label="Server name" value={name} onChange={(e) => setName(e.target.value)} maxLength={191} />
              <Input label="Hostname" value={hostname} onChange={(e) => setHostname(e.target.value)} maxLength={191} placeholder="vm.example.com" />
            </div>
            <div className="row">
              <Button size="sm" variant="primary" onClick={saveName} loading={saving} disabled={!dirty || !name.trim()}><Save size={13} /> Save changes</Button>
              {dirty ? <span className="muted" style={{ fontSize: 11 }}>Unsaved changes</span> : null}
            </div>
          </div>
        </Card>

        <Card>
          <CardHeader title="Reinstall operating system" sub="Reprovisions the VM from a template. Destroys the current disk." action={<Wrench size={14} />} />
          {groupsError ? <ErrorState error={groupsError} /> : null}
          {groupsLoading ? (
            <Skeleton h={34} />
          ) : (
            <div className="stack">
              <p className="muted" style={{ fontSize: 12 }}>
                {groups.length === 0 ? 'No template groups are available for this node.' : `${groups.length} template groups are available from the node.`}
              </p>
              <div><Button size="sm" variant="secondary" onClick={() => setReinstallOpen(true)} disabled={groups.length === 0}>Reinstall…</Button></div>
            </div>
          )}
        </Card>
      </div>

      <div className="stack">
        <Card>
          <CardHeader title="Metadata" />
          <dl className="kv">
            <dt>Server ID</dt><dd className="mono">{server.id}</dd>
            <dt>VM ID</dt><dd className="mono">{server.vmid}</dd>
            <dt>Node</dt><dd className="mono">{server.nodeId}</dd>
            <dt>Primary address</dt><dd className="mono">{server.ip ?? '—'}</dd>
            <dt>vCPU</dt><dd>{server.cpu}</dd>
            <dt>Memory</dt><dd>{gib(server.memory)}</dd>
            <dt>Disk</dt><dd>{bytes(server.disk)}</dd>
            <dt>Transient state</dt><dd>{server.transient ?? 'none'}</dd>
          </dl>
        </Card>
        <InlineNote tone="warn">
          Suspension, allocation changes and network limits remain administrator operations in the legacy panel and are not duplicated here.
        </InlineNote>
      </div>

      <Modal
        open={reinstallOpen}
        onClose={() => setReinstallOpen(false)}
        title="Reinstall server"
        width={540}
        footer={<><Button size="sm" onClick={() => setReinstallOpen(false)}>Cancel</Button><Button size="sm" variant="danger" onClick={doReinstall} loading={working} disabled={!templateUuid || password.length < 8 || confirm !== server.name}>Reinstall</Button></>}
      >
        <div className="row" style={{ color: 'var(--warn)' }}><AlertTriangle size={15} /> This erases the current disk and cannot be undone.</div>
        <Select label="Template group" value={groupUuid} onChange={(e) => setGroupUuid(e.target.value)}>
          {groups.map((g) => <option key={g.uuid} value={g.uuid}>{g.name}</option>)}
        </Select>
        <Select label="Operating system" value={templateUuid} onChange={(e) => setTemplateUuid(e.target.value)}>
          {activeTemplates.map((t) => <option key={t.uuid} value={t.uuid}>{t.name}</option>)}
        </Select>
        <Input label="Guest root password" type="password" value={password} onChange={(e) => setPassword(e.target.value)} hint="At least 8 characters. Never stored in the browser." />
        <Input label={`Type "${server.name}" to confirm`} value={confirm} onChange={(e) => setConfirm(e.target.value)} placeholder={server.name} />
      </Modal>
    </div>
  )
}
