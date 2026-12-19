import { Bell, Check } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { api } from '../lib/api'
import { usePoll } from '../lib/poll'
import { toast } from '../ui'

type Note = {
  id: string
  kind: string
  title: string
  body: string | null
  link: string | null
  read_at: string | null
  created_at: string
}

/// Bell in the app header. Counts unread items and marks one read when opened.
export function NotificationBell() {
  const [notes, setNotes] = useState<Note[]>([])
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)

  const [unavailable, setUnavailable] = useState(false)
  usePoll(async signal => {
    try {
      const r = await api.get<{ notifications: Note[] }>('/notifications', signal)
      if (signal.aborted) return
      setNotes(r.notifications)
      setUnavailable(false)
    } catch {
      if (!signal.aborted) setUnavailable(true)
    }
  }, 60000, true, 'notifications')

  useEffect(() => {
    function onDoc(e: MouseEvent) {
      if (open && box.current && !box.current.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('mousedown', onDoc)
    return () => document.removeEventListener('mousedown', onDoc)
  }, [open])

  async function markRead(id: string) {
    try {
      await api.post(`/notifications/${id}/read`)
      setNotes((n) => n.map((x) => (x.id === id ? { ...x, read_at: new Date().toISOString() } : x)))
    } catch {
      toast('Could not mark notification as read.', 'bad')
    }
  }

  const unread = notes.filter((n) => !n.read_at).length

  return (
    <div className="relative" ref={box} onKeyDown={e => {
      if (e.key === 'Escape') { setOpen(false); box.current?.querySelector('button')?.focus() }
    }}>
      <button
        onClick={() => setOpen((o) => !o)}
        aria-expanded={open}
        className="relative grid h-10 w-10 place-items-center rounded-lg text-muted transition-colors hover:bg-hover hover:text-ink"
        aria-label={unread > 0 ? `${unread} unread notifications` : 'Notifications'}
      >
        <Bell size={16} />
        {unread > 0 && (
          <span className="absolute right-0.5 top-0.5 flex h-[15px] min-w-[15px] items-center justify-center rounded-full bg-accent px-1 text-[10px] font-semibold text-on-accent">
            {unread > 9 ? '9+' : unread}
          </span>
        )}
      </button>
      {open && (
        <div className="elevated fixed inset-x-3 top-[56px] z-50 overflow-hidden rounded-lg sm:absolute sm:left-auto sm:right-0 sm:top-[44px] sm:w-[320px]">
          {unavailable && <p role="status" className="p-3 text-sm text-warn">Notifications are temporarily unavailable.</p>}
          <div className="flex items-center justify-between border-b border-line px-3.5 py-2.5">
            <span className="text-[12.5px] font-semibold text-ink">Notifications</span>
            {unread > 0 && (
              <span className="rounded-full border border-accent/30 bg-accent-soft px-2 py-[1px] text-[10px] font-semibold text-accentInk">
                {unread} unread
              </span>
            )}
          </div>
          {notes.length === 0 ? (
            <p className="px-3 py-6 text-center text-[13.5px] text-dim">Nothing yet.</p>
          ) : (
            <div className="max-h-[330px] divide-y divide-line overflow-y-auto scroll-thin">
              {notes.map((n) => (
                <div key={n.id} className="px-3.5 py-3 transition-colors hover:bg-raised">
                  <div className="flex items-start gap-2">
                    <span
                      className={`mt-[5px] h-1.5 w-1.5 shrink-0 rounded-full ${n.read_at ? 'bg-line-strong' : 'bg-accent'}`}
                    />
                    <div className="min-w-0">
                      <p className="text-[13px] font-medium leading-snug text-ink">{n.title}</p>
                      {n.body && <p className="mt-0.5 text-[12.5px] leading-relaxed text-muted">{n.body}</p>}
                      <p className="mt-1 text-[11px] text-dim">{new Date(n.created_at).toLocaleString()}</p>
                    </div>
                    {!n.read_at && (
                      <button
                        onClick={() => void markRead(n.id)}
                        className="ml-auto shrink-0 rounded p-1 text-dim hover:text-ink"
                        aria-label="Mark as read"
                      >
                        <Check size={12} />
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
