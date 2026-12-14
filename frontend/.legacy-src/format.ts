export function bytes(n: number | null | undefined, digits = 1): string {
  if (n === null || n === undefined || Number.isNaN(n)) return '—'
  if (n === 0) return '0 B'
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']
  let value = n
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  return `${value.toFixed(unit === 0 ? 0 : digits)} ${units[unit]}`
}

export function gib(n: number | null | undefined): string {
  if (n === null || n === undefined) return '—'
  return `${(n / 1024 ** 3).toFixed(n % 1024 ** 3 === 0 ? 0 : 1)} GiB`
}

export function percent(used: number, total: number): number {
  if (!total || total <= 0) return 0
  return Math.max(0, Math.min(100, Math.round((used / total) * 100)))
}

export function uptime(seconds: number | null | undefined): string {
  if (!seconds || seconds < 0) return '—'
  const d = Math.floor(seconds / 86400)
  const h = Math.floor((seconds % 86400) / 3600)
  const m = Math.floor((seconds % 3600) / 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  return `${m}m`
}

export function date(value: string | null | undefined): string {
  if (!value) return '—'
  const d = new Date(value)
  if (Number.isNaN(d.getTime())) return '—'
  return d.toLocaleString(undefined, { year: 'numeric', month: 'short', day: '2-digit', hour: '2-digit', minute: '2-digit' })
}

export function relative(value: string | null | undefined): string {
  if (!value) return '—'
  const d = new Date(value).getTime()
  if (Number.isNaN(d)) return '—'
  const diff = Math.round((Date.now() - d) / 1000)
  if (diff < 60) return 'just now'
  if (diff < 3600) return `${Math.floor(diff / 60)}m ago`
  if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`
  return `${Math.floor(diff / 86400)}d ago`
}

export const STATE_LABEL: Record<string, string> = {
  running: 'Running',
  stopped: 'Stopped',
  suspended: 'Suspended',
  installing: 'Installing',
  restoring: 'Restoring',
  deleting: 'Deleting',
  unknown: 'Unknown',
}

export function stateTone(state: string): 'ok' | 'warn' | 'err' | 'muted' {
  if (state === 'running') return 'ok'
  if (state === 'stopped' || state === 'unknown') return 'muted'
  if (state === 'suspended' || state === 'installing' || state === 'restoring') return 'warn'
  if (state === 'deleting' || state === 'failed' || state === 'install_failed' || state === 'deletion_failed') return 'err'
  return 'muted'
}

export function stateLabel(state: string): string {
  return STATE_LABEL[state] ?? state.replace(/_/g, ' ')
}
