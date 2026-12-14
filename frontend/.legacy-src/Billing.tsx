import { Link } from 'react-router-dom'
import { CircleDollarSign, ReceiptText } from 'lucide-react'
import { useFleet } from '../lib/fleet'
import { useAuth } from '../lib/session'
import { bytes, gib } from '../lib/format'
import { Card, CardHeader, EmptyState, InlineNote, PageHeader } from '../components/ui'

export default function Billing() {
  const { servers } = useFleet()
  const { user } = useAuth()

  return (
    <>
      <PageHeader title="Billing" sub="Invoices, payment methods and balances." />

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card><span className="stat-label">Plan</span><div className="stat-value" style={{ fontSize: 16 }}>Not configured</div><span className="stat-sub">no billing engine</span></Card>
        <Card><span className="stat-label">Invoices</span><div className="stat-value">0</div><span className="stat-sub">no provider connected</span></Card>
        <Card><span className="stat-label">Services</span><div className="stat-value">{servers.length}</div><span className="stat-sub">assigned to this account</span></Card>
        <Card><span className="stat-label">Currency</span><div className="stat-value" style={{ fontSize: 16 }}>—</div><span className="stat-sub">not set</span></Card>
      </div>

      <div className="split">
        <Card>
          <CardHeader title="Invoices" sub="Issued documents" />
          <EmptyState
            icon={<ReceiptText size={18} />}
            title="Billing is not enabled on this deployment"
            body="The panel has no plans, prices, ledger or payment provider. No invoice has ever been generated, so none is shown. This is a deliberate empty state, not a failed load."
            action={<a className="btn btn-secondary btn-sm" href="mailto:?subject=Astyrz%20billing">Contact the operator</a>}
          />
        </Card>
        <div className="stack">
          <Card>
            <CardHeader title="Account" />
            <dl className="kv">
              <dt>Name</dt><dd>{user?.name}</dd>
              <dt>Email</dt><dd>{user?.email}</dd>
              <dt>Role</dt><dd>{user?.root_admin ? 'Administrator' : 'Customer'}</dd>
            </dl>
          </Card>
          <Card>
            <CardHeader title="Current allocation" sub="What would be billed, if billing existed" />
            <dl className="kv">
              <dt>Servers</dt><dd>{servers.length}</dd>
              <dt>vCPU</dt><dd>{servers.reduce((n, s) => n + s.cpu, 0)}</dd>
              <dt>Memory</dt><dd>{gib(servers.reduce((n, s) => n + s.memory, 0))}</dd>
              <dt>Disk</dt><dd>{bytes(servers.reduce((n, s) => n + s.disk, 0))}</dd>
            </dl>
          </Card>
        </div>
      </div>

      <div style={{ marginTop: 12 }}>
        <InlineNote>
          <span className="row" style={{ gap: 6 }}><CircleDollarSign size={13} /> Adding billing requires a product decision (plans, currency, tax, provider), an append-only ledger and webhook verification. It is planned as net-new scope, never as placeholder prices. See <Link to="/account" style={{ textDecoration: 'underline', color: 'var(--text)' }}>Account</Link> for identity and sessions.</span>
        </InlineNote>
      </div>
    </>
  )
}
