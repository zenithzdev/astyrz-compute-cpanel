import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { ArrowRight, LockKeyhole } from 'lucide-react'
import { useAuth } from '../lib/session'
import { Button, Input } from '../components/ui'

export default function Login() {
  const { user, login } = useAuth()
  const navigate = useNavigate()
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (user) navigate('/', { replace: true })
  }, [user, navigate])

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (busy) return
    setBusy(true)
    setError('')
    try {
      await login(email.trim(), password)
      navigate('/', { replace: true })
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Sign-in failed.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="login-wrap">
      <aside className="login-aside">
        <div className="login-brand">
          <div className="brand-mark" aria-hidden="true"><span /><span /><span /></div>
          <div className="brand-text"><strong>ASTYRZ</strong><span>Control Plane</span></div>
        </div>
        <div>
          <div className="login-copy">
            <h2>Infrastructure, without the noise.</h2>
            <p>A precise control surface for your virtual servers, network allocations and backups. Monochrome by design, so state is the only thing that carries colour.</p>
          </div>
          <div className="login-points">
            <div className="login-point"><i /> Live power state from Proxmox</div>
            <div className="login-point"><i /> Allocation and usage, computed server-side</div>
            <div className="login-point"><i /> Same account, same session, same data</div>
          </div>
        </div>
        <div className="login-meta"><span>Astyrz Compute</span><span>Control plane v1</span></div>
      </aside>

      <main className="login-main">
        <div className="login-box">
          <h1>Sign in</h1>
          <p>Use your existing Astyrz account. Nothing has moved.</p>
          <form className="login-form" onSubmit={submit}>
            {error ? <div className="login-error" role="alert">{error}</div> : null}
            <Input
              label="Email"
              type="email"
              autoComplete="username"
              value={email}
              onChange={(e) => setEmail(e.target.value)}
              placeholder="you@example.com"
              required
              autoFocus
            />
            <Input
              label="Password"
              type="password"
              autoComplete="current-password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder="••••••••••••"
              required
            />
            <Button type="submit" variant="primary" loading={busy} disabled={!email || !password}>
              <LockKeyhole size={14} /> Continue <ArrowRight size={14} />
            </Button>
          </form>
          <div className="login-foot">
            Sessions are issued by the existing panel and stay valid on both interfaces.
            <br />
            Need the previous interface? <a href="/">Open the legacy panel</a>.
          </div>
        </div>
      </main>
    </div>
  )
}
