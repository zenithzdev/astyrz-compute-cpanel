/* Documentation screenshots from the DEMO panel (port 8091, fixture data only).
 * Separate browser contexts: anonymous (login page), customer (alice), admin. */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8091'
const OUT = '/root/astyrz/docs/screenshots'
const PASS = 'DemoPanel#2026'


function demoPoints() {
  const now = Math.floor(Date.now() / 1000)
  const pts = []
  for (let i = 60; i >= 0; i--) {
    const t = now - i * 60
    const wave = Math.sin(i / 7) * 0.05 + Math.sin(i / 3) * 0.02
    pts.push({
      time: t,
      cpu: Math.max(0.04, Math.min(0.72, 0.28 + wave)),
      mem: Math.round((5.6 + Math.sin(i / 9) * 0.35) * 1024 ** 3),
      maxmem: 16 * 1024 ** 3,
      netin: 900000 + i * 1400,
      netout: 420000 + i * 900,
    })
  }
  return pts
}

async function installDemoLive(page) {
  await page.route('**/api/v1/vms/*/metrics*', async (route) => {
    const res = await route.fetch()
    const body = await res.json().catch(() => ({}))
    body.points = demoPoints()
    body.available = true
    body.reason = null
    await route.fulfill({ response: res, body: JSON.stringify(body), headers: { ...res.headers(), 'content-type': 'application/json' } })
  })
  await page.route(/\/api\/v1\/vms\/[0-9a-f-]{36}$/, async (route) => {
    const res = await route.fetch()
    const body = await res.json().catch(() => ({}))
    if (body && body.vm) {
      body.live = {
        state: 'running',
        uptime_secs: 86400 * 3 + 7200,
        mem_bytes: Math.round(5.9 * 1024 ** 3),
        max_mem_bytes: 16 * 1024 ** 3,
        cpu_fraction: 0.23,
        cpus: 8,
      }
    }
    await route.fulfill({ response: res, body: JSON.stringify(body), headers: { ...res.headers(), 'content-type': 'application/json' } })
  })
}

async function sessionFor(email) {
  const res = await fetch(`${BASE}/api/v1/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email, password: PASS }),
  })
  if (!res.ok) throw new Error(`login ${email}: ${res.status}`)
  const raw = res.headers.getSetCookie().find((c) => c.startsWith('astyrz_session='))
  return raw.split(';')[0].split('=').slice(1).join('=')
}

async function contextWith(browser, email, viewport = { width: 1440, height: 900 }, mobile = false) {
  const ctx = await browser.newContext({ viewport, deviceScaleFactor: mobile ? 2 : 1, isMobile: mobile, hasTouch: mobile })
  if (email) {
    const value = await sessionFor(email)
    await ctx.addCookies([{ name: 'astyrz_session', value, url: BASE }])
  }
  return ctx
}

;(async () => {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const save = (p, file) => p.screenshot({ path: path.join(OUT, `${file}.png`) })

  // ---- 1. anonymous login page ----
  {
    const ctx = await contextWith(browser, null)
    const p = await ctx.newPage()
    await p.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
    await p.waitForTimeout(900)
    await save(p, 'login')
    await ctx.close()
    console.log('shot login')
  }

  // ---- 2. admin portal ----
  {
    const ctx = await contextWith(browser, 'demo1@example.com')
    const p = await ctx.newPage()
    const go = async (file, url) => {
      await p.goto(BASE + url, { waitUntil: 'domcontentloaded' }).catch(() => {})
      await p.waitForTimeout(1400)
      await save(p, file)
      console.log('shot', file)
    }
    await go('admin-overview', '/admin')
    const tab = async (file, label) => {
      await p.goto(`${BASE}/admin`, { waitUntil: 'domcontentloaded' })
      await p.waitForTimeout(800)
      await p.locator('button').filter({ hasText: new RegExp('^' + label + '$') }).first().click()
      await p.waitForTimeout(1400)
      await save(p, file)
      console.log('shot', file)
    }
    await tab('admin-nodes', 'Nodes')
    await tab('admin-customers', 'Customers')
    await tab('admin-plans', 'Plans')
    await tab('admin-images', 'OS images')
    await tab('admin-network', 'Network')
    await tab('admin-audit', 'Audit')
    await ctx.close()
  }

  // ---- 3. customer portal ----
  const aliceSession = await sessionFor('demo2@example.com')
  const vms = (await (await fetch(`${BASE}/api/v1/vms`, { headers: { Cookie: `astyrz_session=${aliceSession}` } })).json()).vms
  const vm = vms.find((v) => v.name === 'web-prod-01') || vms[0]
  {
    const ctx = await contextWith(browser, 'demo3@example.com')
    const p = await ctx.newPage()
    await installDemoLive(p)
    const go = async (file, url) => {
      await p.goto(BASE + url, { waitUntil: 'domcontentloaded' }).catch(() => {})
      await p.waitForTimeout(1400)
      await save(p, file)
      console.log('shot', file)
    }
    await go('dashboard', '/')
    await go('servers', '/servers')
    await go('server-overview', `/servers/${vm.id}`)
    await go('server-power', `/servers/${vm.id}/power`)
    await go('server-networking', `/servers/${vm.id}/networking`)
    await go('server-firewall', `/servers/${vm.id}/firewall`)
    await go('server-snapshots', `/servers/${vm.id}/snapshots`)
    await go('server-backups', `/servers/${vm.id}/backups`)
    await go('server-reinstall', `/servers/${vm.id}/reinstall`)
    await go('server-storage', `/servers/${vm.id}/storage`)
    await go('account-security', '/account')

    await p.evaluate(() => localStorage.setItem('astyrz-theme', 'light'))
    await go('dashboard-light', '/')
    await p.evaluate(() => localStorage.setItem('astyrz-theme', 'dark'))
    await ctx.close()
  }

  // ---- 4. mobile ----
  {
    const ctx = await contextWith(browser, 'demo4@example.com', { width: 390, height: 844 }, true)
    const p = await ctx.newPage()
    await installDemoLive(p)
    const go = async (file, url) => {
      await p.goto(BASE + url, { waitUntil: 'domcontentloaded' }).catch(() => {})
      await p.waitForTimeout(1300)
      await save(p, `mobile-${file}`)
      console.log('shot mobile-' + file)
    }
    await go('dashboard', '/')
    await go('servers', '/servers')
    await go('server', `/servers/${vm.id}`)
    await ctx.close()
  }

  await browser.close()
  console.log('done')
})().catch((e) => { console.error(e.message); process.exit(1) })
