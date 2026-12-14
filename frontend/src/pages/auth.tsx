import { motion } from 'framer-motion'
import { ArrowRight } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Link, useNavigate } from 'react-router-dom'
import { api, ApiFailure } from '../lib/api'
import { useSession } from '../lib/session'
import { Button, ErrorNote, Field, Input } from '../ui'
import { BrandRow } from '../brand'

/// Turns any sign-in failure into something a customer can act on: locks and rate limits
/// carry the remaining wait, network faults say so instead of "Failed to fetch", and server
/// faults do not leak internals.
function loginError(err: unknown): { message: string; cooldown: number } {
  if (err instanceof ApiFailure) {
    const details = err.details as { retry_after_secs?: number } | undefined
    if (err.code === 'RATE_LIMITED') {
      const secs = details?.retry_after_secs ?? 60
      return {
        message:
          secs < 60
            ? `Too many attempts from this network. Try again in ${secs} seconds.`
            : `Too many attempts from this network. Try again in ${Math.ceil(secs / 60)} minutes.`,
        cooldown: secs,
      }
    }
    if (err.code === 'ACCOUNT_LOCKED') {
      // The API already says how many minutes are left.
      const mins = /in (\d+) minute/.exec(err.message)?.[1]
      return { message: err.message, cooldown: mins ? Number(mins) * 60 : 60 }
    }
    if (err.code === 'INVALID_CREDENTIALS') {
      return { message: 'That email and password do not match.', cooldown: 0 }
    }
    if (err.code === 'ACCOUNT_RESTRICTED') return { message: err.message, cooldown: 0 }
    if (err.status >= 500) {
      return {
        message: 'The panel is having trouble right now. Please try again in a moment.',
        cooldown: 0,
      }
    }
    if (Array.isArray(err.details)) {
      const details = err.details as Array<{ message: string }>
      return { message: details.map((d) => d.message).join(' ') || err.message, cooldown: 0 }
    }
    return { message: err.message, cooldown: 0 }
  }
  if (err instanceof TypeError) {
    return {
      message: 'Cannot reach the panel. Check your connection and try again.',
      cooldown: 0,
    }
  }
  return {
    message: err instanceof Error ? err.message : 'Something went wrong. Please try again.',
    cooldown: 0,
  }
}

export function AuthPage() {
  const { signIn, refresh } = useSession()
  const navigate = useNavigate()
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [totp, setTotp] = useState('')
  const [needTotp, setNeedTotp] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  // Seconds left before the button re-arms after a lock or a rate limit, so clicking again
  // cannot silently extend the wait.
  const [cooldown, setCooldown] = useState(0)

  useEffect(() => {
    if (cooldown <= 0) return
    const t = window.setInterval(() => setCooldown((c) => Math.max(0, c - 1)), 1000)
    return () => window.clearInterval(t)
  }, [cooldown])

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    if (cooldown > 0) return
    setBusy(true)
    setError(null)
    try {
      const res = await signIn(email, password, needTotp ? totp : undefined)
      if (res.totpRequired) {
        setNeedTotp(true)
      } else {
        navigate('/')
      }
      await refresh()
    } catch (err) {
      if (err instanceof ApiFailure && err.code === 'TOTP_REQUIRED') {
        setNeedTotp(true)
      } else {
        const mapped = loginError(err)
        setError(mapped.message)
        setCooldown(mapped.cooldown)
      }
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="relative z-10 flex min-h-screen flex-col">
      <header className="flex items-center justify-between px-6 py-5 sm:px-8">
        <BrandRow size={38} />
        <span className="flex items-center gap-2 text-[11.5px] text-dim">
          <span className="h-1.5 w-1.5 rounded-full bg-ok" />
          Control plane online
        </span>
      </header>

      <main className="flex flex-1 items-center justify-center px-5 pb-20">
        <div className="w-full max-w-[420px]">
          <div className="bubble-card rounded-xl3 p-7 sm:p-8">
            <h1 className="text-[30px] font-bold leading-tight tracking-[-0.03em] text-ink">
              Sign in
            </h1>
            <p className="mt-2 text-[13.5px] leading-relaxed text-muted">
              Use the credentials issued with your service to continue.
            </p>

            <form onSubmit={submit} className="mt-7 space-y-4">
              {error && <ErrorNote>{error}</ErrorNote>}

              <Field label="Email">
                <Input
                  type="email"
                  autoComplete="email"
                  required
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                  placeholder="you@company.com"
                />
              </Field>

              <div>
                <Field label="Password">
                  <Input
                    type="password"
                    autoComplete="current-password"
                    required
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    placeholder="Enter your password"
                  />
                </Field>
                <div className="mt-2 text-right">
                  <Link
                    to="/forgot-password"
                    className="text-[12.5px] font-medium text-accent hover:underline"
                  >
                    Forgot password?
                  </Link>
                </div>
              </div>

              {needTotp && (
                <Field
                  label="Two-factor code"
                  hint="6-digit code from your authenticator, or a recovery code."
                >
                  <Input
                    value={totp}
                    onChange={(e) => setTotp(e.target.value)}
                    placeholder="123456"
                    autoComplete="one-time-code"
                    autoFocus
                    className="tnum font-mono tracking-[0.2em]"
                  />
                </Field>
              )}

              <Button
                type="submit"
                variant="primary"
                loading={busy}
                disabled={busy || cooldown > 0}
                full
                className="!h-11"
              >
                {cooldown > 0
                  ? `Try again in ${
                      cooldown >= 60
                        ? `${Math.floor(cooldown / 60)}m ${String(cooldown % 60).padStart(2, '0')}s`
                        : `${cooldown}s`
                    }`
                  : 'Sign in'}
                <ArrowRight size={14} />
              </Button>
            </form>

            <p className="mt-6 border-t border-line pt-5 text-[12.5px] leading-relaxed text-dim">
              Accounts are created by your provider. If you have lost access, contact support.
            </p>
          </div>

          <p className="mt-5 text-center text-[12px] text-dim">
            Secured with encrypted sessions and CSRF protection.
          </p>
        </div>
      </main>

      <footer className="flex flex-wrap items-center justify-center gap-x-4 gap-y-1 px-6 py-5 text-[12px] text-dim">
        <span>Astyrz Compute</span>
        <span className="text-line-strong max-sm:hidden">·</span>
        <span>Control plane v1</span>
        <span className="text-line-strong max-sm:hidden">·</span>
        <span>All actions are audited</span>
      </footer>
    </div>
  )
}
