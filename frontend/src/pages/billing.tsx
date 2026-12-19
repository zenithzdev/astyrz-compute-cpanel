import { AlertTriangle, ArrowUpRight, Download, FileText, Receipt, Wallet } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { api, fmt } from '../lib/api'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Field,
  Modal,
  PageHeader,
  SectionTitle,
  Skeleton,
  Stat,
  Tabs,
  fmtMoney,
  toast,
} from '../ui'

type Invoice = {
  id: string
  number: string
  status: 'draft' | 'open' | 'issued' | 'overdue' | 'paid' | 'void'
  currency: string
  subtotal_cents: number
  tax_rate_bp: number
  tax_cents: number
  total_cents: number
  amount_paid_cents: number
  issued_at: string
  due_at: string
  paid_at: string | null
  notes: string | null
}
type Item = {
  id: number
  description: string
  quantity: number
  unit_price_cents: number
  amount_cents: number
  period_start: string | null
  period_end: string | null
}
type Payment = {
  id: string
  invoice_id: string
  amount_cents: number
  currency: string
  method: string
  reference: string | null
  created_at: string
}
type Request = {
  id: string
  server_id: string
  server_name: string | null
  kind: string
  status: string
  created_at: string
  note: string | null
}
type Summary = {
  open_invoices: number
  open_cents: number
  paid_cents: number
  overdue_invoices: number
  overdue_cents: number
  currency: string
}

export function invoiceTone(status: string): 'ok' | 'warn' | 'bad' | 'neutral' {
  if (status === 'paid') return 'ok'
  if (status === 'overdue') return 'bad'
  if (status === 'void') return 'neutral'
  return 'warn'
}

export function BillingPage() {
  const [data, setData] = useState<{
    summary: Summary
    open_invoices: Invoice[]
    payments: Payment[]
  } | null>(null)
  const [invoices, setInvoices] = useState<Invoice[] | null>(null)
  const [requests, setRequests] = useState<Request[]>([])
  const [error, setError] = useState<string | null>(null)
  const [tab, setTab] = useState<'invoices' | 'payments' | 'requests'>('invoices')
  const [openId, setOpenId] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      const [s, i, r] = await Promise.all([
        api.get<{ summary: Summary; open_invoices: Invoice[]; payments: Payment[] }>('/billing/summary'),
        api.get<{ invoices: Invoice[] }>('/billing/invoices'),
        api.get<{ requests: Request[] }>('/billing/requests'),
      ])
      setData(s)
      setInvoices(i.invoices)
      setRequests(r.requests)
      setError(null)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load billing')
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  if (error && !data) return <ErrorNote>{error}</ErrorNote>
  if (!data || !invoices) return <BillingSkeleton />

  const cur = data.summary.currency

  return (
    <div className="space-y-5">
      <PageHeader
        title="Billing"
        subtitle="Invoices, payments and service renewals. Amounts are shown exactly as charged."
      />

      {error && <ErrorNote>{error}</ErrorNote>}

      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        <Stat
          label="Outstanding"
          value={fmtMoney(data.summary.open_cents, cur)}
          icon={<Wallet size={14} strokeWidth={1.75} />}
          sub={`${data.summary.open_invoices} invoice${data.summary.open_invoices === 1 ? '' : 's'} unpaid`}
          tone={data.summary.open_cents > 0 ? 'accent' : 'default'}
        />
        <Stat
          label="Overdue"
          value={fmtMoney(data.summary.overdue_cents, cur)}
          icon={<AlertTriangle size={14} strokeWidth={1.75} />}
          sub={
            data.summary.overdue_invoices > 0
              ? `${data.summary.overdue_invoices} past the due date`
              : 'nothing past due'
          }
        />
        <Stat
          label="Paid to date"
          value={fmtMoney(data.summary.paid_cents, cur)}
          icon={<Receipt size={14} strokeWidth={1.75} />}
          sub={`${invoices.filter((i) => i.status === 'paid').length} settled invoice${invoices.filter((i) => i.status === 'paid').length === 1 ? '' : 's'}`}
        />
        <Stat
          label="Open requests"
          value={requests.filter((r) => r.status === 'pending').length}
          icon={<ArrowUpRight size={14} strokeWidth={1.75} />}
          sub="upgrades, downgrades and cancellations"
        />
      </div>

      <Tabs
        tabs={[
          { id: 'invoices', label: 'Invoices', count: invoices.length },
          { id: 'payments', label: 'Transactions', count: data.payments.length },
          { id: 'requests', label: 'Requests', count: requests.length },
        ]}
        active={tab}
        onChange={setTab}
      />

      {tab === 'invoices' && (
        <Card padded={false}>
          {invoices.length === 0 ? (
            <EmptyState
              icon={<FileText size={16} />}
              title="No invoices yet"
              body="Invoices appear here when a service is billed."
            />
          ) : (
            <div className="divide-y divide-line/70">
              {invoices.map((inv) => {
                const overdue = inv.status === 'overdue' ||
                  (['open', 'issued'].includes(inv.status) && new Date(inv.due_at) < new Date())
                return (
                  <button
                    key={inv.id}
                    onClick={() => setOpenId(inv.id)}
                    className="flex w-full flex-wrap items-center gap-3 px-4 py-3 text-left transition-colors hover:bg-raised"
                  >
                    <span className="tnum w-[132px] shrink-0 font-mono text-[12px] text-ink">
                      {inv.number}
                    </span>
                    <Badge tone={overdue ? 'bad' : invoiceTone(inv.status)}>
                      {overdue ? 'overdue' : inv.status}
                    </Badge>
                    <span className="text-[12px] text-dim">
                      issued {fmt.date(inv.issued_at)} · due {fmt.date(inv.due_at)}
                    </span>
                    <span className="tnum ml-auto font-mono text-[13px] text-ink">
                      {fmtMoney(inv.total_cents, inv.currency)}
                    </span>
                  </button>
                )
              })}
            </div>
          )}
        </Card>
      )}

      {tab === 'payments' && (
        <Card padded={false}>
          {data.payments.length === 0 ? (
            <EmptyState
              icon={<Receipt size={16} />}
              title="No transactions"
              body="Recorded payments appear here with their reference."
            />
          ) : (
            <div className="divide-y divide-line/70">
              {data.payments.map((p) => (
                <div key={p.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5">
                  <Badge tone="ok">{p.method}</Badge>
                  <span className="text-[12px] text-muted">{p.reference ?? 'no reference'}</span>
                  <span className="tnum ml-auto font-mono text-[12.5px] text-ink">
                    {fmtMoney(p.amount_cents, p.currency)}
                  </span>
                  <span className="tnum w-[86px] shrink-0 text-right text-[11px] text-dim">
                    {fmt.ago(p.created_at)}
                  </span>
                </div>
              ))}
            </div>
          )}
        </Card>
      )}

      {tab === 'requests' && (
        <Card padded={false}>
          {requests.length === 0 ? (
            <EmptyState
              icon={<ArrowUpRight size={16} />}
              title="No requests"
              body="Ask for an upgrade, downgrade or cancellation from a server's page."
            />
          ) : (
            <div className="divide-y divide-line/70">
              {requests.map((r) => (
                <div key={r.id} className="flex flex-wrap items-center gap-3 px-4 py-2.5">
                  <Badge
                    tone={r.status === 'approved' ? 'ok' : r.status === 'rejected' ? 'bad' : 'warn'}
                  >
                    {r.status}
                  </Badge>
                  <span className="text-[12.5px] text-ink">{r.kind}</span>
                  <span className="text-[12px] text-dim">{r.server_name}</span>
                  {r.note && <span className="text-[11.5px] text-muted">· {r.note}</span>}
                  <span className="tnum ml-auto text-[11px] text-dim">{fmt.ago(r.created_at)}</span>
                </div>
              ))}
            </div>
          )}
        </Card>
      )}

      <InvoiceModal id={openId} onClose={() => setOpenId(null)} onPaid={load} />
    </div>
  )
}

function InvoiceModal({
  id,
  onClose,
  onPaid,
}: {
  id: string | null
  onClose: () => void
  onPaid: () => Promise<void>
}) {
  const [detail, setDetail] = useState<{ invoice: Invoice; items: Item[]; payments: Payment[] } | null>(
    null,
  )
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!id) {
      setDetail(null)
      return
    }
    setError(null)
    api
      .get<{ invoice: Invoice; items: Item[]; payments: Payment[] }>(`/billing/invoices/${id}`)
      .then(setDetail)
      .catch((e) => setError(e instanceof Error ? e.message : 'Could not open the invoice'))
  }, [id])

  async function download() {
    if (!detail) return
    try {
      const res = await fetch(`/api/v1/billing/invoices/${detail.invoice.id}/pdf`, {
        credentials: 'same-origin',
      })
      if (!res.ok) throw new Error(`PDF unavailable (${res.status})`)
      const blob = await res.blob()
      const url = URL.createObjectURL(blob)
      const a = document.createElement('a')
      a.href = url
      a.download = `${detail.invoice.number}.pdf`
      a.click()
      URL.revokeObjectURL(url)
      toast('Invoice downloaded', 'ok')
      void onPaid()
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Download failed', 'bad')
    }
  }

  return (
    <Modal
      open={Boolean(id)}
      onClose={onClose}
      title={detail ? `Invoice ${detail.invoice.number}` : 'Invoice'}
      width="max-w-xl"
      footer={
        <>
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" onClick={() => void download()} disabled={!detail}>
            <Download size={13} /> Download PDF
          </Button>
        </>
      }
    >
      {error && <ErrorNote>{error}</ErrorNote>}
      {!detail ? (
        <Skeleton className="h-40" />
      ) : (
        <div className="space-y-4">
          <div className="flex flex-wrap items-center gap-2 text-[12px] text-dim">
            <Badge tone={invoiceTone(detail.invoice.status)}>{detail.invoice.status}</Badge>
            <span>issued {fmt.date(detail.invoice.issued_at)}</span>
            <span>· due {fmt.date(detail.invoice.due_at)}</span>
            {detail.invoice.paid_at && <span>· paid {fmt.date(detail.invoice.paid_at)}</span>}
          </div>

          <div className="divide-y divide-line/70 rounded-lg border border-line">
            {detail.items.map((it) => (
              <div key={it.id} className="flex items-start gap-3 px-3 py-2">
                <div className="min-w-0 flex-1">
                  <div className="text-[12.5px] text-ink">{it.description}</div>
                  {it.period_start && it.period_end && (
                    <div className="text-[11px] text-dim">
                      {fmt.date(it.period_start)} – {fmt.date(it.period_end)}
                    </div>
                  )}
                </div>
                <span className="tnum shrink-0 font-mono text-[12.5px] text-ink">
                  {fmtMoney(it.amount_cents, detail.invoice.currency)}
                </span>
              </div>
            ))}
          </div>

          <div className="space-y-1 text-[12.5px]">
            <Row
              label="Subtotal"
              value={fmtMoney(detail.invoice.subtotal_cents, detail.invoice.currency)}
            />
            <Row
              label={`Tax (${(detail.invoice.tax_rate_bp / 100).toFixed(2)} %)`}
              value={fmtMoney(detail.invoice.tax_cents, detail.invoice.currency)}
            />
            <div className="flex items-baseline justify-between border-t border-line pt-1.5 text-[13.5px] font-medium text-ink">
              <span>Total</span>
              <span className="tnum font-mono">
                {fmtMoney(detail.invoice.total_cents, detail.invoice.currency)}
              </span>
            </div>
          </div>

          {detail.payments.length > 0 && (
            <div>
              <SectionTitle>Payments</SectionTitle>
              <div className="space-y-1.5">
                {detail.payments.map((p) => (
                  <div key={p.id} className="flex items-center gap-2 text-[12px] text-muted">
                    <Badge tone="ok">{p.method}</Badge>
                    <span>{p.reference ?? 'no reference'}</span>
                    <span className="tnum ml-auto font-mono text-ink">
                      {fmtMoney(p.amount_cents, p.currency)}
                    </span>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
    </Modal>
  )
}

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between text-muted">
      <span>{label}</span>
      <span className="tnum font-mono text-ink">{value}</span>
    </div>
  )
}

function BillingSkeleton() {
  return (
    <div className="space-y-5">
      <Skeleton className="h-8 w-40" />
      <div className="grid grid-cols-2 gap-3 xl:grid-cols-4">
        {[0, 1, 2, 3].map((i) => (
          <Skeleton key={i} className="h-[96px]" />
        ))}
      </div>
      <Skeleton className="h-[240px]" />
    </div>
  )
}

/** Small helper used by the admin side too. */
export function fmtPrice(cents: number, currency: string) {
  return fmtMoney(cents, currency)
}

export function useBillingSettings() {
  return null
}

export const BILLING_TAB_ICON = <Field label="" children={null} />
