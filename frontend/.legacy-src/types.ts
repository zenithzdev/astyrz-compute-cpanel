export type Role = 'admin' | 'customer'

export interface User {
  name: string
  email: string
  root_admin: boolean
  uuid: string
}

export interface Address {
  address: string
  cidr: number
  gateway: string
  mac_address: string
  type: string
}

export interface RawServer {
  id: string
  name: string
  hostname: string | null
  status: string | null
  vmid: number
  node_id: number
  usages?: { bandwidth?: number | null }
  limits: {
    cpu: number
    memory: number
    disk: number
    snapshots?: number | null
    backups?: number | null
    bandwidth?: number | null
    addresses?: { ipv4?: Address[]; ipv6?: Address[] }
    mac_address?: string
  }
  user_id?: number
  owner?: { id: number; name: string; email: string }
  internal_id?: number
}

export interface Server {
  id: string
  name: string
  hostname: string
  cpu: number
  memory: number
  disk: number
  ip: string | null
  gateway: string | null
  mac: string | null
  addresses: Address[]
  vmid: number
  nodeId: number
  bandwidthUsed: number
  bandwidthLimit: number | null
  ownerId?: number
  transient: string | null
  state: string
  stateKnown: boolean
  cpuUsed: number | null
  memoryUsed: number | null
  uptime: number | null
}

export interface ServerState {
  state: string
  cpu_used: number
  memory_total: number
  memory_used: number
  uptime: number
}

export interface Backup {
  id: string
  uuid: string
  name: string
  bytes: number
  created_at: string
  is_successful: boolean
  is_locked: boolean
}

export interface ApiList<T> {
  data: T[]
  meta?: { pagination?: { total: number; current_page: number; total_pages: number; per_page: number } }
}

export interface ApiItem<T> {
  data: T
}

export interface AdminOverview {
  generated_at: string
  summary: { servers: number; nodes: number; users: number; locations: number; failed_servers: number }
  servers: { total: number; ready: number; installing: number; suspended: number; restoring: number; deleting: number; failed: number; statuses: Record<string, number> }
  capacity: {
    memory: { allocated: number; total: number; percent: number }
    disk: { allocated: number; total: number; percent: number }
  }
  addresses: { pools: number; total: number; assigned: number; available: number; percent: number }
  backups: { total: number; successful: number; pending: number; failed: number }
  isos: { total: number; successful: number; pending: number }
  attention: { failed_servers: unknown[]; failed_backups: unknown[] }
  nodes: Array<{
    id: number
    name: string
    cluster: string
    fqdn: string
    servers: number
    memory: { allocated: number; total: number; percent: number }
    disk: { allocated: number; total: number; percent: number }
  }>
}

export interface AdminUser {
  id: number
  name: string
  email: string
  email_verified_at: string | null
  root_admin: boolean
  servers_count: number
  created_at?: string
}

export interface AdminNode {
  id: number
  location_id: number
  name: string
  cluster: string
  verify_tls: boolean
  fqdn: string
  port: number
  memory: number
  memory_allocated: number
  disk: number
  disk_allocated: number
  vm_storage: string
  backup_storage: string
  iso_storage: string
  network: string
  servers_count: number
}

export interface AddressPool {
  id: number
  name: string
  nodes_count: number
  addresses_count: number
}

export interface PoolAddress {
  id: number
  address: string
  cidr: number
  gateway: string
  mac_address: string
  type: string
  server_id: number | null
}

export interface Location {
  id: number
  short_code: string
  description: string
  nodes_count: number
  servers_count: number
}

export interface BootDevice {
  interface: string
  is_primary_disk: boolean
  is_media: boolean
  media_name: string | null
  size: number
  media_file: string | null
}

export interface TemplateGroup {
  uuid: string
  name: string
  templates: Array<{ uuid: string; name: string }>
}

export interface ConsoleCredentials {
  kind: 'pve' | 'coterm'
  ticket?: string
  node?: string
  vmid?: number
  fqdn?: string
  port?: number
  token?: string
  tls?: boolean
}
