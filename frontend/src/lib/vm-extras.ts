// Proxmox reports a handful of short guest-type codes; show them as something a customer reads.
const GUEST_TYPES: Record<string, string> = {
  l24: 'Linux (legacy)',
  l26: 'Linux',
  win11: 'Windows 11',
  win10: 'Windows 10',
  win8: 'Windows 8.x',
  win7: 'Windows 7',
  win2008: 'Windows Server 2008',
  win2008r2: 'Windows Server 2008 R2',
  win2012: 'Windows Server 2012',
  win2012r2: 'Windows Server 2012 R2',
  win2016: 'Windows Server 2016',
  win2019: 'Windows Server 2019',
  win2022: 'Windows Server 2022',
  solaris: 'Solaris',
  other: 'Other',
}

export function osLabel(ostemplate: string | null): string {
  if (!ostemplate) return 'Unknown OS'
  const file = ostemplate.split('/').pop() ?? ostemplate
  if (GUEST_TYPES[file.toLowerCase()]) return GUEST_TYPES[file.toLowerCase()]
  return file
    .replace(/\.(tar\.(gz|xz|zst)|img|iso|qcow2)$/i, '')
    .replace(/[_-]+/g, ' ')
    .trim()
}

export function uptimeLabel(secs: number | null): string {
  if (!secs || secs <= 0) return '—'
  const d = Math.floor(secs / 86400)
  const h = Math.floor((secs % 86400) / 3600)
  const m = Math.floor((secs % 3600) / 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  return `${m}m`
}
