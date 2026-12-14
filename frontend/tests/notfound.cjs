const { chromium } = require('playwright')
const customer = { email: process.env.CUST_EMAIL, password: process.env.CUST_PASSWORD }
const BASE = 'https://cpanel.astyrz.com'

async function signIn(page, email, password) {
  await page.goto(BASE + '/login', { waitUntil: 'domcontentloaded' })
  await page.fill('input[type=email]', email)
  await page.fill('input[type=password]', password)
  await page.click('button[type=submit]')
  await page.waitForURL(u => !u.pathname.includes('login'), { timeout: 20000 })
}

;(async () => {
  const b = await chromium.launch()

  // ---- customer ----
  const c = await b.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
  const adminCalls = []
  c.on('request', r => { if (r.url().includes('/api/v1/admin')) adminCalls.push(r.url()) })
  const errs = []
  c.on('pageerror', e => errs.push(e.message))
  await signIn(c, customer.email, customer.password)

  for (const path of ['/admin', '/does-not-exist', '/servers/../admin']) {
    await c.goto(BASE + path, { waitUntil: 'domcontentloaded' })
    await c.waitForTimeout(1200)
    const t = await c.locator('main').innerText()
    const has404 = t.includes('404') && t.includes('nothing at this address')
    const tabs = await c.locator('[role=tab]').count()
    console.log(`customer ${path.padEnd(22)} 404page=${has404} adminTabs=${tabs} url=${new URL(c.url()).pathname}`)
    if (path === '/admin') await c.screenshot({ path: 'screenshots/v2/12-404-not-admin.png', fullPage: true })
  }
  console.log('customer called admin endpoints:', adminCalls.length, '| page errors:', errs.length)

  // ---- admin still gets in ----
  await c.close()
  const a = await b.newPage({ viewport: { width: 1440, height: 900 } })
  await signIn(a, process.env.E2E_EMAIL, process.env.E2E_PASSWORD)
  await a.goto(BASE + '/admin', { waitUntil: 'domcontentloaded' })
  await a.waitForTimeout(1500)
  console.log('admin /admin tabs =', await a.locator('[role=tab]').count(), '| sees 404 =', (await a.locator('main').innerText()).includes('404'))
  await b.close()

  // ---- api surfaces keep their own 404 ----
  for (const p of ['/api/v1/nope', '/api/v1/admin/nope']) {
    const r = await fetch(BASE + p)
    console.log(`${p.padEnd(20)} ${r.status} ${r.headers.get('content-type')}`)
  }
  const r = await fetch(BASE + '/assets/missing.js')
  console.log(`/assets/missing.js    ${r.status}`)
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
