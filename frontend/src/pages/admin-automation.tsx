import { useCallback, useEffect, useState } from 'react'
import { Activity, Clock, RotateCcw, X } from 'lucide-react'
import { api, type Vm } from '../lib/api'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  SectionTitle,
  Skeleton,
  Stat,
  toast,
} from '../ui'

type Job = {
  id: string
  kind: string
  status: string
  attempts: number
  max_attempts: number
  run_at: string
  lease_owner: string | null
  lease_expires_at: string | null
  last_error: string | null
  result: Record<string, unknown> | null
  payload: { schedule_id?: string }
  created_at: string
  finished_at: string | null
}

type Summary = {
  pending: number
  running: number
  failed: number
  succeeded: number
  stale: number
  next_run_at: string | null
}

type Schedule = {
  id: string
  kind: string
  interval_seconds: number
  enabled: boolean
  last_enqueued_at: string | null
}

const STATUS_TONE: Record<string, 'ok' | 'accent' | 'warn' | 'bad' | 'neutral'> = {
  succeeded: 'ok',
  running: 'accent',
  pending: 'neutral',
  failed: 'bad',
  cancelled: 'warn',
}

const KIND_LABEL: Record<string, string> = {
  'billing.expiry_warning': 'Expiry warning',
  'billing.renewal_reminder': 'Renewal reminder',
  'billing.overdue_detection': 'Overdue detection',
  'vm.auto_suspend': 'Automatic suspension',
  'vm.auto_unsuspend': 'Restore on payment',
  'vm.scheduled_power': 'Scheduled power',
  'backup.scheduled': 'Scheduled backup',
  'provision.cleanup': 'Deployment cleanup',
  'node.health': 'Node health',
}

export function AutomationTab() {
  const [jobs, setJobs] = useState<Job[] | null>(null)
  const [summary, setSummary] = useState<Summary | null>(null)
  const [schedules, setSchedules] = useState<Schedule[]>([])
  const [filter, setFilter] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const load = useCallback(async () => {
    setError(null)
    try {
      const q = filter ? `?status=${filter}` : ''
      const r = await api.get<{ jobs: Job[]; summary: Summary; schedules: Schedule[] }>(`/admin/jobs${q}`)
      setJobs(r.jobs)
      setSummary(r.summary)
      setSchedules(r.schedules)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load the queue')
    }
  }, [filter])

  useEffect(() => {
    void load()
  }, [load])

  async function act(id: string, path: 'cancel' | 'retry') {
    setBusy(id)
    try {
      await api.post(`/admin/jobs/${id}/${path}`)
      toast(path === 'cancel' ? 'Job cancelled' : 'Job requeued', 'ok')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'That did not work')
    } finally {
      setBusy(null)
    }
  }

  async function toggleSchedule(s: Schedule) {
    setBusy(s.id)
    try {
      await api.put(`/admin/automation/schedules/${s.id}`, { enabled: !s.enabled })
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not change the schedule')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-5">
      {error && <ErrorNote>{error}</ErrorNote>}

      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <Stat label="Queued" value={summary ? String(summary.pending) : '—'} sub="waiting to run" />
        <Stat label="Running" value={summary ? String(summary.running) : '—'} sub="holding a lease" />
        <Stat
          label="Failed"
          value={summary ? String(summary.failed) : '—'}
          sub={summary && summary.stale > 0 ? `${summary.stale} stale lease(s)` : 'none stale'}
        />
        <Stat label="Completed" value={summary ? String(summary.succeeded) : '—'} sub="all time" />
      </div>

      <Card>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SectionTitle hint="retries back off automatically">Job queue</SectionTitle>
          <select
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            className="rounded-lg border border-line bg-panel px-2.5 py-1.5 text-[12.5px] text-ink outline-none focus:border-accent/60"
          >
            <option value="">All jobs</option>
            <option value="pending">Pending</option>
            <option value="running">Running</option>
            <option value="failed">Failed</option>
            <option value="succeeded">Succeeded</option>
          </select>
        </div>

        {!jobs ? (
          <Skeleton className="h-10 w-full" />
        ) : jobs.length === 0 ? (
          <EmptyState icon={<Activity size={20} />} title="Queue is empty" body="Nothing is waiting to run." />
        ) : (
          <div className="divide-y divide-line">
            {jobs.slice(0, 40).map((j) => (
              <div key={j.id} className="space-y-1.5 py-2.5">
                <div className="flex flex-wrap items-center gap-2">
                  <Badge tone={STATUS_TONE[j.status] ?? 'neutral'}>{j.status}</Badge>
                  <span className="text-[12.5px] text-ink">{KIND_LABEL[j.kind] ?? j.kind}</span>
                  <span className="text-[11.5px] text-dim tnum">
                    attempt {j.attempts}/{j.max_attempts}
                  </span>
                  <span className="ml-auto text-[11.5px] text-dim">
                    {new Date(j.finished_at ?? j.run_at).toLocaleString()}
                  </span>
                  <div className="flex gap-1">
                    {(j.status === 'pending' || j.status === 'running') && (
                      <Button size="sm" variant="ghost" loading={busy === j.id} onClick={() => void act(j.id, 'cancel')}>
                        <X size={12} /> Cancel
                      </Button>
                    )}
                    {(j.status === 'failed' || j.status === 'cancelled') && (
                      j.kind === 'provision.cleanup' || j.payload?.schedule_id ?
                      <span className="text-[12px] text-muted">Review before rescheduling</span> :
                      <Button size="sm" variant="ghost" loading={busy === j.id} onClick={() => void act(j.id, 'retry')}>
                        <RotateCcw size={12} /> Retry
                      </Button>
                    )}
                  </div>
                </div>
                {j.last_error && (
                  <p className="break-words font-mono text-[11px] leading-relaxed text-bad/90">{j.last_error}</p>
                )}
                {j.result && (
                  <p className="break-all font-mono text-[11px] leading-relaxed text-dim">
                    {JSON.stringify(j.result)}
                  </p>
                )}
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card>
        <SectionTitle hint="the worker promotes these on schedule">Recurring automations</SectionTitle>
        <div className="divide-y divide-line">
          {schedules.map((s) => (
            <div key={s.id} className="flex flex-wrap items-center gap-2 py-2.5">
              <span className="text-[12.5px] text-ink">{KIND_LABEL[s.kind] ?? s.kind}</span>
              <Badge tone={s.enabled ? 'ok' : 'neutral'}>{s.enabled ? 'enabled' : 'paused'}</Badge>
              <span className="text-[11.5px] text-dim">
                every {s.interval_seconds >= 3600 ? `${Math.round(s.interval_seconds / 3600)}h` : `${Math.round(s.interval_seconds / 60)}m`}
              </span>
              {s.last_enqueued_at && (
                <span className="text-[11.5px] text-dim">
                  last {new Date(s.last_enqueued_at).toLocaleTimeString()}
                </span>
              )}
              <Button
                size="sm"
                variant="ghost"
                className="ml-auto"
                loading={busy === s.id}
                onClick={() => void toggleSchedule(s)}
              >
                {s.enabled ? 'Pause' : 'Enable'}
              </Button>
            </div>
          ))}
        </div>
      </Card>

      <SchedulePowerCard onDone={load} />
    </div>
  )
}

function SchedulePowerCard({ onDone }: { onDone: () => Promise<void> }) {
  const [vms, setVms] = useState<Vm[]>([])
  const [serverId, setServerId] = useState('')
  const [action, setAction] = useState('reboot')
  const [when, setWhen] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    api
      .get<{ vms: Vm[] }>('/vms?scope=all')
      .then((r) => setVms(r.vms))
      .catch(() => setVms([]))
  }, [])

  async function submit() {
    setBusy(true)
    setError(null)
    try {
      await api.post('/admin/automation/power', {
        server_id: serverId,
        action,
        run_at: new Date(when).toISOString(),
      })
      toast('Power action scheduled', 'ok')
      setWhen('')
      await onDone()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not schedule that action')
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card>
      <SectionTitle hint="runs through the node API at the chosen time">Schedule a power action</SectionTitle>
      {error && <ErrorNote>{error}</ErrorNote>}
      <div className="grid gap-3 sm:grid-cols-4">
        <Field label="Server">
          <select
            value={serverId}
            onChange={(e) => setServerId(e.target.value)}
            className="w-full rounded-lg border border-line bg-panel px-2.5 py-2 text-[12.5px] text-ink outline-none focus:border-accent/60"
          >
            <option value="">Select…</option>
            {vms.map((v) => (
              <option key={v.id} value={v.id}>
                {v.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Action">
          <select
            value={action}
            onChange={(e) => setAction(e.target.value)}
            className="w-full rounded-lg border border-line bg-panel px-2.5 py-2 text-[12.5px] text-ink outline-none focus:border-accent/60"
          >
            <option value="reboot">Reboot</option>
            <option value="shutdown">Shutdown</option>
            <option value="start">Start</option>
          </select>
        </Field>
        <Field label="When">
          <Input type="datetime-local" value={when} onChange={(e) => setWhen(e.target.value)} />
        </Field>
        <div className="flex items-end">
          <Button variant="primary" loading={busy} disabled={!serverId || !when} onClick={() => void submit()}>
            <Clock size={13} /> Schedule
          </Button>
        </div>
      </div>
    </Card>
  )
}
