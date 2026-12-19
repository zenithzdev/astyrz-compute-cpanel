import { AnimatePresence, motion } from 'framer-motion'
import type { ReactNode } from 'react'
import { useEffect, useId, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AlertTriangle, CheckCircle2, Info, X } from 'lucide-react'

// ---------------------------------------------------------------- button

type ButtonVariant = 'default' | 'primary' | 'danger' | 'dangerSolid' | 'ghost'

export function Button({
  children,
  onClick,
  variant = 'default',
  size = 'md',
  disabled,
  loading,
  type = 'button',
  className = '',
  title,
  full,
  ariaLabel,
}: {
  children: ReactNode
  onClick?: () => void
  variant?: ButtonVariant
  size?: 'sm' | 'md' | 'icon'
  disabled?: boolean
  loading?: boolean
  type?: 'button' | 'submit'
  className?: string
  title?: string
  full?: boolean
  ariaLabel?: string
}) {
  const base =
    'relative inline-flex select-none items-center justify-center gap-2 whitespace-nowrap rounded-md ' +
    'font-medium transition-colors duration-150 ' +
    'disabled:pointer-events-none disabled:border-line disabled:bg-raised disabled:text-dim disabled:shadow-none'
  const sizes = {
    sm: 'h-8 max-sm:h-11 px-3 text-[13px]',
    md: 'h-[38px] max-sm:h-11 px-3.5 text-[13.5px]',
    icon: 'h-8 w-8 max-sm:h-11 max-sm:w-11',
  }[size]
  const variants: Record<ButtonVariant, string> = {
    default:
      'border border-line-strong bg-raised text-ink hover:border-line-strong hover:bg-hover',
    primary:
      'border border-transparent bg-accent text-on-accent shadow-[0_1px_2px_rgba(0,0,0,0.25)] hover:bg-accentHi',
    danger:
      'border border-bad/35 bg-bad/5 text-bad hover:border-bad/60 hover:bg-bad/10',
    dangerSolid:
      'border border-transparent bg-bad text-on-accent hover:brightness-95',
    ghost:
      'border border-transparent bg-transparent text-muted hover:bg-hover/80 hover:text-ink',
  }
  return (
    <button
      type={type}
      title={title}
      aria-label={ariaLabel ?? title}
      aria-busy={loading || undefined}
      onClick={onClick}
      disabled={disabled || loading}
      className={`${base} ${sizes} ${variants[variant]} ${full ? 'w-full' : ''} ${className}`}
    >
      {loading && (
        <span className="h-3.5 w-3.5 animate-spin rounded-full border-[1.5px] border-current/25 border-t-current opacity-70" />
      )}
      {children}
    </button>
  )
}

/**
 * Money is stored as integer minor units. Formatting it in one place keeps every screen
 * consistent and avoids the classic `0.1 + 0.2` display bug: cents are only divided at the end.
 */
export function fmtMoney(cents: number, currency: string) {
  const sign = cents < 0 ? '-' : ''
  const abs = Math.abs(Math.round(cents))
  const whole = Math.floor(abs / 100).toLocaleString('en-US')
  const minor = String(abs % 100).padStart(2, '0')
  return `${sign}${currency} ${whole}.${minor}`
}

// ---------------------------------------------------------------- surfaces

export function Card({
  children,
  className = '',
  padded = true,
  interactive,
}: {
  children: ReactNode
  className?: string
  padded?: boolean
  interactive?: boolean
}) {
  return (
    <div
      className={[
        'bubble-card min-w-0 rounded-xl2 border border-line shadow-card',
        padded ? 'p-4 sm:p-5' : '',
        interactive ? 'transition-colors hover:border-line-strong' : '',
        className,
      ].join(' ')}
    >
      {children}
    </div>
  )
}

/** Page header: one shape everywhere, so every screen starts the same way. */
export function PageHeader({
  title,
  subtitle,
  actions,
  badge,
}: {
  title: ReactNode
  subtitle?: ReactNode
  actions?: ReactNode
  badge?: ReactNode
}) {
  return (
    <header className="flex flex-wrap items-start justify-between gap-3">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2.5">
          <h1 className="display-title min-w-0 break-words text-[24px] font-semibold leading-tight tracking-[-0.035em] sm:text-[28px]">
            {title}
          </h1>
          {badge}
        </div>
        {subtitle && (
          <p className="mt-1 max-w-[74ch] text-[13px] leading-relaxed text-muted">{subtitle}</p>
        )}
      </div>
      {actions && <div className="flex min-w-0 max-w-full flex-wrap items-center gap-2">{actions}</div>}
    </header>
  )
}

/** Section heading used inside a page: larger than a card heading, quieter than the page title. */
export function SectionHeader({
  title,
  description,
  actions,
  badge,
  className = '',
}: {
  title: ReactNode
  description?: ReactNode
  actions?: ReactNode
  badge?: ReactNode
  className?: string
}) {
  return (
    <div className={`flex flex-wrap items-start justify-between gap-3 ${className}`}>
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-[17px] font-semibold tracking-[-0.015em] text-ink">{title}</h2>
          {badge}
        </div>
        {description && (
          <p className="mt-1 max-w-[72ch] text-[13px] leading-relaxed text-muted">{description}</p>
        )}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </div>
  )
}

/** Card-level heading. */
export function SectionTitle({
  children,
  hint,
  right,
}: {
  children: ReactNode
  hint?: ReactNode
  right?: ReactNode
}) {
  return (
    <div className="mb-3.5 flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
      <div className="flex flex-wrap items-baseline gap-2">
        <h3 className="text-[15px] font-semibold tracking-[-0.01em] text-ink">{children}</h3>
        {hint && <span className="text-[12.5px] text-dim">{hint}</span>}
      </div>
      {right}
    </div>
  )
}

// ---------------------------------------------------------------- status

export function Badge({
  children,
  tone = 'neutral',
  dot,
  className = '',
}: {
  children: ReactNode
  tone?: 'neutral' | 'ok' | 'warn' | 'bad' | 'accent'
  dot?: boolean
  className?: string
}) {
  const tones = {
    neutral: 'bg-raised text-ink/90',
    ok: 'bg-ok/10 text-ok',
    warn: 'bg-warn/10 text-warn',
    bad: 'bg-bad/10 text-bad',
    accent: 'bg-accent-soft text-accentInk',
  }[tone]
  return (
    <span
      className={`inline-flex items-center gap-1.5 rounded border border-line px-1.5 py-[2px] text-[10.5px] font-semibold uppercase tracking-[0.06em] ${tones} ${className}`}
    >
      {dot && <span className="h-1.5 w-1.5 rounded-full bg-current opacity-80" />}
      {children}
    </span>
  )
}

const STATE_DOT = {
  running: 'bg-ok',
  stopped: 'bg-dim',
  paused: 'bg-warn',
  suspended: 'bg-warn',
  unknown: 'bg-bad',
} as const

export function StateBadge({ state }: { state: string }) {
  const key = (state in STATE_DOT ? state : 'unknown') as keyof typeof STATE_DOT
  const label = key.charAt(0).toUpperCase() + key.slice(1)
  const tone =
    key === 'running'
      ? 'ok'
      : key === 'paused' || key === 'suspended'
        ? 'warn'
        : key === 'unknown'
          ? 'bad'
          : 'neutral'
  return (
    <Badge tone={tone}>
      <span
        className={`h-1.5 w-1.5 rounded-full ${STATE_DOT[key]} ${key === 'running' ? 'pulse-ok' : ''}`}
      />
      {label}
    </Badge>
  )
}

// ---------------------------------------------------------------- data display

export function Skeleton({ className = '' }: { className?: string }) {
  return <div className={`skeleton rounded-lg ${className}`} />
}

/**
 * Tiny inline trend line. Deliberately no axes, labels or tooltip: at 32px tall it is a
 * texture that says "this number has a shape", and the real chart is one click away.
 */
export function Sparkline({
  data,
  tone = 'accent',
  className = '',
}: {
  data: number[]
  tone?: 'accent' | 'ok'
  className?: string
}) {
  const id = useId().replace(/:/g, '')
  if (data.length < 2) return <div className={`h-8 ${className}`} />
  const w = 120
  const h = 32
  const min = Math.min(...data)
  const max = Math.max(...data)
  const span = max - min || 1
  const pts = data.map((v, i) => {
    const x = (i / (data.length - 1)) * w
    const y = h - ((v - min) / span) * (h - 4) - 2
    return `${x.toFixed(1)},${y.toFixed(1)}`
  })
  // CSS variables keep the sparkline correct in both themes.
  const stroke = tone === 'ok' ? 'rgb(var(--c-ok))' : 'rgb(var(--c-accent))'
  return (
    <svg
      viewBox={`0 0 ${w} ${h}`}
      preserveAspectRatio="none"
      className={`h-8 w-full ${className}`}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`sp-${id}`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor={stroke} stopOpacity="0.22" />
          <stop offset="100%" stopColor={stroke} stopOpacity="0" />
        </linearGradient>
      </defs>
      <polygon points={`0,${h} ${pts.join(' ')} ${w},${h}`} fill={`url(#sp-${id})`} />
      <polyline
        points={pts.join(' ')}
        fill="none"
        stroke={stroke}
        strokeWidth="1.5"
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  )
}

export function Stat({
  label,
  value,
  unit,
  sub,
  hint,
  spark,
  tone = 'default',
  icon,
}: {
  label: string
  value: ReactNode
  unit?: string
  sub?: ReactNode
  hint?: string
  spark?: number[]
  tone?: 'default' | 'accent'
  icon?: ReactNode
}) {
  return (
    <Card padded={false} className="group flex min-h-[104px] flex-col p-4">
      <div className="flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-[0.08em] text-dim">
        {icon && <span className="shrink-0 text-dim">{icon}</span>}
        <span className="truncate">{label}</span>
      </div>
      <div className="mt-2 flex flex-wrap items-baseline gap-1.5">
        <span
          className={`tnum text-[24px] font-semibold leading-none tracking-[-0.025em] ${
            tone === 'accent' ? 'text-accent' : 'text-ink'
          }`}
        >
          {value}
        </span>
        {unit && <span className="text-[12px] font-medium text-muted">{unit}</span>}
      </div>
      {spark && spark.length > 1 && (
        <div className="mt-2 -mb-1 opacity-70 transition-opacity group-hover:opacity-100">
          <Sparkline data={spark} />
        </div>
      )}
      {sub && <div className="mt-auto pt-2 text-[12px] leading-snug text-muted">{sub}</div>}
      {hint && <div className="mt-auto pt-1 text-[11.5px] leading-snug text-dim">{hint}</div>}
    </Card>
  )
}
export function Meter({
  value,
  tone = 'neutral',
  height = 'h-1.5',
}: {
  value: number
  tone?: 'neutral' | 'accent' | 'ok' | 'warn' | 'bad'
  height?: string
}) {
  const pct = Math.max(0, Math.min(100, value))
  const colors = {
    neutral: 'bg-dim',
    accent: 'bg-accent',
    ok: 'bg-ok',
    warn: 'bg-warn',
    bad: 'bg-bad',
  }[tone]
  return (
    <div
      className={`w-full overflow-hidden rounded-full bg-raised ${height}`}
      role="progressbar"
      aria-valuenow={Math.round(pct)}
      aria-valuemin={0}
      aria-valuemax={100}
    >
      <motion.div
        className={`h-full rounded-full ${colors}`}
        initial={{ width: 0 }}
        animate={{ width: `${pct}%` }}
        transition={{ duration: 0.6, ease: [0.22, 1, 0.36, 1] }}
      />
    </div>
  )
}

// ---------------------------------------------------------------- forms

export function Field({
  label,
  children,
  hint,
  error,
}: {
  label: string
  children: ReactNode
  hint?: ReactNode
  error?: string
}) {
  return (
    <label className="block">
      <span className="mb-1.5 block text-[13px] font-medium text-ink">{label}</span>
      {children}
      {hint && !error && <span className="mt-1.5 block text-[12px] leading-relaxed text-muted">{hint}</span>}
      {error && <span className="mt-1.5 block text-[12px] text-bad">{error}</span>}
    </label>
  )
}

export const inputClass =
  'h-[40px] w-full rounded-md border border-line-strong bg-raised/70 px-3 text-[13.5px] text-ink ' +
  'placeholder:text-dim transition-[border-color,background-color] hover:border-accent/40 hover:bg-panel ' +
  'focus:border-accent focus:outline-none focus:ring-2 focus:ring-[rgba(126,90,226,0.22)]'

export const selectClass =
  'h-[40px] w-full rounded-md border border-line-strong bg-raised/70 px-2.5 text-[13.5px] text-ink ' +
  'transition-[border-color,background-color] hover:border-accent/40 hover:bg-panel focus:border-accent focus:outline-none ' +
  'focus:ring-2 focus:ring-[rgba(126,90,226,0.22)]'

export function Input({
  mono,
  className = '',
  ...props
}: React.InputHTMLAttributes<HTMLInputElement> & { mono?: boolean }) {
  return <input {...props} className={`${inputClass} ${mono ? 'font-mono' : ''} ${className}`} />
}

// ---------------------------------------------------------------- states

export function EmptyState({
  icon,
  title,
  body,
  action,
}: {
  icon?: ReactNode
  title: string
  body?: string
  action?: ReactNode
}) {
  return (
    <div className="flex flex-col items-center justify-center gap-2.5 px-6 py-8 text-center">
      {icon && (
        <div className="mb-1 grid h-9 w-9 place-items-center rounded-lg bg-raised text-muted">
          {icon}
        </div>
      )}
      <div className="text-[14px] font-medium text-ink">{title}</div>
      {body && <div className="max-w-[46ch] text-[13px] leading-relaxed text-muted">{body}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  )
}

export function ErrorNote({ children }: { children: ReactNode }) {
  if (!children) return null
  return (
    <div
      role="alert"
      className="flex items-start gap-2.5 rounded-lg border border-bad/30 bg-bad/5 px-3 py-2.5 text-[13px] leading-relaxed text-bad"
    >
      <AlertTriangle size={14} className="mt-[2px] shrink-0 text-bad" />
      <div>{children}</div>
    </div>
  )
}

// ---------------------------------------------------------------- tabs

export function Tabs<T extends string>({
  tabs,
  active,
  onChange,
}: {
  tabs: Array<{ id: T; label: string; count?: number }>
  active: T
  onChange: (id: T) => void
}) {
  return (
    <div
      role="tablist"
      className="flex max-w-full gap-0.5 overflow-x-auto border-b border-line scroll-thin"
    >
      {tabs.map((t, i) => {
        const on = active === t.id
        return (
          <button
            key={t.id}
            role="tab"
            type="button"
            tabIndex={on ? 0 : -1}
            aria-selected={on}
            onKeyDown={e => {
              const next = { ArrowRight: (i + 1) % tabs.length, ArrowLeft: (i + tabs.length - 1) % tabs.length,
                Home: 0, End: tabs.length - 1 }[e.key]
              if (next === undefined) return
              e.preventDefault()
              const button = e.currentTarget.parentElement?.children[next] as HTMLButtonElement | undefined
              button?.focus()
              onChange(tabs[next].id)
            }}
            onClick={() => onChange(t.id)}
            className={`relative shrink-0 px-3 py-2.5 text-[13.5px] font-medium transition-colors ${
              on ? 'text-ink' : 'text-muted hover:text-ink'
            }`}
          >
            <span className="flex items-center gap-1.5">
              {t.label}
              {typeof t.count === 'number' && (
                <span
                  className={`tnum rounded px-1.5 py-px text-[11px] ${
                    on ? 'bg-accent-soft text-accentInk' : 'bg-raised text-muted'
                  }`}
                >
                  {t.count}
                </span>
              )}
            </span>
            {on && (
              <motion.span
                layoutId="tab-underline"
                className="absolute inset-x-2.5 -bottom-px h-[2px] rounded-full bg-accent"
                transition={{ type: 'spring', stiffness: 480, damping: 36 }}
              />
            )}
          </button>
        )
      })}
    </div>
  )
}

// ---------------------------------------------------------------- overlay

export function useDialogFocus<T extends HTMLElement>(open: boolean, close: () => void) {
  const ref = useRef<T>(null)
  const latest = useRef(close)
  latest.current = close
  useEffect(() => {
    const node = ref.current
    if (!open || !node) return
    const trigger = document.activeElement as HTMLElement | null
    const previous = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    const controls = () => Array.from(node.querySelectorAll<HTMLElement>(
      'button:not(:disabled),a[href],input:not(:disabled),select:not(:disabled),textarea:not(:disabled),[tabindex="0"]',
    )).filter(el => el.tabIndex >= 0 && el.getClientRects().length)
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || !node.contains(document.activeElement)) return
      if (e.key === 'Escape') { e.preventDefault(); latest.current(); return }
      if (e.key !== 'Tab') return
      const targets = controls()
      const first = targets[0] ?? node
      const last = targets[targets.length - 1] ?? node
      if (document.activeElement === node || document.activeElement === (e.shiftKey ? first : last)) {
        e.preventDefault()
        ;(e.shiftKey ? last : first).focus()
      }
    }
    if (!node.contains(trigger)) (controls()[0] ?? node).focus({ preventScroll: true })
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('keydown', onKey)
      document.body.style.overflow = previous
      if (trigger?.isConnected) trigger.focus({ preventScroll: true })
    }
  }, [open])
  return ref
}

export function Modal({
  open,
  onClose,
  title,
  children,
  footer,
  width = 'max-w-md',
}: {
  open: boolean
  onClose: () => void
  title: string
  children: ReactNode
  footer?: ReactNode
  width?: string
}) {
  const dialog = useDialogFocus<HTMLDivElement>(open, onClose)

  if (typeof document === 'undefined') return null

  // Portalled to <body>: page wrappers animate with transforms, and a `fixed` child of a
  // transformed ancestor is positioned against that ancestor — the cause of dialogs drifting
  // off-screen on phones. Mobile = bottom sheet with a pinned action row inside the safe area;
  // sm and up = centred dialog.
  return createPortal(
    <AnimatePresence>
      {open && (
        <motion.div
          className="fixed inset-0 z-[60] flex items-end justify-center sm:items-center sm:p-4"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.14 }}
        >
          <div className="absolute inset-0 bg-black/55 backdrop-blur-[2px]" onClick={onClose} />
          <motion.div
            role="dialog"
            ref={dialog}
            tabIndex={-1}
            aria-modal="true"
            aria-label={title}
            className={`elevated relative flex max-h-[92dvh] w-full flex-col rounded-t-2xl sm:max-h-[min(86dvh,760px)] sm:rounded-xl3 ${width}`}
            initial={{ opacity: 0, y: 16, scale: 0.99 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 10, scale: 0.995 }}
            transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}
          >
            <div className="flex shrink-0 items-start justify-between gap-4 px-5 pt-4">
              <h3 className="text-[17px] font-semibold tracking-[-0.015em] text-ink">{title}</h3>
              <button
                onClick={onClose}
                aria-label="Close"
                className="-mr-1 grid h-9 w-9 shrink-0 place-items-center rounded-md text-muted transition-colors hover:bg-hover hover:text-ink"
              >
                <X size={16} />
              </button>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-3 text-[13px] leading-relaxed text-muted scroll-thin">
              {children}
            </div>
            {footer && (
              <div className="shrink-0 border-t border-line px-5 py-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:pb-3">
                <div className="flex flex-wrap justify-end gap-2">{footer}</div>
              </div>
            )}
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>,
    document.body,
  )
}

/**
 * Floating progress bar for long-running work (reinstall, clone, backup). Always visible and
 * anchored inside the safe area, so the customer sees progress without hunting for it.
 */
export function FloatingProgress({
  open,
  title,
  detail,
  percent,
  state,
  onDismiss,
}: {
  open: boolean
  title: string
  detail?: string | null
  percent: number
  state: 'running' | 'ok' | 'error'
  onDismiss?: () => void
}) {
  if (typeof document === 'undefined' || !open) return null
  const clamped = Math.max(0, Math.min(100, Math.round(percent)))
  const tone =
    state === 'ok' ? 'bg-ok' : state === 'error' ? 'bg-bad' : 'bg-accent'

  return createPortal(
    <div className="pointer-events-none fixed inset-x-0 bottom-0 z-[55] flex justify-center px-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:pb-4">
      <div className="pointer-events-auto w-full max-w-[420px] rounded-xl border border-line-strong bg-panel p-3 shadow-overlay">
        <div className="flex items-start gap-2">
          <span
            className={`mt-1 h-2 w-2 shrink-0 rounded-full ${
              state === 'running' ? 'animate-pulse bg-accent' : state === 'ok' ? 'bg-ok' : 'bg-bad'
            }`}
          />
          <div className="min-w-0 flex-1">
            <div className="flex items-baseline justify-between gap-2">
              <p className="truncate text-[12.5px] font-medium text-ink">{title}</p>
              <span className="tnum shrink-0 text-[11.5px] text-muted">
                {state === 'running' ? `${clamped}%` : state === 'ok' ? 'done' : 'failed'}
              </span>
            </div>
            {detail && (
              <p className="mt-0.5 line-clamp-2 text-[11.5px] leading-snug text-dim">{detail}</p>
            )}
            <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-raised">
              <div
                className={`h-full rounded-full transition-[width] duration-500 ${tone}`}
                style={{ width: `${state === 'running' ? Math.max(clamped, 6) : 100}%` }}
              />
            </div>
          </div>
          {onDismiss && state !== 'running' && (
            <button
              type="button"
              onClick={onDismiss}
              aria-label="Dismiss progress"
              className="grid h-7 w-7 shrink-0 place-items-center rounded-md text-muted transition-colors hover:bg-hover hover:text-ink"
            >
              <X size={14} />
            </button>
          )}
        </div>
      </div>
    </div>,
    document.body,
  )
}

/** Confirmation dialog for destructive actions. The final button is red by default. */
export function ConfirmDialog({
  open,
  onClose,
  onConfirm,
  title,
  body,
  confirmLabel = 'Confirm',
  loading,
  danger = true,
}: {
  open: boolean
  onClose: () => void
  onConfirm: () => void
  title: string
  body: ReactNode
  confirmLabel?: string
  loading?: boolean
  danger?: boolean
}) {
  // Buttons live in the modal footer so they stay pinned on a phone instead of scrolling away.
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={title}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant={danger ? 'dangerSolid' : 'primary'} loading={loading} onClick={onConfirm}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <div className="space-y-4">{body}</div>
    </Modal>
  )
}

export function Rows({
  items,
}: {
  items: Array<{ label: string; value: ReactNode; mono?: boolean }>
}) {
  return (
    <dl className="divide-y divide-line">
      {items.map((i) => (
        <div
          key={i.label}
          className="flex flex-wrap items-baseline justify-between gap-x-6 gap-y-0.5 py-2.5 sm:flex-nowrap"
        >
          <dt className="shrink-0 text-[12.5px] text-muted">{i.label}</dt>
          <dd
            className={`min-w-0 break-words text-right text-[13px] text-ink sm:max-w-[70%] sm:truncate ${
              i.mono ? 'tnum font-mono text-[12.5px]' : ''
            }`}
          >
            {i.value}
          </dd>
        </div>
      ))}
    </dl>
  )
}

// ---------------------------------------------------------------- toasts

export type ToastTone = 'info' | 'ok' | 'bad'
export type ToastItem = { id: number; message: string; tone: ToastTone }

let pushToast: ((m: string, tone?: ToastTone) => void) | null = null

/** Callable from anywhere (including non-React async callbacks). */
export function toast(message: string, tone: ToastTone = 'info') {
  pushToast?.(message, tone)
}

export function ToastHost() {
  const [items, setItems] = useState<ToastItem[]>([])

  useEffect(() => {
    pushToast = (message: string, tone: ToastTone = 'info') => {
      const id = Date.now() + Math.random()
      setItems((prev) => [...prev.slice(-3), { id, message, tone }])
      window.setTimeout(() => {
        setItems((prev) => prev.filter((i) => i.id !== id))
      }, 5200)
    }
    return () => {
      pushToast = null
    }
  }, [])

  return (
    <div role="status" aria-live="polite" className="safe-bottom pointer-events-none fixed bottom-4 right-4 z-[60] flex w-[min(calc(100vw-2rem),380px)] flex-col gap-2">
      <AnimatePresence>
        {items.map((i) => (
          <motion.div
            key={i.id}
            layout
            initial={{ opacity: 0, y: 8, scale: 0.99 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, x: 12 }}
            transition={{ duration: 0.18 }}
            className="elevated pointer-events-auto flex items-start gap-2.5 rounded-lg px-3 py-2.5 text-[13px] text-ink"
          >
            {i.tone === 'ok' ? (
              <CheckCircle2 size={15} className="mt-px shrink-0 text-ok" />
            ) : i.tone === 'bad' ? (
              <AlertTriangle size={15} className="mt-px shrink-0 text-bad" />
            ) : (
              <Info size={15} className="mt-px shrink-0 text-muted" />
            )}
            <span className="leading-snug">{i.message}</span>
          </motion.div>
        ))}
      </AnimatePresence>
    </div>
  )
}
