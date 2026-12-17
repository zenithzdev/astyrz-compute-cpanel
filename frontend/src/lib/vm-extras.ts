import { useEffect, useState } from 'react'
import { api, type Vm } from './api'

export type VmExtra = {
  ip: string | null
  ipFamily: number | null
  uptimeSecs: number | null
  liveState: string | null
}

type GuestAddress = { address: string; family: number }
type DetailResponse = {
  live: { state?: string; uptime_secs: number | null } | null
  network: Array<{ address: string; family: number; is_primary: boolean }>
  /** Interfaces the QEMU guest agent reports from the node: real observations, labelled as such. */
  guest_network?: Array<{ name: string; addresses: GuestAddress[] }> | null
}

/** Panel inventory first, then what the guest itself reports — never fabricated. */
export function pickPrimaryIp(d: DetailResponse): GuestAddress | null {
  const allocated =
    d.network.find((n) => n.is_primary && n.family === 4) ??
    d.network.find((n) => n.family === 4) ??
    d.network[0]
  if (allocated) return { address: allocated.address, family: allocated.family }
  const guest = (d.guest_network ?? []).flatMap((i) => i.addresses)
  return (
    guest.find((a) => a.family === 4 && isPublicV4(a.address)) ??
    guest.find((a) => a.family === 4) ??
    guest.find((a) => a.family === 6 && !isPrivateV6(a.address)) ??
    guest[0] ??
    null
  )
}

/** RFC 1918 / CGNAT ranges: a customer card wants the reachable address, not a Docker bridge. */
function isPublicV4(addr: string): boolean {
  const o = addr.split('.').map(Number)
  if (o.length !== 4 || o.some((n) => Number.isNaN(n))) return false
  if (o[0] === 10 || o[0] === 127 || o[0] === 0) return false
  if (o[0] === 172 && o[1] >= 16 && o[1] <= 31) return false
  if (o[0] === 192 && o[1] === 168) return false
  if (o[0] === 100 && o[1] >= 64 && o[1] <= 127) return false
  if (o[0] === 169 && o[1] === 254) return false
  return true
}

function isPrivateV6(addr: string): boolean {
  const a = addr.toLowerCase()
  return a.startsWith('fe80:') || a.startsWith('fc') || a.startsWith('fd') || a === '::1'
}

/**
 * IP addresses and uptime are not part of the list contract: they live on the detail
 * endpoint. Cards need both to be useful, so they are loaded once per visible VM and
 * never fabricated when the request fails.
 */
export function useVmExtras(vms: Vm[] | null, limit = 24, refreshKey: number | string = 0) {
  const [extras, setExtras] = useState<Record<string, VmExtra>>({})
  const ids = (vms ?? [])
    .slice(0, limit)
    .map((v) => v.id)
    .join(',')

  useEffect(() => {
    if (!ids) {
      setExtras({})
      return
    }
    let alive = true
    const list = ids.split(',')
    Promise.allSettled(
      list.map(async (id) => {
        const d = await api.get<DetailResponse>(`/vms/${id}`)
        const primary = pickPrimaryIp(d)
        return [
          id,
          {
            ip: primary?.address ?? null,
            ipFamily: primary?.family ?? null,
            uptimeSecs: d.live?.uptime_secs ?? null,
            liveState: d.live?.state ?? null,
          } satisfies VmExtra,
        ] as const
      }),
    ).then((results) => {
      if (!alive) return
      const next: Record<string, VmExtra> = {}
      for (const r of results) {
        if (r.status === 'fulfilled') next[r.value[0]] = r.value[1]
      }
      setExtras(next)
    })
    return () => {
      alive = false
    }
  }, [ids, refreshKey])

  return extras
}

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
