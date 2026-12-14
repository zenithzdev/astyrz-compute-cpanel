import { RefreshCw, Send } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { api, fmt } from '../lib/api'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Input,
  SectionTitle,
  Skeleton,
  toast,
  inputClass,
} from '../ui'
import { Messages, priorityTone, statusLabel, statusTone, type Ticket, type TicketMessage } from './support'

const FILTERS = ['all', 'open', 'answered', 'customer_reply', 'closed'] as const

export function TicketsTab() {
  const [rows, setRows] = useState<Ticket[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [filter, setFilter] = useState<(typeof FILTERS)[number]>('open')
  const [term, setTerm] = useState('')
  const [selected, setSelected] = useState<string | null>(null)
  const [thread, setThread] = useState<{ ticket: Ticket; messages: TicketMessage[] } | null>(null)
  const [reply, setReply] = useState('')
  const [busy, setBusy] = useState(false)

  const load = useCallback(async () => {
    try {
      const qs = new URLSearchParams()
      if (filter !== 'all') qs.set('status', filter)
      if (term.trim()) qs.set('q', term.trim())
      const d = await api.get<{ tickets: Ticket[] }>(`/admin/tickets?${qs.toString()}`)
      setRows(d.tickets)
      setError(null)
    } catch (e) {
      setRows([])
      setError(e instanceof Error ? e.message : 'Could not load the queue')
    }
  }, [filter, term])

  const openThread = useCallback(async (id: string) => {
    setSelected(id)
    try {
      setThread(await api.get<{ ticket: Ticket; messages: TicketMessage[] }>(`/admin/tickets/${id}`))
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not open', 'bad')
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  async function send() {
    if (!thread || !reply.trim()) return
    setBusy(true)
    try {
      await api.post(`/admin/tickets/${thread.ticket.id}/messages`, { body: reply.trim() })
      setReply('')
      await openThread(thread.ticket.id)
      await load()
      toast('Reply sent to the customer', 'ok')
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not reply', 'bad')
    } finally {
      setBusy(false)
    }
  }

  async function setStatus(status: string) {
    if (!thread) return
    try {
      await api.post(`/admin/tickets/${thread.ticket.id}/status`, { status })
      await openThread(thread.ticket.id)
      await load()
      toast(`Marked ${statusLabel(status)}`, 'ok')
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not update', 'bad')
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        {FILTERS.map((f) => (
          <Button key={f} size="sm" variant={filter === f ? 'primary' : 'default'} onClick={() => setFilter(f)}>
            {f === 'all' ? 'All' : statusLabel(f)}
          </Button>
        ))}
        <div className="ml-auto flex items-center gap-2">
          <Input
            value={term}
            onChange={(e) => setTerm(e.target.value)}
            placeholder="Search subject, customer, server"
            className="!w-[240px] !py-1.5 !text-[12.5px]"
          />
          <Button size="sm" variant="ghost" onClick={() => void load()} title="Refresh">
            <RefreshCw size={13} />
          </Button>
        </div>
      </div>

      {error && <ErrorNote>{error}</ErrorNote>}

      <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_minmax(0,1.1fr)]">
        <Card padded={false}>
          {!rows ? (
            <div className="space-y-2 p-4">
              <Skeleton className="h-10" />
              <Skeleton className="h-10" />
            </div>
          ) : rows.length === 0 ? (
            <EmptyState title="Queue is clear" body="No tickets match this filter." />
          ) : (
            <div className="max-h-[560px] divide-y divide-line/70 overflow-y-auto scroll-thin">
              {rows.map((t) => (
                <button
                  key={t.id}
                  onClick={() => void openThread(t.id)}
                  className={`block w-full px-4 py-3 text-left transition-colors hover:bg-raised ${
                    selected === t.id ? 'bg-accent-soft' : ''
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <span className="line-clamp-2 text-[13px] font-medium leading-snug text-ink">
                      {t.subject}
                    </span>
                    <Badge tone={statusTone(t.status)}>{statusLabel(t.status)}</Badge>
                  </div>
                  <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-dim">
                    <span className="truncate">{t.customer_email}</span>
                    {t.server_name && <span>· {t.server_name}</span>}
                    <Badge tone={priorityTone(t.priority)}>{t.priority}</Badge>
                    <span className="tnum ml-auto">{fmt.ago(t.last_message_at ?? t.created_at)}</span>
                  </div>
                </button>
              ))}
            </div>
          )}
        </Card>

        <Card padded={false}>
          {!thread ? (
            <EmptyState title="Select a ticket" body="The full thread opens here." />
          ) : (
            <div className="flex max-h-[640px] flex-col">
              <div className="border-b border-line px-4 py-3">
                <div className="flex items-center gap-2">
                  <h3 className="truncate text-[14px] font-medium text-ink">{thread.ticket.subject}</h3>
                  <Badge tone={statusTone(thread.ticket.status)}>
                    {statusLabel(thread.ticket.status)}
                  </Badge>
                </div>
                <div className="mt-0.5 text-[11.5px] text-dim">
                  {thread.ticket.department} · {thread.ticket.priority} priority
                  {thread.ticket.server_name ? ` · ${thread.ticket.server_name}` : ''}
                </div>
                <div className="mt-2 flex flex-wrap gap-1.5">
                  {['open', 'answered', 'closed'].map((s) => (
                    <Button
                      key={s}
                      size="sm"
                      variant={thread.ticket.status === s ? 'primary' : 'default'}
                      onClick={() => void setStatus(s)}
                    >
                      {statusLabel(s)}
                    </Button>
                  ))}
                </div>
              </div>
              <div className="flex-1 overflow-y-auto px-4 py-4 scroll-thin">
                <Messages messages={thread.messages} />
              </div>
              <div className="border-t border-line px-4 py-3">
                <textarea
                  value={reply}
                  onChange={(e) => setReply(e.target.value)}
                  rows={2}
                  placeholder="Reply as support…"
                  className={`${inputClass} resize-none`}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) void send()
                  }}
                />
                <div className="mt-2 flex justify-end">
                  <Button
                    variant="primary"
                    size="sm"
                    loading={busy}
                    disabled={!reply.trim()}
                    onClick={() => void send()}
                  >
                    <Send size={13} /> Send reply
                  </Button>
                </div>
              </div>
            </div>
          )}
        </Card>
      </div>

      <SectionTitle hint="customers are notified in the panel; email delivery needs SMTP">
        Support queue
      </SectionTitle>
    </div>
  )
}
