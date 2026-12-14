import { useCallback, useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { CircleStop, Disc3, LifeBuoy, Pause, Play, Power, RefreshCcw, RotateCcw, ShieldAlert } from 'lucide-react'
import { api, ApiFailure, type Operation } from '../../lib/api'
import {
  Badge,
  Button,
  Card,
  FloatingProgress,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  Modal,
  Rows,
  SectionTitle,
  Skeleton,
  StateBadge,
  toast,
} from '../../ui'
import { useServer } from './ServerLayout'

// ---------------------------------------------------------------- power

const ACTIONS = [
  {
    id: 'start',
    label: 'Start',
    hint: 'Power the server on.',
    destructive: false,
    confirm: false,
    icon: Play,
  },
  {
    id: 'shutdown',
    label: 'Graceful shutdown',
    hint: 'Asks the OS to shut down cleanly via ACPI.',
    destructive: false,
    confirm: true,
    icon: CircleStop,
  },
  {
    id: 'reboot',
    label: 'Reboot',
    hint: 'Graceful ACPI restart.',
    destructive: false,
    confirm: true,
    icon: RotateCcw,
  },
  {
    id: 'stop',
    label: 'Force stop',
    hint: 'Cuts power immediately. Unsaved data is lost.',
    destructive: true,
    confirm: true,
    icon: Power,
  },
  {
    id: 'reset',
    label: 'Reset',
    hint: 'Hard reset of the virtual machine.',
    destructive: true,
    confirm: true,
    icon: ShieldAlert,
  },
  {
    id: 'pause',
    label: 'Pause',
    hint: 'Freezes the VM, keeping its memory.',
    destructive: false,
    confirm: false,
    icon: Pause,
  },
  {
    id: 'resume',
    label: 'Resume',
    hint: 'Continues a paused VM.',
    destructive: false,
    confirm: false,
    icon: Play,
  },
  {
    id: 'suspend',
    label: 'Suspend to disk',
    hint: 'Saves state to disk and powers off. Resume is not possible from the panel after this.',
    destructive: true,
    confirm: true,
    icon: LifeBuoy,
  },
] as const

export function PowerSection() {
  const { detail, reload } = useServer()
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [confirming, setConfirming] = useState<(typeof ACTIONS)[number] | null>(null)
  const [ops, setOps] = useState<Operation[]>([])

  const loadOps = useCallback(() => {
    api
      .get<{ operations: Operation[] }>(`/vms/${detail.vm.id}/operations`)
      .then((r) => setOps(r.operations.slice(0, 8)))
      .catch(() => setOps([]))
  }, [detail.vm.id])

  useEffect(loadOps, [loadOps])

  const state = detail.live?.state ?? detail.vm.state

  async function run(action: string) {
    setBusy(action)
    setError(null)
    setConfirming(null) // close the dialog first; the action continues in the background
    try {
      // The UI already showed its confirmation modal for destructive actions, so the
      // backend's confirm contract is satisfied here (force stop / reset require it).
      await api.post(`/vms/${detail.vm.id}/power`, { action, confirm: true })
      toast(`${action} queued`, 'ok')
      void reload()
      setTimeout(loadOps, 1500)
    } catch (e) {
      setError(e instanceof Error ? e.message : `${action} failed`)
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      <Card>
        <div className="mb-3.5 flex flex-wrap items-center justify-between gap-2">
          <SectionTitle>Power actions</SectionTitle>
          <StateBadge state={state} />
        </div>
        <div className="grid gap-2 sm:grid-cols-2">
          {ACTIONS.map((a) => {
            const Icon = a.icon
            return (
              <button
                key={a.id}
                onClick={() => (a.confirm ? setConfirming(a) : void run(a.id))}
                disabled={busy !== null}
                className={`group rounded-lg border bg-panel px-3 py-2.5 text-left transition-[border-color,background-color,box-shadow] disabled:opacity-50 ${
                  a.destructive
                    ? 'border-bad/30 hover:border-bad/50 hover:bg-bad/10'
                    : 'border-line hover:border-line-strong hover:bg-raised'
                }`}
              >
                <div className="flex items-center gap-2">
                  <span
                    className={`grid h-7 w-7 place-items-center rounded border ${
                      a.destructive
                        ? 'border-bad/30 bg-bad/10 text-bad'
                        : 'border-line bg-raised text-muted group-hover:text-ink'
                    }`}
                  >
                    <Icon size={13} />
                  </span>
                  <span className={`text-[13px] font-medium ${a.destructive ? 'text-bad' : 'text-ink'}`}>
                    {a.label}
                  </span>
                  {busy === a.id && <span className="ml-auto text-[11px] text-dim">working…</span>}
                </div>
                <p className="mt-1.5 text-[11.5px] leading-relaxed text-muted">{a.hint}</p>
              </button>
            )
          })}
        </div>
        <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
          Graceful actions ask the guest to cooperate. Force stop and reset cut power at the
          hypervisor and can lose unsaved data.
        </p>
      </Card>

      <Card>
        <SectionTitle hint="from the node">Task results</SectionTitle>
        {ops.length === 0 ? (
          <p className="py-2 text-[12.5px] text-muted">No power tasks recorded yet.</p>
        ) : (
          <div className="divide-y divide-line">
            {ops.map((o) => (
              <div key={o.id} className="flex flex-wrap items-center gap-2 py-2 text-[12px]">
                <Badge tone={o.state === 'succeeded' ? 'ok' : o.state === 'failed' ? 'bad' : 'neutral'}>{o.state}</Badge>
                <span className="text-muted">{o.kind}</span>
                {o.error_message && <span className="font-mono text-[11px] text-bad/90">{o.error_message}</span>}
                <span className="ml-auto text-[11px] text-dim">{new Date(o.created_at).toLocaleTimeString()}</span>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Modal open={confirming !== null} onClose={() => setConfirming(null)} title={`Confirm ${confirming?.label ?? ''}`}>
        <div className="space-y-3">
          <div className="flex items-start gap-2 rounded-lg border border-bad/30 bg-bad/5 px-3 py-2 text-[12px] text-muted">
            <ShieldAlert size={14} className="mt-0.5 shrink-0 text-bad" />
            {confirming?.hint}
          </div>
          <div className="flex justify-end gap-2">
            <Button onClick={() => setConfirming(null)}>Cancel</Button>
            <Button
              variant={confirming?.destructive ? 'dangerSolid' : 'primary'}
              loading={busy === confirming?.id}
              onClick={() => confirming && void run(confirming.id)}
            >
              {confirming?.label}
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}

// ---------------------------------------------------------------- reinstall

type OsTemplate = {
  id: string
  slug: string
  name: string
  family: string
  pve_vmid: number | null
  requires_cloudinit: boolean
  min_disk_gib: number
  is_active: boolean
  os_type?: 'linux' | 'windows' | 'bsd'
  arch?: string
  version?: string | null
}

type Availability = {
  state: 'loading' | 'available' | 'unavailable' | 'development'
  reason: string | null
}

/**
 * Reinstall availability mirrors the backend exactly: the operator switch
 * (REINSTALL_DISABLED) makes it Unavailable; zero provisioned OS images make it
 * Under Development. Nothing is presented as working when it is not.
 */
export function ReinstallSection() {
  const { detail, reload } = useServer()
  const [templates, setTemplates] = useState<OsTemplate[] | null>(null)
  const [availability, setAvailability] = useState<Availability>({ state: 'loading', reason: null })
  const [selected, setSelected] = useState<string>('')
  const [typed, setTyped] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [step, setStep] = useState<'form' | 'confirm'>('form')
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null)
  const [progress, setProgress] = useState<{ state: string; error: string | null } | null>(null)
  // Floating progress bar: the customer should see the reinstall advance without watching text.
  const [job, setJob] = useState<{
    id: string
    label: string
    state: 'running' | 'ok' | 'error'
    percent: number
    detail: string | null
  } | null>(null)

  useEffect(() => {
    api
      .get<{ templates: OsTemplate[] }>('/templates')
      .then((r) => {
        const rows = (r.templates ?? []).filter((t) => t.is_active)
        setTemplates(rows)
        if (rows.some((t) => t.pve_vmid != null)) {
          setAvailability({ state: 'available', reason: null })
        } else {
          setAvailability({
            state: 'development',
            reason:
              'No operating system images are provisioned on the nodes yet. Your provider must publish an image before reinstalls can run.',
          })
        }
      })
      .catch((e) => {
        setTemplates([])
        if (e instanceof ApiFailure && e.code === 'REINSTALL_DISABLED') {
          setAvailability({
            state: 'unavailable',
            reason: 'Reinstalls are switched off on this deployment. Ask your provider to enable them.',
          })
        } else {
          setAvailability({
            state: 'unavailable',
            reason: e instanceof Error ? e.message : 'Could not load the operating system catalogue',
          })
        }
      })
  }, [])

  const usable = (templates ?? []).filter((t) => t.pve_vmid != null)
  const grouped = usable.reduce<Record<string, OsTemplate[]>>((acc, t) => {
    ;(acc[t.family] ??= []).push(t)
    return acc
  }, {})
  const chosen = usable.find((t) => t.slug === selected)
  const expectedName = detail.vm.hostname ?? detail.vm.name

  // The backend persists its chain step in the operation payload (0..6).
  const STEP_PCT: Record<number, number> = { 0: 4, 1: 12, 2: 26, 3: 46, 4: 62, 5: 76, 6: 88 }
  const STEP_LABEL: Record<number, string> = {
    1: 'Stopping the server',
    2: 'Removing the old disk',
    3: 'Deploying the new image',
    4: 'Restoring CPU, RAM and network',
    5: 'Resizing the boot disk',
    6: 'Starting the server',
  }

  async function submit() {
    if (!chosen) return
    setBusy(true)
    setError(null)
    try {
      const r = await api.post<{ operation_id: string; warning: string }>(
        `/vms/${detail.vm.id}/reinstall`,
        { template: chosen.slug, confirm_hostname: typed },
      )
      setResult({
        ok: true,
        message:
          r.warning ?? 'Reinstall queued. The server redeploys from the image; the disk is erased.',
      })
      // Close the confirmation dialog as soon as the operation is accepted: the floating
      // progress bar takes over and there is nothing left to confirm.
      setStep('form')
      setTyped('')
      if (r.operation_id) {
        const opId = r.operation_id
        setJob({
          id: opId,
          label: `Reinstalling ${chosen.name}`,
          state: 'running',
          percent: 3,
          detail: 'Queued on the node',
        })
        let tries = 0
        const timer = window.setInterval(async () => {
          tries += 1
          try {
            const op = await api.get<{ operation: Operation }>(`/operations/${opId}`)
            setProgress({ state: op.operation.state, error: op.operation.error_message ?? null })

            const stepRaw = (op.operation.payload as { step?: number } | undefined)?.step ?? 0
            const stepNo = Number.isFinite(Number(stepRaw)) ? Number(stepRaw) : 0
            const done = ['succeeded', 'failed', 'cancelled'].includes(op.operation.state)
            setJob((prev) =>
              prev && prev.id === opId
                ? {
                    ...prev,
                    state:
                      op.operation.state === 'succeeded'
                        ? 'ok'
                        : done
                          ? 'error'
                          : 'running',
                    percent: op.operation.state === 'succeeded' ? 100 : (STEP_PCT[stepNo] ?? prev.percent),
                    detail:
                      op.operation.state === 'succeeded'
                        ? 'Server is back online with the new system.'
                        : (op.operation.error_message ??
                          (STEP_LABEL[stepNo] ?? 'Working on the node')),
                  }
                : prev,
            )

            if (done || tries > 240) {
              window.clearInterval(timer)
              await reload()
              // Leave the confirmation on screen long enough to read, then get out of the way.
              window.setTimeout(() => setJob((p) => (p && p.id === opId ? null : p)), 6000)
            }
          } catch {
            if (tries > 10) window.clearInterval(timer)
          }
        }, 3000)
      }
    } catch (e) {
      setResult({
        ok: false,
        message:
          e instanceof ApiFailure && Array.isArray(e.details) && e.details.length
            ? (e.details as Array<{ message: string }>).map((d) => d.message).join(' ')
            : e instanceof Error
              ? e.message
              : 'The node rejected the reinstall',
      })
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}

      {availability.state !== 'available' && (
        <div className="flex items-start gap-3 rounded-lg border border-warn/30 bg-warn/5 px-4 py-3">
          <Disc3 size={16} className="mt-0.5 shrink-0 text-warn" />
          <div>
            <div className="text-[13px] font-medium text-ink">
              {availability.state === 'development' ? 'Under development' : 'Unavailable'}
            </div>
            <p className="mt-0.5 text-[12.5px] leading-relaxed text-muted">{availability.reason}</p>
          </div>
        </div>
      )}

      {result && (
        <div
          className={`rounded-lg border px-3 py-2.5 text-[12.5px] ${
            result.ok ? 'border-ok/30 bg-ok/10 text-ok' : 'border-bad/30 bg-bad/10 text-bad'
          }`}
        >
          {result.message}
          {result.ok && progress && (
            <span className="mt-1 block font-mono text-[11px] opacity-90">
              deployment: {progress.state}
              {progress.error ? ` — ${progress.error}` : ''}
            </span>
          )}
          {result.ok && progress?.state === 'succeeded' && (
            <span className="mt-2 block">
              <Button
                size="sm"
                variant="primary"
                onClick={() => {
                  void api
                    .post<{ password: string }>(`/vms/${detail.vm.id}/credentials/reveal`, {})
                    .then((r) =>
                      setResult({
                        ok: true,
                        message: `New root password: ${r.password} — it is also stored on the Access credentials page.`,
                      }),
                    )
                    .catch((e) =>
                      setResult({
                        ok: false,
                        message: e instanceof Error ? e.message : 'Could not reveal the credential',
                      }),
                    )
                }}
              >
                Show the new root password
              </Button>
            </span>
          )}
        </div>
      )}

      <div className="flex items-start gap-2 rounded-lg border border-bad/30 bg-bad/5 px-3 py-2.5 text-[12px] leading-relaxed text-bad">
        <ShieldAlert size={14} className="mt-0.5 shrink-0 text-bad" />
        Reinstalling erases every disk on this server. Files, databases and configuration are
        destroyed. Backups are untouched.
      </div>

      <Card>
        <SectionTitle hint="operator-approved images">Operating system</SectionTitle>
        {!templates ? (
          <Skeleton className="h-24 w-full" />
        ) : (templates ?? []).length === 0 ? (
          <EmptyState
            icon={<Disc3 size={18} />}
            title="No installation images"
            body="No OS image is registered on the nodes yet, so there is nothing to deploy."
          />
        ) : usable.length === 0 ? (
          <EmptyState
            icon={<Disc3 size={18} />}
            title="Images are being prepared"
            body="Operating systems are registered but not provisioned on the nodes yet. Your provider must finish publishing an image before reinstalls can run."
          />
        ) : (
          <div className="space-y-3">
            {Object.entries(grouped).map(([family, list]) => (
              <div key={family}>
                <p className="mb-1 text-[10.5px] font-semibold uppercase tracking-[0.08em] text-dim">
                  {family}
                </p>
                <div className="grid gap-1.5 sm:grid-cols-2">
                  {list.map((t) => (
                    <button
                      key={t.id}
                      onClick={() => setSelected(t.slug)}
                      className={`rounded-lg border px-3 py-2 text-left transition-colors ${
                        selected === t.slug
                          ? 'border-accent bg-accent-soft'
                          : 'border-line bg-panel hover:border-line-strong hover:bg-raised'
                      }`}
                    >
                      <span className="text-[12.5px] text-ink">{t.name}</span>
                      {t.version && (
                        <span className="ml-1.5 font-mono text-[11px] text-dim">{t.version}</span>
                      )}
                      {t.arch && t.arch !== 'amd64' && (
                        <span className="ml-1.5 rounded bg-raised px-1 py-px font-mono text-[10px] text-dim">
                          {t.arch}
                        </span>
                      )}
                      {t.os_type === 'windows' && (
                        <span className="ml-1.5 rounded bg-accent-soft px-1 py-px text-[10px] text-accentInk">
                          Windows
                        </span>
                      )}
                      {t.os_type === 'bsd' && (
                        <span className="ml-1.5 rounded bg-raised px-1 py-px text-[10px] text-dim">
                          BSD
                        </span>
                      )}
                      <span className="mt-0.5 block font-mono text-[10.5px] text-dim">
                        min disk {t.min_disk_gib} GiB
                      </span>
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        )}
      </Card>

      <Card>
        <SectionTitle hint="installed at deploy time">Access after reinstall</SectionTitle>
        <Rows
          items={[
            {
              label: 'Root credential',
              value:
                chosen?.os_type === 'windows'
                  ? 'Windows images keep the credentials they were built with; they are shown after the reinstall.'
                  : 'A fresh password is generated for you and shown on the Access credentials page.',
            },
            {
              label: 'SSH keys',
              value: 'Public keys from your account are installed automatically when the image supports them.',
            },
          ]}
        />
        <p className="mt-3 text-[11.5px] leading-relaxed text-dim">
          Manage keys any time on the{' '}
          <Link to={`/servers/${detail.vm.id}/ssh-keys`} className="font-medium text-accent hover:underline">
            SSH keys
          </Link>{' '}
          page. Private keys never leave your machine.
        </p>
      </Card>

      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="primary"
          disabled={availability.state !== 'available' || !chosen}
          onClick={() => {
            setTyped('')
            setStep('confirm')
          }}
        >
          Reinstall this server
        </Button>
        <span className="text-[11.5px] text-dim">
          {!chosen
            ? 'Select an operating system above to continue.'
            : 'Next you must type the server name to confirm.'}
        </span>
        <FloatingProgress
          open={job !== null}
          title={job?.label ?? ''}
          detail={job?.detail ?? null}
          percent={job?.percent ?? 0}
          state={job?.state ?? 'running'}
          onDismiss={() => setJob(null)}
        />
      </div>

      <Modal open={step === 'confirm'} onClose={() => setStep('form')} title="Confirm reinstall">
        <div className="space-y-3">
          <p className="text-[12.5px] leading-relaxed text-muted">
            This destroys every disk of <span className="text-ink">{detail.vm.name}</span> and deploys{' '}
            <span className="text-ink">{chosen?.name}</span>. Type{' '}
            <span className="font-mono text-ink">{expectedName}</span> to continue.
          </p>
          <Field label="Server name">
            <Input value={typed} onChange={(e) => setTyped(e.target.value)} className="font-mono" />
          </Field>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setStep('form')}>
              Cancel
            </Button>
            <Button
              variant="dangerSolid"
              loading={busy}
              disabled={typed !== expectedName}
              onClick={() => void submit()}
            >
              Destroy and reinstall
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}

// ---------------------------------------------------------------- ISO

type Iso = { id: string; volid: string; label: string | null; storage: string }

export function IsoSection() {
  const { detail } = useServer()
  const [data, setData] = useState<{ allowed: Iso[]; mounted: string | null } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      setData(await api.get<{ allowed: Iso[]; mounted: string | null }>(`/vms/${detail.vm.id}/isos`))
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load images')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function mount(volid: string) {
    setBusy(volid)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/iso/mount`, { volid })
      toast('Image mounted', 'ok')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not mount')
    } finally {
      setBusy(null)
    }
  }

  async function unmount() {
    setBusy('unmount')
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/iso/unmount`)
      toast('Image unmounted', 'ok')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not unmount')
    } finally {
      setBusy(null)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <SectionTitle hint="approved by your provider">Mounted media</SectionTitle>
        {!data ? (
          <Skeleton className="h-8 w-full" />
        ) : data.mounted ? (
          <div className="flex flex-wrap items-center gap-2">
            <Badge tone="accent">mounted</Badge>
            <span className="font-mono text-[12px] text-ink">{data.mounted}</span>
            <Button size="sm" variant="ghost" className="ml-auto" loading={busy === 'unmount'} onClick={() => void unmount()}>
              Unmount
            </Button>
          </div>
        ) : (
          <p className="text-[12.5px] text-muted">No image mounted.</p>
        )}
      </Card>

      <Card>
        <SectionTitle>Approved images</SectionTitle>
        {!data ? (
          <Skeleton className="h-16 w-full" />
        ) : data.allowed.length === 0 ? (
          <EmptyState icon={<Disc3 size={18} />} title="No images approved" body="Ask support to approve installation media for this node." />
        ) : (
          <div className="divide-y divide-line">
            {data.allowed.map((iso) => (
              <div key={iso.id} className="flex flex-wrap items-center gap-2 py-2.5">
                <span className="text-[12.5px] text-ink">{iso.label ?? iso.volid}</span>
                <span className="font-mono text-[11px] text-dim">{iso.volid}</span>
                <Button
                  size="sm"
                  variant="ghost"
                  className="ml-auto"
                  loading={busy === iso.volid}
                  disabled={data.mounted === iso.volid}
                  onClick={() => void mount(iso.volid)}
                >
                  Mount
                </Button>
              </div>
            ))}
          </div>
        )}
      </Card>
    </div>
  )
}

// ---------------------------------------------------------------- rescue

export function RescueSection() {
  const { detail } = useServer()
  const [state, setState] = useState<{ rescue: { active: boolean; iso_volid: string | null; enabled_at: string | null }; allowed: Iso[] } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [iso, setIso] = useState('')
  const [confirm, setConfirm] = useState(false)

  const load = useCallback(async () => {
    try {
      const r = await api.get<{ rescue: { active: boolean; iso_volid: string | null; enabled_at: string | null }; allowed: Iso[] }>(
        `/vms/${detail.vm.id}/rescue`,
      )
      setState(r)
      setIso(r.rescue.iso_volid ?? r.allowed[0]?.volid ?? '')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load rescue state')
    }
  }, [detail.vm.id])

  useEffect(() => {
    void load()
  }, [load])

  async function enable() {
    setBusy(true)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/rescue/enable`, { iso_volid: iso || null })
      toast('Rescue mode armed', 'ok')
      setConfirm(false)
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not enable rescue mode')
    } finally {
      setBusy(false)
    }
  }

  async function disable() {
    setBusy(true)
    setError(null)
    try {
      await api.post(`/vms/${detail.vm.id}/rescue/disable`)
      toast('Normal boot restored', 'ok')
      await load()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not disable rescue mode')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-4">
      {error && <ErrorNote>{error}</ErrorNote>}
      <Card>
        <SectionTitle hint="boots a live image instead of the installed system">Rescue mode</SectionTitle>
        {!state ? (
          <Skeleton className="h-20 w-full" />
        ) : (
          <>
            <Rows
              items={[
                { label: 'Status', value: <Badge tone={state.rescue.active ? 'warn' : 'neutral'}>{state.rescue.active ? 'armed' : 'off'}</Badge> },
                { label: 'Image', value: state.rescue.iso_volid ?? '—', mono: true },
                { label: 'Enabled', value: state.rescue.enabled_at ? new Date(state.rescue.enabled_at).toLocaleString() : '—' },
              ]}
            />
            <div className="mt-3 space-y-3">
              {state.allowed.length === 0 ? (
                <p className="text-[12.5px] leading-relaxed text-muted">
                  No rescue image is approved for this node. Your provider has to add one before rescue
                  mode can be armed — the panel will not boot an arbitrary image.
                </p>
              ) : (
                <>
                  <Field label="Rescue image">
                    <select
                      value={iso}
                      onChange={(e) => setIso(e.target.value)}
                      className="h-[38px] w-full rounded-md border border-line-strong bg-panel px-2.5 text-[13px] text-ink outline-none focus:border-accent focus:ring-2 focus:ring-[rgba(126,90,226,0.22)]"
                    >
                      {state.allowed.map((i) => (
                        <option key={i.id} value={i.volid}>
                          {i.label ?? i.volid}
                        </option>
                      ))}
                    </select>
                  </Field>
                  {state.rescue.active ? (
                    <Button variant="primary" loading={busy} onClick={() => void disable()}>
                      Restore normal boot
                    </Button>
                  ) : (
                    <Button variant="primary" onClick={() => setConfirm(true)}>
                      <LifeBuoy size={13} /> Arm rescue mode
                    </Button>
                  )}
                </>
              )}
            </div>
          </>
        )}
      </Card>

      <Modal open={confirm} onClose={() => setConfirm(false)} title="Arm rescue mode">
        <div className="space-y-3">
          <p className="text-[12.5px] leading-relaxed text-muted">
            The server will boot from the rescue image on its next start. Your installed system stays on
            disk untouched; turning rescue mode off restores the normal boot order.
          </p>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={() => setConfirm(false)}>
              Cancel
            </Button>
            <Button variant="primary" loading={busy} onClick={() => void enable()}>
              Arm
            </Button>
          </div>
        </div>
      </Modal>
    </div>
  )
}
