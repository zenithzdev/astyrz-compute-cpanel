import { Link } from 'react-router-dom'
import { Play, Power, RotateCw, Square, Terminal } from 'lucide-react'
import type { Server } from '../lib/types'
import { bytes, gib, stateLabel } from '../lib/format'
import { StateBadge } from '../components/ui'

export function ServerCard({ server, onPower, busy }: { server: Server; onPower: (action: 'start' | 'shutdown' | 'restart' | 'kill') => void; busy?: string }) {
  const running = server.state === 'running'
  const stopped = server.state === 'stopped' || !server.stateKnown
  return (
    <article className="server-card">
      <div className="server-card-top">
        <div style={{ minWidth: 0 }}>
          <Link to={`/servers/${server.id}/overview`} className="server-name">{server.name}</Link>
          <div className="server-id">VM {server.vmid} · {server.ip ?? 'no address'}</div>
        </div>
        <StateBadge state={server.stateKnown ? server.state : server.transient ?? 'unknown'} />
      </div>

      <div className="server-specs">
        <div className="spec"><span>vCPU</span><strong>{server.cpu}</strong></div>
        <div className="spec"><span>Memory</span><strong>{gib(server.memory)}</strong></div>
        <div className="spec"><span>Disk</span><strong>{gib(server.disk)}</strong></div>
      </div>

      <div className="server-meta">
        <span>{server.stateKnown ? (server.cpuUsed === null ? 'live state' : `${Math.round(server.cpuUsed)}% CPU`) : 'state unavailable'}</span>
        {server.stateKnown && server.memoryUsed !== null ? <span>· {bytes(server.memoryUsed)} RAM in use</span> : null}
        {server.uptime ? <span>· up {Math.floor(server.uptime / 3600)}h</span> : null}
      </div>

      <div className="server-card-foot">
        <Link className="btn btn-ghost btn-sm" to={`/servers/${server.id}/overview`}>Manage</Link>
        <div className="mini-actions">
          <Link className="btn btn-ghost btn-sm" to={`/servers/${server.id}/console`} title="Console"><Terminal size={13} /></Link>
          {running ? (
            <>
              <button className="btn btn-ghost btn-sm" title="Restart" aria-label="Restart server" disabled={busy === 'restart'} onClick={() => onPower('restart')}><RotateCw size={13} /></button>
              <button className="btn btn-ghost btn-sm" title="Shut down" aria-label="Shut down server" disabled={busy === 'shutdown'} onClick={() => onPower('shutdown')}><Square size={12} /></button>
            </>
          ) : (
            <button className="btn btn-ghost btn-sm" title="Start" aria-label="Start server" disabled={busy === 'start' || !stopped} onClick={() => onPower('start')}><Play size={13} /></button>
          )}
          <span className={`state state-${running ? 'ok' : 'muted'}`} title={stateLabel(server.state)}><Power size={11} /></span>
        </div>
      </div>
    </article>
  )
}
