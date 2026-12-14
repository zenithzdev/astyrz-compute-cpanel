import { useState } from 'react'
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom'
import { AppShell } from './Layout'
import { SessionProvider, useSession } from './lib/session'
import { AccountPage } from './pages/account'
import { AdminPage } from './pages/admin'
import { AuthPage } from './pages/auth'
import { ForgotPasswordPage, ResetPasswordPage } from './pages/password-reset'
import { DashboardPage, ServersPage } from './pages/dashboard'
import { ToastHost } from './ui'
import { ServerLayout } from './pages/server/ServerLayout'
import { ActivitySection, HardwareSection, MonitoringSection, OverviewSection, StorageSection } from './pages/server/sections-core'
import { ConsoleSection } from './pages/server/sections-console'
import {
  CredentialsSection,
  DnsSection,
  HostnameSection,
  SettingsSection,
  SshKeysSection,
} from './pages/server/sections-access'
import { IsoSection, PowerSection, ReinstallSection, RescueSection } from './pages/server/sections-ops'
import {
  BackupsSection,
  FirewallSection,
  NetworkingSection,
  SchedulesSection,
  SnapshotsSection,
} from './pages/server/sections-net'
import { NotFoundPage } from './pages/notfound'
import { SupportPage } from './pages/support'
import { BillingPage } from './pages/billing'
import { Card, ErrorNote, PageHeader, Skeleton } from './ui'
import { api, fmt, type Operation } from './lib/api'
import { useEffect } from 'react'

export default function App() {
  return (
    <SessionProvider>
      <BrowserRouter>
        <ToastHost />
        <Routes>
          <Route path="/login" element={<PublicOnly><AuthPage /></PublicOnly>} />
          <Route
            path="/forgot-password"
            element={<PublicOnly><ForgotPasswordPage /></PublicOnly>}
          />
          <Route
            path="/reset-password"
            element={<PublicOnly><ResetPasswordPage /></PublicOnly>}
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
      </BrowserRouter>
    </SessionProvider>
  )
}

function Loading() {
  return (
    <div className="relative z-10 mx-auto flex min-h-screen max-w-md flex-col justify-center gap-3 px-6">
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
  useEffect(() => {
    api
      .get<{ operations: Operation[] }>('/operations')
      .then((d) => {
        setOps(d.operations)
        setError(null)
      })
      .catch((e) => {
        setOps([])
        setError(e instanceof Error ? e.message : 'Could not load operations')
      })
  }, [])

  return (
    <div className="space-y-5">
      <PageHeader
        title="Activity"
        subtitle="Power actions, snapshots, backups and reinstall tasks recorded across your account."
      />
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card padded={false}>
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
            {ops.map((o) => (
              <div key={o.id} className="flex items-center justify-between gap-3 px-5 py-2.5">
                <span className="min-w-0 truncate font-mono text-[13.5px] text-ink">{o.kind}</span>
                <span className="shrink-0 text-[13px] text-dim">{fmt.date(o.created_at)}</span>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}
