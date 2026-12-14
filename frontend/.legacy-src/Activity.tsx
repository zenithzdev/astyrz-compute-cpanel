import { Activity as ActivityIcon, ShieldAlert } from 'lucide-react'
import { Card, CardHeader, EmptyState, InlineNote, PageHeader } from '../components/ui'

export default function Activity() {
  return (
    <>
      <PageHeader title="Activity" sub="Privileged actions recorded by the control plane." />

      <div className="grid stats" style={{ marginBottom: 12 }}>
        <Card><span className="stat-label">Events</span><div className="stat-value">0</div><span className="stat-sub">recorded</span></Card>
        <Card><span className="stat-label">Retention</span><div className="stat-value" style={{ fontSize: 15 }}>Not configured</div><span className="stat-sub">no writer enabled</span></Card>
        <Card><span className="stat-label">Source</span><div className="stat-value" style={{ fontSize: 15 }}>Panel DB</div><span className="stat-sub">activity_logs table</span></Card>
        <Card><span className="stat-label">State</span><div className="stat-value" style={{ fontSize: 15 }}>Inactive</div><span className="stat-sub">no inserts observed</span></Card>
      </div>

      <Card>
        <CardHeader title="Audit feed" sub="Immutable events for sign-ins, power actions, rebuilds and configuration changes" />
        <EmptyState
          icon={<ActivityIcon size={18} />}
          title="Audit logging is not writing events yet"
          body="The Convoy schema has activity_logs and activity_log_subjects tables, but the application never inserts into them (verified: 0 rows). This page therefore shows an empty feed. It will fill once the Rust audit writer is enabled."
        />
      </Card>

      <div style={{ marginTop: 12 }}>
        <InlineNote tone="warn">
          <span className="row" style={{ gap: 6 }}><ShieldAlert size={13} /> An audit page that invented entries would be worse than an empty one. No destructive action is hidden by this gap: the legacy panel remains available and its actions are unchanged.</span>
        </InlineNote>
      </div>
    </>
  )
}
