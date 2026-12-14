import { useEffect, useId } from 'react'
import type { ReactNode } from 'react'
import { AlertTriangle, Inbox, RefreshCw, X } from 'lucide-react'
import { ApiError } from '../lib/api'
import { stateLabel, stateTone } from '../lib/format'

export function Card({ children, className = '', tight = false, style }: { children: ReactNode; className?: string; tight?: boolean; style?: React.CSSProperties }) {
  return <section className={`card ${tight ? 'card-tight' : ''} ${className}`} style={style}>{children}</section>
}

export function CardHeader({ title, sub, action }: { title: ReactNode; sub?: ReactNode; action?: ReactNode }) {
  return (
    <header className="card-head">
      <div>
        <h2>{title}</h2>
        {sub ? <p>{sub}</p> : null}
      </div>
      {action ? <div className="card-action">{action}</div> : null}
    </header>
  )
}

type ButtonProps = {
  children: ReactNode
  onClick?: () => void
  variant?: 'primary' | 'secondary' | 'ghost' | 'danger'
  size?: 'sm' | 'md'
  disabled?: boolean
  loading?: boolean
  type?: 'button' | 'submit'
  title?: string
  className?: string
}

export function Button({ children, onClick, variant = 'secondary', size = 'md', disabled, loading, type = 'button', title, className = '' }: ButtonProps) {
  return (
    <button
      type={type}
      title={title}
      onClick={onClick}
      disabled={disabled || loading}
      className={`btn btn-${variant} btn-${size} ${className}`}
    >
      {loading ? <span className="btn-dots" aria-hidden="true"><i /><i /><i /></span> : null}
      {children}
    </button>
  )
}

export function Input(props: React.InputHTMLAttributes<HTMLInputElement> & { label?: string; hint?: string }) {
  const { label, hint, id, ...rest } = props
  const auto = useId()
  const inputId = id || auto
  return (
    <label className="field" htmlFor={inputId}>
      {label ? <span className="field-label">{label}</span> : null}
      <input id={inputId} {...rest} />
      {hint ? <span className="field-hint">{hint}</span> : null}
    </label>
  )
}

export function Select(props: React.SelectHTMLAttributes<HTMLSelectElement> & { label?: string }) {
  const { label, id, children, ...rest } = props
  const auto = useId()
  const selectId = id || auto
  return (
    <label className="field" htmlFor={selectId}>
      {label ? <span className="field-label">{label}</span> : null}
      <select id={selectId} {...rest}>{children}</select>
    </label>
  )
}

export function Badge({ children, tone = 'muted' }: { children: ReactNode; tone?: 'ok' | 'warn' | 'err' | 'muted' | 'accent' }) {
  return <span className={`badge badge-${tone}`}>{children}</span>
}

export function StateBadge({ state }: { state: string }) {
  const tone = stateTone(state)
  return (
    <span className={`state state-${tone}`}>
      <i />
      {stateLabel(state)}
    </span>
  )
}

export function Dot({ tone }: { tone: 'ok' | 'warn' | 'err' | 'muted' }) {
  return <i className={`dot dot-${tone}`} />
}

export function Bar({ value, tone = 'accent', label }: { value: number; tone?: 'accent' | 'warn' | 'err' | 'muted'; label?: string }) {
  const v = Math.max(0, Math.min(100, Math.round(value)))
  return (
    <div className={`bar bar-${tone}`} role="progressbar" aria-valuenow={v} aria-valuemin={0} aria-valuemax={100} aria-label={label}>
      <span style={{ width: `${v}%` }} />
    </div>
  )
}

export function Skeleton({ h = 14, w = '100%', className = '' }: { h?: number; w?: string | number; className?: string }) {
  return <span className={`skel ${className}`} style={{ height: h, width: w }} aria-hidden="true" />
}

export function SkeletonRows({ rows = 4, cols = 3 }: { rows?: number; cols?: number }) {
  return (
    <div className="skel-rows" aria-label="Loading">
      {Array.from({ length: rows }).map((_, r) => (
        <div className="skel-row" key={r}>
          {Array.from({ length: cols }).map((__, c) => (
            <Skeleton key={c} h={12} w={c === 0 ? '42%' : `${18 + ((r + c) % 3) * 9}%`} />
          ))}
        </div>
      ))}
    </div>
  )
}

export function EmptyState({ icon, title, body, action }: { icon?: ReactNode; title: string; body?: ReactNode; action?: ReactNode }) {
  return (
    <div className="empty">
      <div className="empty-icon">{icon ?? <Inbox size={18} />}</div>
      <h3>{title}</h3>
      {body ? <p>{body}</p> : null}
      {action ? <div className="empty-action">{action}</div> : null}
    </div>
  )
}

export function ErrorState({ error, onRetry }: { error: Error | null; onRetry?: () => void }) {
  const api = error instanceof ApiError ? error : null
  const message = error?.message || 'Something went wrong.'
  return (
    <div className="error-state" role="alert">
      <AlertTriangle size={18} />
      <div>
        <strong>{api?.status === 403 ? 'Not available for this account' : 'Request failed'}</strong>
        <p>{message}</p>
        {api?.requestId ? <code>request {api.requestId}</code> : null}
      </div>
      {onRetry ? (
        <Button size="sm" onClick={onRetry} variant="secondary"><RefreshCw size={13} /> Retry</Button>
      ) : null}
    </div>
  )
}

export function Modal({ open, onClose, title, children, footer, width = 520 }: { open: boolean; onClose: () => void; title: string; children: ReactNode; footer?: ReactNode; width?: number }) {
  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
    }
    document.addEventListener('keydown', onKey)
    const prev = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    return () => {
      document.removeEventListener('keydown', onKey)
      document.body.style.overflow = prev
    }
  }, [open, onClose])

  if (!open) return null
  return (
    <div className="overlay" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose() }}>
      <div className="modal" style={{ maxWidth: width }} role="dialog" aria-modal="true" aria-label={title}>
        <header>
          <h2>{title}</h2>
          <button className="icon-btn" onClick={onClose} aria-label="Close"><X size={16} /></button>
        </header>
        <div className="modal-body">{children}</div>
        {footer ? <footer>{footer}</footer> : null}
      </div>
    </div>
  )
}

export function PageHeader({ title, sub, actions, eyebrow }: { title: string; sub?: ReactNode; actions?: ReactNode; eyebrow?: string }) {
  return (
    <div className="page-head">
      <div>
        {eyebrow ? <div className="eyebrow">{eyebrow}</div> : null}
        <h1>{title}</h1>
        {sub ? <p>{sub}</p> : null}
      </div>
      {actions ? <div className="page-actions">{actions}</div> : null}
    </div>
  )
}

export function Stat({ label, value, sub, foot }: { label: string; value: ReactNode; sub?: ReactNode; foot?: ReactNode }) {
  return (
    <div className="stat">
      <span className="stat-label">{label}</span>
      <div className="stat-value">{value}</div>
      {sub ? <div className="stat-sub">{sub}</div> : null}
      {foot ? <div className="stat-foot">{foot}</div> : null}
    </div>
  )
}

export function InlineNote({ children, tone = 'info' }: { children: ReactNode; tone?: 'info' | 'warn' }) {
  return <div className={`note note-${tone}`}>{children}</div>
}
