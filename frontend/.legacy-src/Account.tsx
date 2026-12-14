import { useEffect, useState } from 'react'
import { ExternalLink, KeyRound, LogOut, Plus, ShieldCheck, Trash2 } from 'lucide-react'
import { useAuth } from '../lib/session'
import { adminTokens, createToken, deleteToken } from '../lib/api'
import { relative } from '../lib/format'
import { useToast } from '../components/Toasts'
import { Button, Card, CardHeader, EmptyState, ErrorState, Input, InlineNote, Modal, PageHeader, Skeleton } from '../components/ui'

interface TokenRow {
  id: number
  name: string
  created_at?: string
  last_used_at?: string | null
}

export default function Account() {
  const { user, logout } = useAuth()
  const { push } = useToast()
  const [tokens, setTokens] = useState<TokenRow[]>([])
  const [loading, setLoading] = useState(Boolean(user?.root_admin))
  const [error, setError] = useState<Error | null>(null)
  const [createOpen, setCreateOpen] = useState(false)
  const [name, setName] = useState('')
  const [secret, setSecret] = useState('')
  const [busy, setBusy] = useState('')

  const load = async () => {
    if (!user?.root_admin) return
    setLoading(true)
    try {
      setTokens((await adminTokens()) as TokenRow[])
      setError(null)
    } catch (err) {
      setError(err instanceof Error ? err : new Error(String(err)))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    void load()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [user?.root_admin])

  const create = async () => {
    if (!name.trim()) return
    setBusy('create')
    try {
      const res = await createToken(name.trim())
      setSecret(res.plain)
      setName('')
      setCreateOpen(false)
      await load()
    } catch (err) {
      push('Could not create key', err instanceof Error ? err.message : 'The panel rejected the request.', 'err')
    } finally {
      setBusy('')
    }
  }

  const remove = async (token: TokenRow) => {
    setBusy(`del-${token.id}`)
    try {
      await deleteToken(token.id)
      push('Key revoked', token.name, 'ok')
      await load()
    } catch (err) {
      push('Could not revoke', err instanceof Error ? err.message : 'The panel rejected the request.', 'err')
    } finally {
      setBusy('')
    }
  }

  const signOut = async () => {
    try {
      await logout()
      push('Signed out', 'Session closed.', 'ok')
    } catch {
      push('Sign out failed', 'Try again.', 'err')
    }
  }

  return (
    <>
      <PageHeader
        title="Account settings"
        sub="Identity, session and API access. Passwords and multi-factor settings stay in the existing panel until the Rust auth service is cut over."
        actions={<a className="btn btn-ghost btn-sm" href="/account">Legacy security <ExternalLink size={12} /></a>}
      />

      <div className="split">
        <div className="stack">
          <Card>
            <CardHeader title="Profile" />
            <dl className="kv">
              <dt>Name</dt><dd>{user?.name}</dd>
              <dt>Email</dt><dd>{user?.email}</dd>
              <dt>Role</dt><dd>{user?.root_admin ? 'Administrator' : 'Customer'}</dd>
              <dt>Account UUID</dt><dd className="mono">{user?.uuid}</dd>
            </dl>
          </Card>

          <Card>
            <CardHeader title="Session" sub="Server-side session issued by the existing panel" />
            <dl className="kv">
              <dt>Cookie</dt><dd>HttpOnly · Secure · SameSite=Lax</dd>
              <dt>Source</dt><dd>Existing Convoy session, shared with this interface</dd>
              <dt>Sign-out</dt><dd>Ends the session for both interfaces</dd>
            </dl>
            <div className="row" style={{ marginTop: 12 }}>
              <Button size="sm" variant="danger" onClick={signOut}><LogOut size={13} /> Sign out</Button>
            </div>
          </Card>

          <InlineNote tone="warn">
            Session listing, revoke-all, password rotation and TOTP are not available in this interface yet. Use the legacy security page for them. No control here pretends to do more than it does.
          </InlineNote>
        </div>

        <div className="stack">
          <Card>
            <CardHeader
              title="API keys"
              sub={user?.root_admin ? 'Application tokens for /api/application' : 'Administrator access required'}
              action={user?.root_admin ? <Button size="sm" variant="primary" onClick={() => setCreateOpen(true)}><Plus size={13} /> New key</Button> : <KeyRound size={14} />}
            />
            {!user?.root_admin ? (
              <p className="muted" style={{ fontSize: 12 }}>Application API keys are an administrator surface. Customer tokens are not exposed by the current backend.</p>
            ) : error ? (
              <ErrorState error={error} onRetry={load} />
            ) : loading ? (
              <Skeleton h={50} />
            ) : tokens.length === 0 ? (
              <EmptyState icon={<KeyRound size={17} />} title="No API keys" body="Create an application token for external automation. The secret is shown once." />
            ) : (
              <div className="stack">
                {tokens.map((t) => (
                  <div key={t.id} className="spread" style={{ borderBottom: '1px solid var(--border-soft)', paddingBottom: 8 }}>
                    <div>
                      <div style={{ fontSize: 12.5, fontWeight: 500 }}>{t.name}</div>
                      <div className="muted" style={{ fontSize: 11 }}>
                        {t.last_used_at ? `last used ${relative(t.last_used_at)}` : 'never used'}
                        {t.id ? ` · id ${t.id}` : ''}
                      </div>
                    </div>
                    <Button size="sm" variant="ghost" onClick={() => remove(t)} loading={busy === `del-${t.id}`} title="Revoke"><Trash2 size={13} /></Button>
                  </div>
                ))}
              </div>
            )}
          </Card>

          <Card>
            <CardHeader title="Security posture" />
            <ul className="plain-list">
              <li><ShieldCheck size={13} /> Passwords remain bcrypt until the Rust auth service rehashes on login.</li>
              <li>No second factor is enforced in this deployment.</li>
              <li>API tokens do not expire by default; revoke unused keys.</li>
            </ul>
          </Card>
        </div>
      </div>

      <Modal
        open={createOpen}
        onClose={() => setCreateOpen(false)}
        title="Create application key"
        footer={<><Button size="sm" onClick={() => setCreateOpen(false)}>Cancel</Button><Button size="sm" variant="primary" onClick={create} loading={busy === 'create'} disabled={!name.trim()}>Create key</Button></>}
      >
        <Input label="Key name" value={name} onChange={(e) => setName(e.target.value)} maxLength={191} placeholder="deploy-automation" autoFocus />
        <p className="muted" style={{ fontSize: 11.5 }}>The key inherits this administrator account. Only the hash is stored; the secret is displayed once.</p>
      </Modal>

      <Modal
        open={Boolean(secret)}
        onClose={() => setSecret('')}
        title="Copy this key now"
        footer={<Button size="sm" variant="primary" onClick={() => setSecret('')}>Done</Button>}
      >
        <p style={{ fontSize: 12.5 }}>This secret is shown once and cannot be recovered.</p>
        <code style={{ display: 'block', padding: 10, background: '#0d0d0d', border: '1px solid var(--border)', borderRadius: 4, wordBreak: 'break-all' }}>{secret}</code>
      </Modal>
    </>
  )
}
