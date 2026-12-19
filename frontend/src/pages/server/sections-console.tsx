import { useCallback, useEffect, useRef, useState } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import { Copy, Eraser, ExternalLink, Maximize2, MonitorPlay, RefreshCcw, Terminal } from 'lucide-react'
import { api } from '../../lib/api'
import { Badge, Button, Card, ErrorNote, Rows, SectionTitle, toast } from '../../ui'
import { useServer } from './ServerLayout'

/// Browser console. The browser only ever receives a short-lived single-use ticket; the node token
/// stays server side and the websocket is proxied by our API.
export function ConsoleSection() {
  const { detail } = useServer()
  const [params] = useSearchParams()
  const popout = params.get('popout') === '1'
  const containerRef = useRef<HTMLDivElement | null>(null)
  const rfbRef = useRef<{
    disconnect: () => void
    sendKey?: (keysym: number, code: string, down: boolean) => void
    sendCtrlAltDel?: () => void
  } | null>(null)
  const [status, setStatus] = useState<'idle' | 'connecting' | 'connected' | 'error'>('idle')
  const [error, setError] = useState<string | null>(null)
  const [expiresAt, setExpiresAt] = useState<number | null>(null)

  const connect = useCallback(async () => {
    if (!containerRef.current) return
    setStatus('connecting')
    setError(null)
    try {
      const res = await api.post<{
        ticket: string
        ws_path: string
        expires_in_secs?: number
        password?: string | null
      }>(`/vms/${detail.vm.id}/console`)
      const proto = window.location.protocol === 'https:' ? 'wss' : 'ws'
      const url = `${proto}://${window.location.host}${res.ws_path}?ticket=${encodeURIComponent(res.ticket)}`
      const mod = await import('@novnc/novnc')
      // Proxmox starts the VNC server with a per-session password; noVNC must send it or
      // the guest closes the connection right after the WebSocket handshake.
      const vncPassword = res.password ?? ''
      const RFB = (mod.default ?? mod) as new (
        target: HTMLElement,
        url: string,
        opts?: object,
      ) => {
        disconnect: () => void
        scaleViewport: boolean
        resizeSession: boolean
        sendCredentials: (c: { password: string }) => void
        addEventListener: (ev: string, cb: () => void) => void
      }
      const rfb = new RFB(containerRef.current, url, {
        credentials: { password: vncPassword },
      })
      rfb.scaleViewport = true
      rfb.resizeSession = true
      rfb.addEventListener('credentialsrequired', () =>
        rfb.sendCredentials({ password: vncPassword }),
      )
      rfb.addEventListener('connect', () => setStatus('connected'))
      rfb.addEventListener('disconnect', () => setStatus('idle'))
      rfbRef.current = rfb
      setExpiresAt(res.expires_in_secs ? Date.now() + res.expires_in_secs * 1000 : null)
    } catch (e) {
      setStatus('error')
      setError(e instanceof Error ? e.message : 'Console failed')
    }
  }, [detail.vm.id])

  // The console page exists to show the console: connect without making the user find a button.
  useEffect(() => {
    void connect()
  }, [connect])

  useEffect(() => () => rfbRef.current?.disconnect(), [])

  function fullscreen() {
    const el = containerRef.current?.parentElement
    if (el?.requestFullscreen) void el.requestFullscreen()
  }

  /** Ctrl+L clears the guest TTY. It is the one thing VNC itself cannot do. */
  function clearScreen() {
    const rfb = rfbRef.current
    if (!rfb?.sendKey) return
    rfb.sendKey(0xffe3, 'ControlLeft', true)
    rfb.sendKey(0x006c, 'KeyL', true)
    rfb.sendKey(0x006c, 'KeyL', false)
    rfb.sendKey(0xffe3, 'ControlLeft', false)
  }

  function ctrlAltDel() {
    rfbRef.current?.sendCtrlAltDel?.()
  }

  return (
    <div className={popout ? 'space-y-3' : 'space-y-4'}>
      {error && <ErrorNote>{error}</ErrorNote>}

      <Card padded={false} className="overflow-hidden">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-line bg-panel px-4 py-2.5">
          <div className="flex items-center gap-2 text-[13px] text-muted">
            <span className="flex items-center gap-1.5 font-medium text-ink">
              <MonitorPlay size={14} /> VNC console
            </span>
            {status === 'connected' && <Badge tone="ok">connected</Badge>}
            {status === 'connecting' && <Badge tone="warn">connecting</Badge>}
            {status === 'error' && <Badge tone="bad">error</Badge>}
            {status === 'idle' && <Badge tone="neutral">disconnected</Badge>}
          </div>
          <div className="flex gap-1.5">
            <Button size="sm" onClick={() => void connect()} disabled={status === 'connecting'}>
              <RefreshCcw size={12} /> {status === 'connected' ? 'Reconnect' : 'Connect'}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onClick={clearScreen}
              disabled={status !== 'connected'}
              title="Send Ctrl+L to clear the guest screen"
            >
              <Eraser size={12} /> <span className="max-sm:hidden">Clear</span>
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onClick={ctrlAltDel}
              disabled={status !== 'connected'}
              title="Send Ctrl+Alt+Del to the guest"
            >
              <RefreshCcw size={12} /> <span className="max-sm:hidden">Ctrl+Alt+Del</span>
            </Button>
            <a
              href={`/servers/${detail.vm.id}/console?popout=1`}
              target="_blank"
              rel="noopener noreferrer"
              className="inline-flex max-sm:hidden"
            >
              <Button size="sm" variant="ghost" title="Open the console in its own tab">
                <ExternalLink size={12} /> Pop out
              </Button>
            </a>
            <Button size="sm" variant="ghost" onClick={fullscreen} title="Enter fullscreen">
              <Maximize2 size={12} /> <span className="max-sm:hidden">Fullscreen</span>
            </Button>
          </div>
        </div>
        <div
          className={
            popout
              ? 'vnc-idle relative h-[calc(100vh-210px)] min-h-[420px] w-full'
              : 'vnc-idle relative aspect-[16/10] w-full'
          }
        >
          <div ref={containerRef} className="absolute inset-0" />
          {status === 'idle' && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 text-center">
              <span className="grid h-11 w-11 place-items-center rounded-lg border border-white/10 bg-white/[0.06] text-white/70">
                <Terminal size={19} />
              </span>
              <div>
                <p className="text-[13px] font-medium text-white/90">Console disconnected</p>
                <p className="mt-0.5 font-mono text-[11px] text-white/55">
                  Graphical VNC session · proxied by the panel
                </p>
              </div>
              <Button size="sm" variant="primary" onClick={() => void connect()}>
                Open console
              </Button>
            </div>
          )}
          {status === 'connecting' && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-black/70">
              <span className="h-5 w-5 animate-spin rounded-full border-2 border-white/20 border-t-white/80" />
              <p className="font-mono text-[11.5px] text-white/70">Negotiating VNC session…</p>
            </div>
          )}
          {status === 'error' && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/70 text-center">
              <div>
                <p className="text-[13px] font-medium text-white/90">Console could not connect</p>
                <p className="mt-0.5 max-w-[36ch] font-mono text-[11px] leading-relaxed text-white/55">
                  {error ?? 'The session could not be established.'}
                </p>
              </div>
              <Button size="sm" variant="primary" onClick={() => void connect()}>
                <RefreshCcw size={12} /> Retry
              </Button>
            </div>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-line bg-raised px-4 py-2 font-mono text-[11px] text-muted">
          <span>transport websocket</span>
          <span>ticket single-use</span>
          <span className="text-dim">
            {expiresAt ? `expires ${new Date(expiresAt).toLocaleTimeString()}` : 'no active ticket'}
          </span>
        </div>
      </Card>

      {!popout && (
        <SshHint
          vmId={detail.vm.id}
          ip={detail.network.find((n) => n.family === 4)?.address ?? null}
        />
      )}

      {!popout && (
      <Card>
        <SectionTitle>Session</SectionTitle>
        <Rows
          items={[
            { label: 'Status', value: status },
            { label: 'Ticket expires', value: expiresAt ? new Date(expiresAt).toLocaleTimeString() : '—' },
            { label: 'Transport', value: 'WebSocket, proxied by the panel', mono: false },
          ]}
        />
        <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
          The node API token never reaches the browser. Each console session uses a single-use ticket
          that expires quickly; closing the page or the ticket expiring ends the session.
        </p>
      </Card>
      )}
    </div>
  )
}

function SshHint({ vmId, ip }: { vmId: string; ip: string | null }) {
  const command = ip ? `ssh root@${ip}` : null
  return (
    <Card>
      <SectionTitle hint="credentials from Access credentials">SSH access</SectionTitle>
      {command ? (
        <div className="flex flex-wrap items-center gap-2">
          <code className="min-w-0 flex-1 overflow-x-auto rounded-md border border-line bg-raised px-3 py-2 font-mono text-[12.5px] text-ink">
            {command}
          </code>
          <Button
            size="sm"
            onClick={() => {
              void navigator.clipboard.writeText(command)
              toast('SSH command copied', 'ok')
            }}
          >
            <Copy size={12} /> Copy
          </Button>
        </div>
      ) : (
        <p className="text-[12.5px] leading-relaxed text-muted">
          No IPv4 address is assigned yet, so there is no SSH command to copy. The graphical console
          above remains available.
        </p>
      )}
      <p className="mt-2.5 text-[11.5px] leading-relaxed text-dim">
        The browser console is a graphical VNC session. For command-line work use SSH with the root
        password or the keys installed under{' '}
        <Link to={`/servers/${vmId}/ssh-keys`} className="font-medium text-accent hover:underline">
          SSH keys
        </Link>
        .
      </p>
    </Card>
  )
}

export function CopyButton({ value, label }: { value: string; label: string }) {
  return (
    <Button
      size="sm"
      variant="ghost"
      onClick={() => {
        void navigator.clipboard.writeText(value)
        toast(`${label} copied`, 'ok')
      }}
    >
      Copy
    </Button>
  )
}
