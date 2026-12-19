// Screenshot + sanity sweep of the redesigned panel with a stubbed API.
// Usage: npx vite preview --port 4173  then  node tests/redesign.cjs
const { chromium } = require('playwright')
const BASE = process.env.BASE || 'http://localhost:4173'

const now = new Date().toISOString()
const me = {
  user: { id: '1', email: 'demo1@example.com', role: 'admin', status: 'active', display_name: 'Demo Admin', company: 'Example Hosting', plan_id: 'p1', totp_enabled: true, email_verified: true, last_login_at: now, created_at: now },
  permissions: ['*'],
  plan: { id: 'p1', slug: 'growth', name: 'Growth', cpu_cores: 16, ram_mib: 32768, disk_gib: 400, bandwidth_mbps: 1000, ipv4_count: 4, ipv6_count: 1, max_vms: 12, snapshot_limit: 10, backup_limit: 10, price_cents: 4900, currency: 'EUR', is_active: true },
  csrf_token: 't',
}
const vm = (i, name) => ({ id: '11111111-2222-3333-4444-55555555555' + i, vmid: 100 + i, name, hostname: name, node: i % 2 ? 'node-b' : 'node-a', state: i === 2 ? 'stopped' : 'running', vcpus: 4, memory_mib: 8192, disk_gib: 80, ostemplate: 'debian-12-bookworm-cloud', created_at: now, owner_email: 'demo2@example.com' })
const vms = [vm(1, 'edge-berlin-01'), vm(2, 'web-fra-02'), vm(3, 'db-ams-01'), vm(4, 'staging-ams-01')]
const detail = (v) => ({
  vm: v,
  live: { state: v.state, uptime_secs: 36000, mem_bytes: 4e9, max_mem_bytes: 8e9, cpu_fraction: 0.22, cpus: 4 },
  allocation: { vcpus: v.vcpus, memory_mib: v.memory_mib, disk_gib: v.disk_gib },
  owner_email: 'demo3@example.com',
  config: { name: v.name, cores: 4, sockets: 1, total_vcpus: 4, memory_mib: 8192, ostype: 'l26', machine: 'q35', bios: 'ovmf' },
  network: [{ id: 'n1', address: '10.0.0.5', prefix_len: 24, family: 4, is_primary: true, gateway: '10.0.0.1', rdns: null }],
  operations: [],
  expires_at: '2027-03-01T00:00:00Z',
  plan_name: 'Growth',
  billing_state: 'active',
})
const dash = {
  counts: { total: 4, running: 3, stopped: 1, paused: 0 },
  allocated: { vcpus: 16, memory_mib: 32768, disk_gib: 320 },
  live: { cpu_fraction: 0.28, mem_used_bytes: 1.2e10, mem_total_bytes: 3.4e10 },
  nodes: [
    { id: 'n1', name: 'node-a', status: 'online', cores: 64, cpu_fraction: 0.34, mem_used_bytes: 8.2e10, mem_total_bytes: 2.7e11, disk_used_bytes: 3.1e12, disk_total_bytes: 7.7e12 },
    { id: 'n2', name: 'node-b', status: 'online', cores: 64, cpu_fraction: 0.21, mem_used_bytes: 6.1e10, mem_total_bytes: 2.7e11, disk_used_bytes: 2.2e12, disk_total_bytes: 7.7e12 },
  ],
  recent_activity: [
    { id: 'o1', kind: 'vm.start', state: 'succeeded', error_message: null, pve_upid: null, created_at: now, finished_at: now },
    { id: 'o2', kind: 'vm.snapshot', state: 'running', error_message: null, pve_upid: null, created_at: now, finished_at: null },
  ],
  announcements: [{ id: 'a1', title: 'Scheduled maintenance', body: 'node-b network upgrade on Sunday 02:00 UTC.', level: 'warning', published_at: now }],
  account: { email: me.user.email, display_name: me.user.display_name, created_at: now, last_login_at: now, email_verified: true, totp_enabled: true },
  usage: { vms: 4, cores: 16, ram_mib: 32768, disk_gib: 320, snapshots: 3, backups: 2, ipv4: 4, ipv6: 4 },
  limits: { max_vms: 12, max_cores: 16, max_ram_mib: 32768, max_disk_gib: 400, max_snapshots: 10, max_backups: 10, ipv4_count: 4, ipv6_count: 1, bandwidth_mbps: 1000 },
}
const invoices = [{ id: 'i1', number: 'AST-2026-00001', status: 'paid', currency: 'EUR', subtotal_cents: 4900, tax_rate_bp: 1900, tax_cents: 931, total_cents: 5831, amount_paid_cents: 5831, issued_at: now, due_at: now, paid_at: now, notes: null }]
const ticket = { id: 't1', subject: 'Firewall rule not applied', status: 'open', priority: 'normal', department: 'technical', created_at: now, updated_at: now, server_name: 'edge-berlin-01' }
const customer = { id: 'c1', email: 'demo4@example.com', role: 'customer', status: 'active', display_name: 'Demo Customer', plan_id: 'p1', totp_enabled: false, email_verified: true, last_login_at: now, created_at: now }

const routes = {
  '/api/v1/me': me,
  '/api/v1/dashboard': dash,
  '/api/v1/vms': { vms, total: vms.length, limit: 100, offset: 0 },
  '/api/v1/notifications': { notifications: [] },
  '/api/v1/operations': { operations: dash.recent_activity },
  '/api/v1/billing/summary': { summary: { open_invoices: 0, open_cents: 0, paid_cents: 5831, overdue_invoices: 0, overdue_cents: 0, currency: 'EUR' }, open_invoices: [], payments: [] },
  '/api/v1/billing/invoices': { invoices, total: 1 },
  '/api/v1/billing/payments': { payments: [] },
  '/api/v1/billing/requests': { requests: [] },
  '/api/v1/tickets': { tickets: [ticket] },
  '/api/v1/me/sessions': { sessions: [] },
  '/api/v1/me/logins': { logins: [] },
  '/api/v1/me/tokens': { tokens: [] },
  '/api/v1/me/ssh-keys': { keys: [] },
  '/api/v1/admin/overview': {
    nodes: [], capacity: { cores: 128, mem_bytes: 5.4e11, mem_used_bytes: 1.4e11, disk_bytes: 1.5e13, disk_used_bytes: 5.3e12 },
    vms: { total: 24, running: 18, unassigned: 2, allocated_cores: 96, allocated_mem_mib: 196608, allocated_disk_gib: 3200 },
    customers: 12,
  },
  '/api/v1/admin/customers': { customers: [customer, { ...customer, id: 'c2', email: 'demo5@example.com', role: 'admin', display_name: 'Ops Admin' }] },
  '/api/v1/admin/plans': { plans: [me.plan] },
  '/api/v1/admin/nodes': { nodes: [{ id: 'n1', name: 'node-a', api_url: 'https://10.0.0.2:8006', status: 'online', enabled: true, tls_verify: true, pve_version: '8.2.4', last_seen_at: now, cpu_cores: 64, memory_bytes: 2.7e11 }] },
  '/api/v1/admin/vms': { vms },
  '/api/v1/admin/audit': { audit: [{ id: 1, actor_role: 'admin', action: 'customer.update', target_type: 'customer', target_id: 'c1', created_at: now, ip: '10.0.0.9' }] },
  '/api/v1/admin/discovery': { guests: [] },
  '/api/v1/admin/ipam/pools': { pools: [] },
  '/api/v1/admin/jobs': { jobs: [], schedules: [], summary: { stale: 0, queued: 0, running: 0, failed: 0, succeeded: 0 } },
  '/api/v1/admin/tickets': { tickets: [ticket] },
  '/api/v1/admin/billing/revenue': { revenue_cents: 120000, invoice_count: 12, paid_count: 10, currency: 'EUR' },
  '/api/v1/admin/invoices': { invoices, total: 1 },
  '/api/v1/admin/service-requests': { requests: [] },
  '/api/v1/templates': { templates: [{ id: 'tpl1', slug: 'debian-12', name: 'Debian 12', family: 'debian', pve_vmid: null, requires_cloudinit: true, min_disk_gib: 10, is_active: true, sort_order: 1, notes: null }] },
}

const extra = {
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/credentials': { credential: { username: 'root', known: true, source: 'generated', updated_at: now }, guest_agent: { reachable: true, error: null } },
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/os-hostname': { current: { hostname: 'vps01.astyrz.com' }, display_name: 'vps01' },
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/dns': { dns: null },
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/metrics?timeframe=hour': { points: [] },
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/operations': { operations: [] },
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/firewall/options': { options: [] },
  '/api/v1/vms/11111111-2222-3333-4444-555555555551/firewall/rules': { rules: [] },
}

const pageErrors = []
const stub = (route) => {
  const url = new URL(route.request().url())
  const path = url.pathname
  if (extra[url.pathname + url.search]) {
    return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(extra[url.pathname + url.search]) })
  }
  if (routes[path]) {
    return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(routes[path]) })
  }
  if (path.endsWith('/isos')) {
    return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ allowed: [], mounted: null }) })
  }
  if (path.startsWith('/api/v1/admin/jobs')) {
    return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ jobs: [], schedules: [], summary: { stale: 0, queued: 0, running: 0, failed: 0 } }) })
  }
  if (/^\/api\/v1\/vms\/[0-9a-f-]{36}$/.test(path)) {
    const id = path.split('/').pop()
    return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(detail(vms.find((v) => v.id === id) ?? vms[0])) })
  }
  return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ notifications: [], addresses: [], rules: [], keys: [], backups: [], snapshots: [] }) })
}

const PATHS = [
  ['dashboard', '/'],
  ['vps', '/servers'],
  ['vps-detail', '/servers/' + vms[0].id],
  ['vps-console', '/servers/' + vms[0].id + '/console'],
  ['vps-reinstall', '/servers/' + vms[0].id + '/reinstall'],
  ['vps-credentials', '/servers/' + vms[0].id + '/credentials'],
  ['vps-firewall', '/servers/' + vms[0].id + '/firewall'],
  ['billing', '/billing'],
  ['support', '/support'],
  ['activity', '/activity'],
  ['account', '/account'],
  ['admin', '/admin'],
]

// Every remaining section, captured at desktop dark only: this is the "every page" sweep.
const EXTRA = [
  ['vps-power', '/servers/' + vms[0].id + '/power'],
  ['vps-backups', '/servers/' + vms[0].id + '/backups'],
  ['vps-snapshots', '/servers/' + vms[0].id + '/snapshots'],
  ['vps-monitoring', '/servers/' + vms[0].id + '/monitoring'],
  ['vps-settings', '/servers/' + vms[0].id + '/settings'],
  ['vps-hostname', '/servers/' + vms[0].id + '/hostname'],
  ['vps-ssh-keys', '/servers/' + vms[0].id + '/ssh-keys'],
  ['vps-iso', '/servers/' + vms[0].id + '/iso'],
  ['vps-hardware', '/servers/' + vms[0].id + '/hardware'],
]

;(async () => {
  const browser = await chromium.launch()
  for (const [theme, width] of [['dark', 1440], ['dark', 390]]) {
    const ctx = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: theme })
    const page = await ctx.newPage()
    page.on('pageerror', (e) => pageErrors.push(`[${width}] ${String(e)}`))
    page.on('console', (m) => m.type() === 'error' && pageErrors.push(`[${width}] console: ${m.text()}`))
    await page.route('**/api/v1/**', stub)
    

    for (const [name, path] of PATHS) {
      await page.goto(BASE + path, { waitUntil: 'networkidle' })
      await page.waitForTimeout(450)
      const m = await page.evaluate(() => ({
        overflow: document.documentElement.scrollWidth - window.innerWidth,
        h1: document.querySelector('h1')?.textContent ?? '',
        cards: document.querySelectorAll('.rounded-md.border').length,
      }))
      if (m.overflow > 0) console.log(`OVERFLOW ${width}px ${path} +${m.overflow}`)
      await page.screenshot({ path: `screenshots/restore/${theme}-${width}-${name}.png` })
      console.log(`${theme} ${String(width).padEnd(4)} ${name.padEnd(18)} h1="${m.h1.slice(0, 28)}"`)
    }
    await ctx.close()
  }
  // extended sweep
  {
    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, colorScheme: 'dark' })
    const page = await ctx.newPage()
    let currentPage = ''
    page.on('pageerror', (e) => pageErrors.push(`[extra ${currentPage}] ${String(e)}`))
    page.on('console', (m) => m.type() === 'error' && pageErrors.push(`[extra] console: ${m.text()}`))
    await page.route('**/api/v1/**', stub)
    
    for (const [name, path] of EXTRA) {
      currentPage = name
      await page.goto(BASE + path, { waitUntil: 'networkidle' })
      await page.waitForTimeout(350)
      const ov = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
      if (ov > 0) console.log(`OVERFLOW extra ${path} +${ov}`)
      await page.screenshot({ path: `screenshots/restore/extra-${name}.png` })
      console.log(`extra ${name}`)
    }
    await ctx.close()
  }

  console.log('\nerrors:', pageErrors.length ? [...new Set(pageErrors)].slice(0, 10) : 'none')
  await browser.close()
})()
