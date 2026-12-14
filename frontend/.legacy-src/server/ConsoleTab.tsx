import { useState } from 'react'
import { ExternalLink, MonitorPlay, RefreshCw, ShieldAlert, Terminal } from 'lucide-react'
import type { ConsoleCredentials, Server } from '../../lib/types'
import { consoleSession, consoleUrl } from '../../lib/api'
import { Button, Card, CardHeader, ErrorState, InlineNote, Skeleton } from '../../components/ui'

type Kind = 'novnc' | 'xtermjs'

export default function ConsoleTab({ server }: { server: Server }) {
  const [kind, setKind] = useState<Kind>('novnc')
  const [creds, setCreds] = useState<ConsoleCredentials | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<Error | null>(null)

  const request = async () => {
    setLoading(true)
    setError(null)
    try {
      setCreds(await consoleSession(server.id, kind))
    } catch (err) {
      setError(err instanceof Error ? err : new Error(String(err)))
    } finally {
      setLoading(false)
    }
  }

  const open = () => {
    if (!creds) return
    window.open(consoleUrl(creds, kind), '_blank', 'noopener,noreferrer')
  }

  const target = creds?.fqdn ? `${creds.fqdn}:${creds.port}` : null

  return (
    <div className="split">
      <Card>
        <CardHeader
          title="Console"
          sub="A console session is minted by the existing Proxmox integration. Nothing is simulated."
          action={<Button size="sm" variant="ghost" onClick={request} loading={loading}><RefreshCw size={13} /> {creds ? 'New session' : 'Request session'}</Button>}
        />
        {error ? <ErrorState error={error} onRetry={request} /> : null}

        {!creds && !error ? (
          <div className="stack">
            <div className="row" style={{ gap: 8 }}>
              <button className={`btn ${kind === 'novnc' ? 'btn-primary' : 'btn-secondary'} btn-sm`} onClick={() => setKind('novnc')}><MonitorPlay size={13} /> Graphical (noVNC)</button>
              <button className={`btn ${kind === 'xtermjs' ? 'btn-primary' : 'btn-secondary'} btn-sm`} onClick={() => setKind('xtermjs')}><Terminal size={13} /> Serial (xterm)</button>
            </div>
            <p className="muted" style={{ fontSize: 12.5, maxWidth: '70ch' }}>
              The panel creates a short-lived Proxmox credential scoped to this VM (<code>VM.Audit, VM.Console</code>) and returns a console ticket.
              Request a session to reveal the target and open it.
            </p>
            <div><Button variant="primary" size="sm" onClick={request} loading={loading}>Request console session</Button></div>
          </div>
        ) : null}

        {loading && !creds ? <div className="stack"><Skeleton h={12} w="40%" /><Skeleton h={12} w="60%" /><Skeleton h={34} w="30%" /></div> : null}

        {creds ? (
          <div className="stack">
            <dl className="kv">
              <dt>Transport</dt><dd>{creds.kind === 'coterm' ? 'Coterm proxy' : 'Direct Proxmox noVNC'}</dd>
              <dt>Target</dt><dd className="mono">{target ?? '—'}</dd>
              <dt>Mode</dt><dd>{kind === 'novnc' ? 'Graphical' : 'Serial terminal'}</dd>
              <dt>State</dt><dd>{server.stateKnown ? server.state : 'unknown'}</dd>
            </dl>
            <div className="row">
              <Button variant="primary" onClick={open} disabled={!creds}>Open console <ExternalLink size={13} /></Button>
              <span className="muted" style={{ fontSize: 11.5 }}>Opens in a new tab. The ticket is single-use and short-lived.</span>
            </div>
          </div>
        ) : null}
      </Card>

      <div className="stack">
        <Card>
          <CardHeader title="Session scope" />
          <ul className="plain-list">
            <li>Credential expires within 24 hours.</li>
            <li>Only this VM (<span className="mono">VM {server.vmid}</span>) is exposed.</li>
            <li>No panel credentials are sent to the browser.</li>
            <li>The console endpoint is the node itself; this deployment has no WebSocket proxy yet.</li>
          </ul>
        </Card>
        <InlineNote tone="warn">
          <span className="row" style={{ gap: 6 }}><ShieldAlert size={13} /> The browser connects directly to the Proxmox node, which currently uses a self-signed certificate. A dedicated WebSocket proxy is on the roadmap.</span>
        </InlineNote>
      </div>
    </div>
  )
}
