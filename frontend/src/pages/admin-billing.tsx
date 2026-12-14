import { Download, FilePlus2, RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { api, fmt, type VmList } from '../lib/api'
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
  fmtMoney,
  inputClass,
  toast,
} from '../ui'
import { invoiceTone } from './billing'

type Invoice = {
  id: string
  number: string
  customer_id: string
  status: string
  currency: string
  subtotal_cents: number
  tax_cents: number
  total_cents: number
  issued_at: string
  due_at: string
  paid_at: string | null
}
type Settings = {
  currency: string
  tax_rate_bp: number
  tax_label: string
  invoice_prefix: string
  company_name: string
  company_address: string | null
  company_tax_id: string | null
  payment_terms_days: number
}
type ServiceRequest = {
  id: string
  server_id: string
  kind: string
  status: string
  created_at: string
  server_name: string | null
  customer_email: string | null
  details: Record<string, unknown>
}
type Revenue = {
  month_cents: number
  lifetime_cents: number
  summary: { open_cents: number; open_invoices: number; overdue_cents: number; overdue_invoices: number; currency: string }
  expiring: Array<{ id: string; name: string; customer_email: string; days_left: number }>
  overdue: Array<{ id: string; name: string; customer_email: string; days_left: number }>
  pending_requests: ServiceRequest[]
}

export function BillingTab() {
  const [rev, setRev] = useState<Revenue | null>(null)
  const [invoices, setInvoices] = useState<Invoice[] | null>(null)
  const [requests, setRequests] = useState<ServiceRequest[]>([])
  const [settings, setSettings] = useState<Settings | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const [r, i, q, s] = await Promise.all([
        api.get<Revenue>('/admin/billing/revenue'),
        api.get<{ invoices: Invoice[] }>('/admin/invoices?limit=50'),
        api.get<{ requests: ServiceRequest[] }>('/admin/service-requests?status=pending'),
        api.get<{ settings: Settings }>('/admin/billing/settings'),
      ])
      setRev(r)
      setInvoices(i.invoices)
      setRequests(q.requests)
      setSettings(s.settings)
      setError(null)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load billing')
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  async function pay(inv: Invoice) {
    const reference = window.prompt(
      `Recording a manual payment of ${fmtMoney(inv.total_cents, inv.currency)} for ${inv.number}.\n\nBank / transfer reference (optional):`,
      '',
    )
    if (reference === null) return
    setBusy(inv.id)
    try {
      await api.post(`/admin/invoices/${inv.id}/pay`, {
        method: 'manual',
        reference: reference.trim() || undefined,
      })
      toast(`${inv.number} marked paid`, 'ok')
      await load()
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not mark paid', 'bad')
    } finally {
      setBusy(null)
    }
  }

  async function voidInvoice(inv: Invoice) {
    setBusy(inv.id)
    try {
      await api.post(`/admin/invoices/${inv.id}/void`, {})
      toast(`${inv.number} voided`, 'ok')
      await load()
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not void', 'bad')
    } finally {
      setBusy(null)
    }
  }

  async function download(inv: Invoice) {
    try {
      const res = await fetch(`/api/v1/admin/invoices/${inv.id}/pdf`, { credentials: 'same-origin' })
      if (!res.ok) throw new Error(`PDF unavailable (${res.status})`)
      const url = URL.createObjectURL(await res.blob())
      const a = document.createElement('a')
      a.href = url
      a.download = `${inv.number}.pdf`
      a.click()
      URL.revokeObjectURL(url)
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Download failed', 'bad')
    }
  }

  async function decide(req: ServiceRequest, status: 'approved' | 'rejected') {
    try {
      await api.post(`/admin/service-requests/${req.id}/decide`, { status })
      toast(`Request ${status}`, 'ok')
      await load()
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not decide', 'bad')
    }
  }

  if (error) return <ErrorNote>{error}</ErrorNote>
  if (!rev || !invoices || !settings) return <Skeleton className="h-64" />

  return (
    <div className="space-y-4">
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat label="Revenue this month" value={fmtMoney(rev.month_cents, settings.currency)} tone="accent" />
        <Stat label="Collected lifetime" value={fmtMoney(rev.lifetime_cents, settings.currency)} />
        <Stat
          label="Outstanding"
          value={fmtMoney(rev.summary.open_cents, settings.currency)}
          sub={`${rev.summary.open_invoices} unpaid`}
        />
        <Stat
          label="Overdue"
          value={fmtMoney(rev.summary.overdue_cents, settings.currency)}
          sub={`${rev.summary.overdue_invoices} past due`}
        />
      </div>

      <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1.35fr)_minmax(0,1fr)]">
        <Card padded={false}>
          <div className="flex items-center justify-between px-4 py-3">
            <SectionTitle hint={`${invoices.length} shown`}>Invoices</SectionTitle>
            <div className="flex items-center gap-1.5">
              <NewInvoiceButton onDone={load} />
              <Button size="sm" variant="ghost" onClick={() => void load()} title="Refresh">
                <RefreshCw size={13} />
              </Button>
            </div>
          </div>
          {invoices.length === 0 ? (
            <EmptyState title="No invoices" body="Generate one from a server's billing entry." />
          ) : (
            <div className="max-h-[420px] divide-y divide-line/70 overflow-y-auto scroll-thin">
              {invoices.map((inv) => (
                <div key={inv.id} className="flex flex-wrap items-center gap-2 px-4 py-2.5">
                  <span className="tnum font-mono text-[12px] text-ink">{inv.number}</span>
                  <Badge tone={invoiceTone(inv.status)}>{inv.status}</Badge>
                  <span className="tnum font-mono text-[12.5px] text-ink">
                    {fmtMoney(inv.total_cents, inv.currency)}
                  </span>
                  <span className="text-[11px] text-dim">due {fmt.date(inv.due_at)}</span>
                  <div className="ml-auto flex items-center gap-1">
                    <Button size="sm" variant="ghost" onClick={() => void download(inv)} title="PDF">
                      <Download size={13} />
                    </Button>
                    {inv.status !== 'paid' && inv.status !== 'void' && (
                      <>
                        <Button
                          size="sm"
                          variant="primary"
                          loading={busy === inv.id}
                          onClick={() => void pay(inv)}
                        >
                          Mark paid
                        </Button>
                        <Button size="sm" variant="ghost" onClick={() => void voidInvoice(inv)}>
                          Void
                        </Button>
                      </>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </Card>

        <div className="space-y-4">
          <Card>
            <SectionTitle hint="applies to new invoices">Billing settings</SectionTitle>
            <SettingsForm settings={settings} onSaved={load} />
          </Card>

          <Card>
            <SectionTitle hint="expiring within 14 days">Renewals</SectionTitle>
            {rev.expiring.length === 0 && rev.overdue.length === 0 ? (
              <p className="text-[12px] text-dim">No service is close to expiry.</p>
            ) : (
              <ul className="space-y-1.5 text-[12px]">
                {rev.overdue.map((s) => (
                  <li key={s.id} className="flex items-center gap-2">
                    <Badge tone="bad">expired</Badge>
                    <span className="text-ink">{s.name}</span>
                    <span className="text-dim">{s.customer_email}</span>
                  </li>
                ))}
                {rev.expiring.map((s) => (
                  <li key={s.id} className="flex items-center gap-2">
                    <Badge tone="warn">{s.days_left}d</Badge>
                    <span className="text-ink">{s.name}</span>
                    <span className="text-dim">{s.customer_email}</span>
                  </li>
                ))}
              </ul>
            )}
          </Card>

          <Card>
            <SectionTitle hint={`${requests.length} pending`}>Service requests</SectionTitle>
            {requests.length === 0 ? (
              <p className="text-[12px] text-dim">Nothing waiting.</p>
            ) : (
              <div className="space-y-2">
                {requests.map((r) => (
                  <div key={r.id} className="rounded-lg border border-line px-3 py-2">
                    <div className="flex flex-wrap items-center gap-2 text-[12px]">
                      <Badge tone={r.kind === 'cancel' ? 'bad' : 'accent'}>{r.kind}</Badge>
                      <span className="text-ink">{r.server_name}</span>
                      <span className="truncate text-[11px] text-dim">{r.customer_email}</span>
                    </div>
                    <div className="mt-1.5 flex gap-1.5">
                      <Button size="sm" variant="primary" onClick={() => void decide(r, 'approved')}>
                        Approve
                      </Button>
                      <Button size="sm" onClick={() => void decide(r, 'rejected')}>
                        Reject
                      </Button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </Card>
        </div>
      </div>
    </div>
  )
}

function NewInvoiceButton({ onDone }: { onDone: () => Promise<void> }) {
  const [open, setOpen] = useState(false)
  const [vms, setVms] = useState<VmList['vms']>([])
  const [serverId, setServerId] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    setError(null)
    api
      .get<VmList>('/vms?scope=all')
      .then((d) => setVms(d.vms.filter((v) => v.owner_email)))
      .catch(() => setVms([]))
  }, [open])

  async function create() {
    setBusy(true)
    setError(null)
    try {
      const d = await api.post<{ invoice: Invoice }>('/admin/invoices/service', {
        server_id: serverId,
      })
      toast(`Invoice ${d.invoice.number} created`, 'ok')
      setOpen(false)
      setServerId('')
      await onDone()
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not create the invoice')
    } finally {
      setBusy(false)
    }
  }

  if (!open) {
    return (
      <Button size="sm" onClick={() => setOpen(true)}>
        <FilePlus2 size={13} /> New invoice
      </Button>
    )
  }
  return (
    <div className="flex items-center gap-1.5">
      <select
        value={serverId}
        onChange={(e) => setServerId(e.target.value)}
        className={`${inputClass} !w-[190px] !py-1 !text-[12px]`}
      >
        <option value="">Select server…</option>
        {vms.map((v) => (
          <option key={v.id} value={v.id}>
            {v.name}
          </option>
        ))}
      </select>
      <Button size="sm" variant="primary" loading={busy} disabled={!serverId} onClick={() => void create()}>
        Create
      </Button>
      <Button size="sm" variant="ghost" onClick={() => setOpen(false)}>
        Cancel
      </Button>
      {error && <span className="text-[11px] text-bad">{error}</span>}
    </div>
  )
}

function SettingsForm({ settings, onSaved }: { settings: Settings; onSaved: () => Promise<void> }) {
  const [form, setForm] = useState(settings)
  const [busy, setBusy] = useState(false)

  useEffect(() => setForm(settings), [settings])

  async function save() {
    setBusy(true)
    try {
      await api.put('/admin/billing/settings', {
        ...form,
        tax_rate_bp: Number(form.tax_rate_bp),
        payment_terms_days: Number(form.payment_terms_days),
      })
      toast('Billing settings saved', 'ok')
      await onSaved()
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not save', 'bad')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-2.5">
      <div className="grid grid-cols-3 gap-2">
        <Field label="Currency">
          <Input
            value={form.currency}
            maxLength={3}
            onChange={(e) => setForm({ ...form, currency: e.target.value.toUpperCase() })}
            className="!py-1.5 !text-[12.5px]"
          />
        </Field>
        <Field label="Tax %">
          <Input
            value={(form.tax_rate_bp / 100).toString()}
            inputMode="decimal"
            onChange={(e) => setForm({ ...form, tax_rate_bp: Math.round(Number(e.target.value) * 100) })}
            className="!py-1.5 !text-[12.5px]"
          />
        </Field>
        <Field label="Terms (days)">
          <Input
            value={String(form.payment_terms_days)}
            inputMode="numeric"
            onChange={(e) => setForm({ ...form, payment_terms_days: Number(e.target.value) })}
            className="!py-1.5 !text-[12.5px]"
          />
        </Field>
      </div>
      <div className="grid grid-cols-2 gap-2">
        <Field label="Invoice prefix">
          <Input
            value={form.invoice_prefix}
            onChange={(e) => setForm({ ...form, invoice_prefix: e.target.value.toUpperCase() })}
            className="!py-1.5 !text-[12.5px]"
          />
        </Field>
        <Field label="Tax label">
          <Input
            value={form.tax_label}
            onChange={(e) => setForm({ ...form, tax_label: e.target.value })}
            className="!py-1.5 !text-[12.5px]"
          />
        </Field>
      </div>
      <Field label="Company name">
        <Input
          value={form.company_name}
          onChange={(e) => setForm({ ...form, company_name: e.target.value })}
          className="!py-1.5 !text-[12.5px]"
        />
      </Field>
      <Field label="Address" hint="Appears on every invoice PDF.">
        <textarea
          value={form.company_address ?? ''}
          onChange={(e) => setForm({ ...form, company_address: e.target.value })}
          rows={2}
          className={`${inputClass} resize-none !py-1.5 !text-[12.5px]`}
        />
      </Field>
      <Field label="Tax ID">
        <Input
          value={form.company_tax_id ?? ''}
          onChange={(e) => setForm({ ...form, company_tax_id: e.target.value })}
          className="!py-1.5 !text-[12.5px]"
        />
      </Field>
      <Button size="sm" variant="primary" loading={busy} onClick={() => void save()}>
        Save settings
      </Button>
    </div>
  )
}
