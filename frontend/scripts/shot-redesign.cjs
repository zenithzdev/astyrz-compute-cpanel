/* Visual verification for the redesign: real backend, real data, no mocks. */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8090'
const SHOTS = path.join(__dirname, '..', 'screenshots', 'redesign-v3')
const TOKEN = fs.readFileSync('/tmp/astyrz_shot_token', 'utf8').match(/TOK=(\S+)/)[1]

const ROUTES = [
  ['/', 'dashboard'],
  ['/servers', 'servers'],
  ['/activity', 'activity'],
  ['/billing', 'billing'],
  ['/support', 'support'],
  ['/account', 'account'],
  ['/admin', 'admin'],
  ['/notifications', 'notifications'],
]

;(async () => {
  fs.mkdirSync(SHOTS, { recursive: true })
  const browser = await chromium.launch()
  const problems = []

  async function shoot(viewport, tag, extraRoutes = []) {
    const ctx = await browser.newContext({ viewport, deviceScaleFactor: 1 })
    const page = await ctx.newPage()
    const errors = []
    page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
    page.on('pageerror', (e) => errors.push(String(e)))
    await page.context().addCookies([
      { name: 'astyrz_session', value: TOKEN, url: BASE },
    ])

    for (const [route, name] of [...ROUTES, ...extraRoutes]) {
      await page.goto(`${BASE}${route}`, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(1600)
      // horizontal overflow check
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      )
      if (overflow > 1) problems.push(`${tag} ${route}: ${overflow}px horizontal overflow`)
      await page.screenshot({ path: path.join(SHOTS, `${tag}-${name}.png`), fullPage: true })
    }
    if (errors.length) problems.push(`${tag} console errors: ${errors.slice(0, 3).join(' | ')}`)
    await ctx.close()
  }

  // Desktop
  await shoot({ width: 1440, height: 900 }, 'desktop', [
    ...(await serverRoutes()),
  ])
  // Android phones
  await shoot({ width: 360, height: 800 }, 'mobile-360')
  await shoot({ width: 412, height: 915 }, 'mobile-412')
  // Public auth pages (no session cookie, or PublicOnly bounces to /)
  await shootPublic({ width: 1440, height: 900 }, 'desktop-auth')
  await shootPublic({ width: 360, height: 800 }, 'mobile-auth')

  await browser.close()
  console.log(problems.length ? problems.join('\n') : 'NO PROBLEMS')

  async function shootPublic(viewport, tag) {
    const ctx = await browser.newContext({ viewport, deviceScaleFactor: 1 })
    const page = await ctx.newPage()
    const errors = []
    page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
    page.on('pageerror', (e) => errors.push(String(e)))
    for (const [route, name] of [
      ['/login', 'login'],
      ['/forgot-password', 'forgot-password'],
    ]) {
      await page.goto(`${BASE}${route}`, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(900)
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      )
      if (overflow > 1) problems.push(`${tag} ${route}: ${overflow}px horizontal overflow`)
      await page.screenshot({ path: path.join(SHOTS, `${tag}-${name}.png`), fullPage: true })
    }
    if (errors.length) problems.push(`${tag} console errors: ${errors.slice(0, 3).join(' | ')}`)
    await ctx.close()
  }

  async function serverRoutes() {
    // first server id from the API
    const res = await fetch(`${BASE}/api/v1/vms?scope=all&limit=1`, {
      headers: { Cookie: `astyrz_session=${TOKEN}` },
    })
    const data = await res.json()
    const id = data.vms?.[0]?.id
    if (!id) return []
    return [
      [`/servers/${id}`, 'server-overview'],
      [`/servers/${id}/console`, 'server-console'],
      [`/servers/${id}/networking`, 'server-networking'],
      [`/servers/${id}/monitoring`, 'server-monitoring'],
      [`/servers/${id}/backups`, 'server-backups'],
      [`/servers/${id}/settings`, 'server-settings'],
    ]
  }
})()
