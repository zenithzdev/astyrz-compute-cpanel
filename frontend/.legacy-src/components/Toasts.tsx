import { createContext, useCallback, useContext, useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import { CheckCircle2, Info, TriangleAlert, X } from 'lucide-react'

type Tone = 'ok' | 'warn' | 'err' | 'info'
interface Toast {
  id: number
  title: string
  body?: string
  tone: Tone
}

interface ToastContextValue {
  push: (title: string, body?: string, tone?: Tone) => void
}

const ToastContext = createContext<ToastContextValue | null>(null)
let seq = 0

export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<Toast[]>([])

  const push = useCallback((title: string, body?: string, tone: Tone = 'info') => {
    const id = ++seq
    setItems((prev) => [...prev.slice(-3), { id, title, body, tone }])
    window.setTimeout(() => setItems((prev) => prev.filter((t) => t.id !== id)), 6000)
  }, [])

  const value = useMemo(() => ({ push }), [push])
  const Icon = (tone: Tone) => (tone === 'ok' ? CheckCircle2 : tone === 'warn' ? TriangleAlert : tone === 'err' ? TriangleAlert : Info)

  return (
    <ToastContext.Provider value={value}>
      {children}
      <div className="toasts" role="status" aria-live="polite">
        {items.map((t) => {
          const IconCmp = Icon(t.tone)
          return (
            <div key={t.id} className={`toast toast-${t.tone}`}>
              <IconCmp size={16} />
              <div>
                <strong>{t.title}</strong>
                {t.body ? <p>{t.body}</p> : null}
              </div>
              <button className="icon-btn" onClick={() => setItems((prev) => prev.filter((x) => x.id !== t.id))} aria-label="Dismiss">
                <X size={14} />
              </button>
            </div>
          )
        })}
      </div>
    </ToastContext.Provider>
  )
}

export function useToast(): ToastContextValue {
  const ctx = useContext(ToastContext)
  if (!ctx) throw new Error('useToast outside provider')
  return ctx
}
