import { LifeBuoy, MessagesSquare, Plus, Send, X } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, fmt, type VmList } from '../lib/api'
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorNote,
  Field,
  Input,
  Modal,
  PageHeader,
  SectionTitle,
  Skeleton,
  Tabs,
  inputClass,
  toast,
} from '../ui'

export type Ticket = {
  id: string
  subject: string
  department: string
  priority: string
  status: string
  server_name: string | null
  created_at: string
  updated_at: string
  last_message_at: string | null
  message_count: number
  customer_email?: string
}

export type TicketMessage = {
  id: number
  author_role: 'customer' | 'staff'
  author_name: string | null
  body: string
  created_at: string
}

const DEPARTMENTS = [
  { id: 'technical', label: 'Technical' },
  { id: 'billing', label: 'Billing' },
  { id: 'network', label: 'Network' },
  { id: 'abuse', label: 'Abuse' },
]
const PRIORITIES = [
  { id: 'low', label: 'Low' },
  { id: 'normal', label: 'Normal' },
  { id: 'high', label: 'High' },
  { id: 'urgent', label: 'Urgent' },
]

export function statusTone(status: string): 'ok' | 'warn' | 'bad' | 'neutral' | 'accent' {
  if (status === 'open') return 'accent'
  if (status === 'answered') return 'ok'
  if (status === 'customer_reply') return 'warn'
  return 'neutral'
}

export function statusLabel(status: string) {
  return status === 'customer_reply' ? 'customer replied' : status
}

export function priorityTone(p: string): 'bad' | 'warn' | 'neutral' {
  return p === 'urgent' ? 'bad' : p === 'high' ? 'warn' : 'neutral'
}

export function Messages({ messages }: { messages: TicketMessage[] }) {
  return (
    <div className="space-y-2.5">
      {messages.map((m) => {
        const staff = m.author_role === 'staff'
        return (
          <div key={m.id} className={`flex ${staff ? 'justify-start' : 'justify-end'}`}>
            <div
              className={`max-w-[85%] rounded-xl border px-3.5 py-2.5 ${
                staff
                  ? 'border-accent/30 bg-accent-soft'
                  : 'border-line bg-raised/60'
              }`}
            >
              <div className="mb-1 flex items-center gap-2 text-[10.5px] uppercase tracking-[0.08em] text-dim">
                <span className={staff ? 'text-accentInk' : 'text-muted'}>
                  {staff ? m.author_name || 'support' : 'you'}
                </span>
                <span className="tnum">{fmt.date(m.created_at)}</span>
              </div>
              <p className="whitespace-pre-wrap break-words text-[13px] leading-relaxed text-ink">
                {m.body}
              </p>
            </div>
          </div>
        )
      })}
    </div>
  )
}

export function SupportPage() {
  const [tickets, setTickets] = useState<Ticket[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [filter, setFilter] = useState<'all' | 'open' | 'answered' | 'customer_reply' | 'closed'>('all')
  const [selected, setSelected] = useState<string | null>(null)
  const [thread, setThread] = useState<{ ticket: Ticket; messages: TicketMessage[] } | null>(null)
  const [compose, setCompose] = useState(false)
  const [reply, setReply] = useState('')
  const [sending, setSending] = useState(false)
  const scrollRef = useRef<HTMLDivElement>(null)

  const load = useCallback(async () => {
    try {
      const q = filter === 'all' ? '' : `?status=${filter}`
      const d = await api.get<{ tickets: Ticket[] }>(`/tickets${q}`)
      setTickets(d.tickets)
      setError(null)
      return d.tickets
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not load tickets')
      setTickets([])
      return []
    }
  }, [filter])

  const loadThread = useCallback(async (id: string) => {
    try {
      const d = await api.get<{ ticket: Ticket; messages: TicketMessage[] }>(`/tickets/${id}`)
      setThread(d)
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not open the ticket')
    }
  }, [])

  useEffect(() => {
    void load()
  }, [load])

  useEffect(() => {
    if (!selected) {
      setThread(null)
      return
    }
    void loadThread(selected)
  }, [selected, loadThread])

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight, behavior: 'smooth' })
  }, [thread?.messages.length])

  async function sendReply() {
    if (!thread || !reply.trim()) return
    setSending(true)
    try {
      await api.post(`/tickets/${thread.ticket.id}/messages`, { body: reply.trim() })
      setReply('')
      await loadThread(thread.ticket.id)
      await load()
      toast('Reply sent', 'ok')
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not send', 'bad')
    } finally {
      setSending(false)
    }
  }

  async function closeTicket() {
    if (!thread) return
    try {
      await api.post(`/tickets/${thread.ticket.id}/close`, {})
      await loadThread(thread.ticket.id)
      await load()
      toast('Ticket closed', 'ok')
    } catch (e) {
      toast(e instanceof Error ? e.message : 'Could not close', 'bad')
    }
  }

  const counts = useMemo(() => {
    const c = { all: tickets?.length ?? 0 }
    return c
  }, [tickets])

  return (
    <div className="space-y-5">
      <PageHeader
        title="Support"
        subtitle="Ask about a server, a bill or a network issue. Replies appear here."
        actions={
          <Button variant="primary" onClick={() => setCompose(true)}>
            <Plus size={14} /> New ticket
          </Button>
        }
      />

      {error && <ErrorNote>{error}</ErrorNote>}

      <Tabs
        tabs={[
          { id: 'all', label: 'All', count: counts.all },
          { id: 'open', label: 'Open' },
          { id: 'answered', label: 'Answered' },
          { id: 'customer_reply', label: 'Waiting on us' },
          { id: 'closed', label: 'Closed' },
        ]}
        active={filter}
        onChange={setFilter}
      />

      {tickets && tickets.length === 0 ? (
        <Card>
          <EmptyState
            icon={<LifeBuoy size={18} />}
            title="No support tickets"
            body="Open a ticket and replies arrive here and by email."
            action={
              <Button variant="primary" onClick={() => setCompose(true)}>
                <Plus size={14} /> New ticket
              </Button>
            }
          />
        </Card>
      ) : (
      <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,340px)_minmax(0,1fr)]">
        <Card padded={false} className={selected ? 'hidden lg:block' : ''}>
          {!tickets ? (
            <div className="space-y-2 p-4">
              <Skeleton className="h-12" />
              <Skeleton className="h-12" />
              <Skeleton className="h-12" />
            </div>
          ) : tickets.length === 0 ? (
            <EmptyState
              icon={<LifeBuoy size={16} />}
              title="No tickets here"
              body="Open a ticket and the reply lands on this page and by email."
            />
          ) : (
            <div className="max-h-[560px] divide-y divide-line/70 overflow-y-auto scroll-thin">
              {tickets.map((t) => (
                <button
                  key={t.id}
                  onClick={() => setSelected(t.id)}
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
                  <div className="mt-1.5 flex items-center gap-2 text-[11px] text-dim">
                    <span className="uppercase tracking-[0.06em]">{t.department}</span>
                    {t.server_name && <span className="truncate">· {t.server_name}</span>}
                    <span className="tnum ml-auto shrink-0">
                      {fmt.ago(t.last_message_at ?? t.created_at)}
                    </span>
                  </div>
                </button>
              ))}
            </div>
          )}
        </Card>

        <Card padded={false} className={selected ? '' : 'hidden lg:block'}>
          {!thread ? (
            <EmptyState
              icon={<MessagesSquare size={16} />}
              title="Select a ticket"
              body="Pick a conversation on the left, or open a new one."
            />
          ) : (
            <div className="flex max-h-[640px] flex-col">
              <div className="flex items-start justify-between gap-3 border-b border-line px-4 py-3">
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <h2 className="truncate text-[14px] font-medium text-ink">
                      {thread.ticket.subject}
                    </h2>
                    <Badge tone={statusTone(thread.ticket.status)}>
                      {statusLabel(thread.ticket.status)}
                    </Badge>
                  </div>
                  <div className="mt-0.5 text-[11.5px] text-dim">
                    {thread.ticket.department} · {thread.ticket.priority} priority
                    {thread.ticket.server_name ? ` · ${thread.ticket.server_name}` : ''} · opened{' '}
                    {fmt.date(thread.ticket.created_at)}
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    onClick={() => setSelected(null)}
                    className="rounded p-1 text-dim hover:bg-hover hover:text-ink lg:hidden"
                    aria-label="Back"
                  >
                    <X size={15} />
                  </button>
                  {thread.ticket.status !== 'closed' && (
                    <Button size="sm" variant="ghost" onClick={() => void closeTicket()}>
                      Close
                    </Button>
                  )}
                </div>
              </div>

              <div ref={scrollRef} className="flex-1 overflow-y-auto px-4 py-4 scroll-thin">
                <Messages messages={thread.messages} />
              </div>

              {thread.ticket.status === 'closed' ? (
                <div className="border-t border-line px-4 py-3 text-[12px] text-dim">
                  This ticket is closed. Open a new one if the problem is back.
                </div>
              ) : (
                <div className="border-t border-line px-4 py-3">
                  <textarea
                    value={reply}
                    onChange={(e) => setReply(e.target.value)}
                    rows={2}
                    placeholder="Write a reply…"
                    className={`${inputClass} resize-none`}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) void sendReply()
                    }}
                  />
                  <div className="mt-2 flex items-center justify-between">
                    <span className="text-[11px] text-dim">⌘/Ctrl + Enter sends</span>
                    <Button
                      variant="primary"
                      size="sm"
                      loading={sending}
                      disabled={!reply.trim()}
                      onClick={() => void sendReply()}
                    >
                      <Send size={13} /> Send
                    </Button>
                  </div>
                </div>
              )}
            </div>
          )}
        </Card>
      </div>
      )}

      <NewTicketModal
        open={compose}
        onClose={() => setCompose(false)}
        onCreated={async (id) => {
          setCompose(false)
          setFilter('all')
          const list = await load()
          if (list.some((t) => t.id === id)) setSelected(id)
        }}
      />
    </div>
  )
}

function NewTicketModal({
  open,
  onClose,
  onCreated,
}: {
  open: boolean
  onClose: () => void
  onCreated: (id: string) => void
}) {
  const [vms, setVms] = useState<VmList['vms']>([])
  const [subject, setSubject] = useState('')
  const [body, setBody] = useState('')
  const [department, setDepartment] = useState('technical')
  const [priority, setPriority] = useState('normal')
  const [serverId, setServerId] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    api
      .get<VmList>('/vms')
      .then((d) => setVms(d.vms))
      .catch(() => setVms([]))
  }, [open])

  useEffect(() => {
    if (open) {
      setSubject('')
      setBody('')
      setDepartment('technical')
      setPriority('normal')
      setServerId('')
      setError(null)
    }
  }, [open])

  async function submit() {
    setBusy(true)
    setError(null)
    try {
      const d = await api.post<{ ticket: Ticket }>('/tickets', {
        subject,
        body,
        department,
        priority,
        server_id: serverId || undefined,
      })
      onCreated(d.ticket.id)
      toast('Ticket opened', 'ok')
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Could not open the ticket')
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="New ticket"
      width="max-w-lg"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={subject.trim().length < 4 || body.trim().length < 2}
            onClick={() => void submit()}
          >
            Open ticket
          </Button>
        </>
      }
    >
      <div className="space-y-3">
        {error && <ErrorNote>{error}</ErrorNote>}
        <Field label="Subject">
          <Input
            value={subject}
            onChange={(e) => setSubject(e.target.value)}
            placeholder="Short summary of the problem"
            maxLength={160}
            autoFocus
          />
        </Field>
        <div className="grid grid-cols-2 gap-3">
          <Field label="Department">
            <select
              value={department}
              onChange={(e) => setDepartment(e.target.value)}
              className={inputClass}
            >
              {DEPARTMENTS.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.label}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Priority">
            <select
              value={priority}
              onChange={(e) => setPriority(e.target.value)}
              className={inputClass}
            >
              {PRIORITIES.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>
          </Field>
        </div>
        <Field label="Related server" hint="Optional — helps us look at the right machine.">
          <select
            value={serverId}
            onChange={(e) => setServerId(e.target.value)}
            className={inputClass}
          >
            <option value="">Not server-specific</option>
            {vms.map((v) => (
              <option key={v.id} value={v.id}>
                {v.name} (#{v.vmid})
              </option>
            ))}
          </select>
        </Field>
        <Field label="Message">
          <textarea
            value={body}
            onChange={(e) => setBody(e.target.value)}
            rows={5}
            placeholder="What happened, when it started, and what you already tried."
            className={`${inputClass} resize-none`}
            maxLength={8000}
          />
        </Field>
        <SectionTitle hint={`${body.length}/8000`}>&nbsp;</SectionTitle>
      </div>
    </Modal>
  )
}
