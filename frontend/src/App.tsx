import { Component, lazy, Suspense, useState, type ReactNode } from 'react'
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom'
import { SessionProvider, useSession } from './lib/session'
import { AuthPage } from './pages/auth'
import { ForgotPasswordPage, ResetPasswordPage, VerifyEmailPage } from './pages/password-reset'
import { ToastHost, Button, Badge } from './ui'
import { NotFoundPage } from './pages/notfound'
import { Card, ErrorNote, PageHeader, Skeleton } from './ui'
import { api, fmt, type Operation } from './lib/api'
import { usePoll } from './lib/poll'

const AppShell = lazy(() => import('./Layout').then(m => ({ default: m.AppShell })))
const AccountPage = lazy(() => import('./pages/account').then(m => ({ default: m.AccountPage })))
const AdminPage = lazy(() => import('./pages/admin').then(m => ({ default: m.AdminPage })))
const SupportPage = lazy(() => import('./pages/support').then(m => ({ default: m.SupportPage })))
const BillingPage = lazy(() => import('./pages/billing').then(m => ({ default: m.BillingPage })))
const DashboardPage = lazy(() => import('./pages/dashboard').then(m => ({ default: m.DashboardPage })))
const ServersPage = lazy(() => import('./pages/dashboard').then(m => ({ default: m.ServersPage })))
const ServerLayout = lazy(() => import('./pages/server/ServerLayout').then(m => ({ default: m.ServerLayout })))
const ConsoleSection = lazy(() => import('./pages/server/sections-console').then(m => ({ default: m.ConsoleSection })))
const core = () => import('./pages/server/sections-core')
const access = () => import('./pages/server/sections-access')
const ops = () => import('./pages/server/sections-ops')
const network = () => import('./pages/server/sections-net')
const OverviewSection = lazy(() => core().then(m => ({ default: m.OverviewSection })))
const HardwareSection = lazy(() => core().then(m => ({ default: m.HardwareSection })))
const MonitoringSection = lazy(() => core().then(m => ({ default: m.MonitoringSection })))
const StorageSection = lazy(() => core().then(m => ({ default: m.StorageSection })))
const ActivitySection = lazy(() => core().then(m => ({ default: m.ActivitySection })))
const CredentialsSection = lazy(() => access().then(m => ({ default: m.CredentialsSection })))
const DnsSection = lazy(() => access().then(m => ({ default: m.DnsSection })))
const HostnameSection = lazy(() => access().then(m => ({ default: m.HostnameSection })))
const SettingsSection = lazy(() => access().then(m => ({ default: m.SettingsSection })))
const SshKeysSection = lazy(() => access().then(m => ({ default: m.SshKeysSection })))
const IsoSection = lazy(() => ops().then(m => ({ default: m.IsoSection })))
const PowerSection = lazy(() => ops().then(m => ({ default: m.PowerSection })))
const ReinstallSection = lazy(() => ops().then(m => ({ default: m.ReinstallSection })))
const RescueSection = lazy(() => ops().then(m => ({ default: m.RescueSection })))
const BackupsSection = lazy(() => network().then(m => ({ default: m.BackupsSection })))
const FirewallSection = lazy(() => network().then(m => ({ default: m.FirewallSection })))
const NetworkingSection = lazy(() => network().then(m => ({ default: m.NetworkingSection })))
const SchedulesSection = lazy(() => network().then(m => ({ default: m.SchedulesSection })))
const SnapshotsSection = lazy(() => network().then(m => ({ default: m.SnapshotsSection })))

class PageBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() { return { failed: true } }
  render() {
    return this.state.failed ? (
      <main className="mx-auto max-w-md space-y-4 px-5 py-16">
        <ErrorNote>This page could not load. Check your connection and reload the panel.</ErrorNote>
        <Button onClick={() => window.location.reload()}>Reload panel</Button>
      </main>
    ) : this.props.children
  }
}

export default function App() {
  return (
    <SessionProvider>
      <BrowserRouter>
        <ToastHost />
        <PageBoundary>
        <Suspense fallback={<Loading />}>
        <Routes>
          <Route path="/verify-email" element={<VerifyEmailPage />} />
          <Route path="/login" element={<PublicOnly><AuthPage /></PublicOnly>} />
          <Route
            path="/forgot-password"
            element={<PublicOnly><ForgotPasswordPage /></PublicOnly>}
          />
          <Route
            path="/reset-password"
            element={<ResetPasswordPage />}
          />
          <Route element={<Protected><AppShell /></Protected>}>
            <Route path="/" element={<DashboardPage />} />
            <Route path="/servers" element={<ServersPage />} />
            <Route path="/servers/:id" element={<ServerLayout />}>
              <Route index element={<OverviewSection />} />
              <Route path="console" element={<ConsoleSection />} />
              <Route path="power" element={<PowerSection />} />
              <Route path="reinstall" element={<ReinstallSection />} />
              <Route path="credentials" element={<CredentialsSection />} />
              <Route path="hostname" element={<HostnameSection />} />
              <Route path="networking" element={<NetworkingSection />} />
              <Route path="dns" element={<DnsSection />} />
              <Route path="ssh-keys" element={<SshKeysSection />} />
              <Route path="firewall" element={<FirewallSection />} />
              <Route path="storage" element={<StorageSection />} />
              <Route path="backups" element={<BackupsSection />} />
              <Route path="snapshots" element={<SnapshotsSection />} />
              <Route path="monitoring" element={<MonitoringSection />} />
              <Route path="hardware" element={<HardwareSection />} />
              <Route path="iso" element={<IsoSection />} />
              <Route path="rescue" element={<RescueSection />} />
              <Route path="schedules" element={<SchedulesSection />} />
              <Route path="activity" element={<ActivitySection />} />
              <Route path="settings" element={<SettingsSection />} />
            </Route>
            <Route path="/activity" element={<ActivityPage />} />
            <Route path="/account" element={<AccountPage />} />
            <Route path="/support" element={<SupportPage />} />
            <Route path="/billing" element={<BillingPage />} />
            <Route path="/admin" element={<AdminOnly><AdminPage /></AdminOnly>} />
            <Route path="*" element={<NotFoundPage />} />
          </Route>
        </Routes>
        </Suspense>
        </PageBoundary>
      </BrowserRouter>
    </SessionProvider>
  )
}

function Loading() {
  return (
    <div role="status" aria-label="Loading panel" className="relative z-10 mx-auto flex min-h-screen max-w-md flex-col justify-center gap-3 px-6">
      <Skeleton className="h-8 w-40" />
      <Skeleton className="h-24" />
    </div>
  )
}

function Protected({ children }: { children: React.ReactNode }) {
  const { loading, user } = useSession()
  const location = useLocation()
  if (loading) return <Loading />
  if (!user) return <Navigate to="/login" replace state={{ from: location.pathname }} />
  return <>{children}</>
}

function PublicOnly({ children }: { children: React.ReactNode }) {
  const { loading, user } = useSession()
  if (loading) return <Loading />
  if (user) return <Navigate to="/" replace />
  return <>{children}</>
}

function AdminOnly({ children }: { children: React.ReactNode }) {
  const { user } = useSession()
  if (user?.role !== 'admin') return <NotFoundPage />
  return <>{children}</>
}

function ActivityPage() {
  const [ops, setOps] = useState<Operation[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [page, setPage] = useState(0)
  const [retry, setRetry] = useState(0)
  const pageSize = 20
  usePoll(async (signal) => {
    try {
      const data = await api.get<{ operations: Operation[] }>(`/operations?limit=${pageSize + 1}&offset=${page * pageSize}`, signal)
      if (signal.aborted) return
      setOps(data.operations)
      setError(null)
    } catch (e) {
      if (!signal.aborted) setError(e instanceof Error ? e.message : 'Could not load operations')
    }
  }, 20000, true, `${page}:${retry}`)

  return (
    <div className="space-y-5">
      <PageHeader
        title="Activity"
        subtitle="Power actions, snapshots, backups and reinstall tasks recorded across your account."
        actions={<Button onClick={() => setRetry(x => x + 1)}>Refresh</Button>}
      />
      {error && <ErrorNote>{error}</ErrorNote>}
      {(!error || ops) && <Card padded={false}>
        {!ops ? (
          <div className="space-y-2 p-5">
            <Skeleton className="h-6" />
            <Skeleton className="h-6" />
          </div>
        ) : ops.length === 0 ? (
          <div className="px-5 py-12 text-center text-[14.5px] text-muted">
            No operations recorded yet. Power actions, snapshots and backups appear here.
          </div>
        ) : (
          <div className="divide-y divide-line/80">
            {ops.slice(0, pageSize).map((o) => (
              <div key={o.id} className="flex flex-wrap items-center justify-between gap-3 px-5 py-4">
                <div className="min-w-0">
                  <div className="font-medium capitalize text-ink">{o.kind.replace(/[._]/g, ' ')}</div>
                  <time dateTime={o.created_at} className="text-[12px] text-dim">{fmt.date(o.created_at)}</time>
                  {o.state === 'failed' && o.error_message && <p className="mt-1 break-words text-[13px] text-bad">{o.error_message}</p>}
                </div>
                <Badge tone={o.state === 'failed' ? 'bad' : o.state === 'succeeded' ? 'ok' : 'neutral'}>{o.state}</Badge>
              </div>
            ))}
          </div>
        )}
      </Card>}
      {(page > 0 || (ops?.length ?? 0) > pageSize) && (
        <nav aria-label="Activity pages" className="flex items-center justify-between gap-3">
          <Button disabled={!page} onClick={() => { setOps(null); setPage(page - 1) }}>Previous</Button>
          <span className="text-muted">Page {page + 1}</span>
          <Button disabled={!ops || ops.length <= pageSize} onClick={() => { setOps(null); setPage(page + 1) }}>Next</Button>
        </nav>
      )}
    </div>
  )
}
