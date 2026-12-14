import { useState } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import { ArrowLeft, CheckCircle2, KeyRound } from 'lucide-react'
import { api, ApiFailure } from '../lib/api'
import { Button, ErrorNote, Field, Input } from '../ui'
import { AuthShell } from './auth-shell'

function errorText(e: unknown) {
  if (e instanceof ApiFailure) {
    if (e.code === 'RATE_LIMITED') return 'Too many attempts. Wait a few minutes and try again.'
    if (e.code === 'INVALID_TOKEN') return 'That reset link is invalid or has expired.'
    return e.message
  }
  return e instanceof Error ? e.message : 'Something went wrong. Try again.'
}

export function ForgotPasswordPage() {
  const [email, setEmail] = useState('')
  const [busy, setBusy] = useState(false)
  const [sent, setSent] = useState(false)
  const [error, setError] = useState<string | null>(null)

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      await api.post('/auth/password/reset-request', { email })
      setSent(true)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AuthShell>
      <div className="bubble-card rounded-xl3 p-7 sm:p-8">
        {sent ? (
          <div className="text-center">
            <span className="mx-auto grid h-12 w-12 place-items-center rounded-full border border-ok/30 bg-ok/10 text-ok">
              <CheckCircle2 size={22} />
            </span>
            <h1 className="mt-5 text-[24px] font-semibold tracking-[-0.02em] text-ink">
              Check your inbox
            </h1>
            <p className="mt-2 text-[13.5px] leading-relaxed text-muted">
              If an account exists for <span className="font-medium text-ink">{email}</span>, a
              reset link is on its way. The link expires in 60 minutes.
            </p>
            <Link to="/login" className="mt-6 inline-block">
              <Button variant="primary">
                <ArrowLeft size={14} /> Back to sign in
              </Button>
            </Link>
          </div>
        ) : (
          <>
            <span className="grid h-10 w-10 place-items-center rounded-lg border border-line bg-raised text-accent">
              <KeyRound size={18} />
            </span>
            <h1 className="mt-4 text-[26px] font-semibold tracking-[-0.025em] text-ink">
              Reset your password
            </h1>
            <p className="mt-2 text-[13.5px] leading-relaxed text-muted">
              Enter the email address on your account and we will send a secure reset link.
            </p>

            <form onSubmit={submit} className="mt-6 space-y-4">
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
              <Button type="submit" variant="primary" loading={busy} disabled={busy} full className="!h-11">
                Send reset link
              </Button>
            </form>

            <Link
              to="/login"
              className="mt-5 inline-flex items-center gap-1.5 text-[12.5px] font-medium text-muted hover:text-ink"
            >
              <ArrowLeft size={13} /> Back to sign in
            </Link>
          </>
        )}
      </div>
    </AuthShell>
  )
}

export function ResetPasswordPage() {
  const [params] = useSearchParams()
  const token = params.get('token') ?? ''
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState(false)
  const [error, setError] = useState<string | null>(null)

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    setError(null)
    if (password.length < 12) {
      setError('Use at least 12 characters, with upper case, lower case and a number.')
      return
    }
    if (password !== confirm) {
      setError('The two passwords do not match.')
      return
    }
    setBusy(true)
    try {
      await api.post('/auth/password/reset', { token, password })
      setDone(true)
    } catch (err) {
      setError(errorText(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AuthShell>
      <div className="bubble-card rounded-xl3 p-7 sm:p-8">
        {done ? (
          <div className="text-center">
            <span className="mx-auto grid h-12 w-12 place-items-center rounded-full border border-ok/30 bg-ok/10 text-ok">
              <CheckCircle2 size={22} />
            </span>
            <h1 className="mt-5 text-[24px] font-semibold tracking-[-0.02em] text-ink">
              Password updated
            </h1>
            <p className="mt-2 text-[13.5px] leading-relaxed text-muted">
              Every existing session was signed out. Use your new password to sign in.
            </p>
            <Link to="/login" className="mt-6 inline-block">
              <Button variant="primary">Continue to sign in</Button>
            </Link>
          </div>
        ) : (
          <>
            <h1 className="text-[26px] font-semibold tracking-[-0.025em] text-ink">
              Choose a new password
            </h1>
            <p className="mt-2 text-[13.5px] leading-relaxed text-muted">
              Signing in with it will revoke every other active session.
            </p>
            {!token && (
              <div className="mt-5">
                <ErrorNote>
                  This link is missing its reset token. Request a new link from the sign-in page.
                </ErrorNote>
              </div>
            )}
            <form onSubmit={submit} className="mt-6 space-y-4">
              {error && <ErrorNote>{error}</ErrorNote>}
              <Field
                label="New password"
                hint="At least 12 characters, with upper case, lower case and a number."
              >
                <Input
                  type="password"
                  autoComplete="new-password"
                  required
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                  placeholder="New password"
                />
              </Field>
              <Field label="Confirm password">
                <Input
                  type="password"
                  autoComplete="new-password"
                  required
                  value={confirm}
                  onChange={(e) => setConfirm(e.target.value)}
                  placeholder="Repeat the password"
                />
              </Field>
              <Button
                type="submit"
                variant="primary"
                loading={busy}
                disabled={busy || !token}
                full
                className="!h-11"
              >
                Update password
              </Button>
            </form>
            <Link
              to="/login"
              className="mt-5 inline-flex items-center gap-1.5 text-[12.5px] font-medium text-muted hover:text-ink"
            >
              <ArrowLeft size={13} /> Back to sign in
            </Link>
          </>
        )}
      </div>
    </AuthShell>
  )
}
