const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'https://cpanel.astyrz.com'
const NEXT = `${BASE}/next/`
const SHOTS = path.join(__dirname, '..', 'screenshots')

function accounts() {
  const csv = fs.readFileSync('/root/convoy-panel/accounts.csv', 'utf8').trim().split('\n').slice(1)
  return csv.map((line) => {
    const [email, password, role] = line.split(',')
    return { email, password, role }
  })
}

async function login(page, account) {
  await page.goto(NEXT, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1200)
  if (await page.locator('input[type=email]').count()) {
    await page.fill('input[type=email]', account.email)
    await page.fill('input[type=password]', account.password)
    await page.click('button[type=submit]')
  }
  await page.waitForFunction(() => location.hash.includes('overview') || document.body.innerText.includes('Your services'), { timeout: 20000 })
  await page.waitForTimeout(2500)
}

async function shot(page, name, fullPage = false) {
  await page.screenshot({ path: path.join(SHOTS, `${name}.png`), fullPage })
}

async function auditPage(page, label, errors) {
  const text = await page.locator('body').innerText()
  const bad = ['Request failed', 'Something went wrong', 'Page not found']
  for (const b of bad) {
    if (text.includes(b)) errors.push(`${label}: contains "${b}"`)
  }
  if (text.trim().length < 40) errors.push(`${label}: page looks empty`)
}

;(async () => {
  const problems = []
  const accountsList = accounts()
  const admin = accountsList.find((a) => a.role === 'root_admin')
  const client = accountsList.find((a) => a.role === 'client')
  if (!admin || !client) throw new Error('Accounts file does not contain the expected roles')

  const browser = await chromium.launch()

  // ---------- admin ----------
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })
  const page = await ctx.newPage()
  const consoleErrors = []
  const pageErrors = []
  const failed = []
  page.on('console', (m) => { if (m.type() === 'error') consoleErrors.push(m.text()) })
  page.on('pageerror', (e) => pageErrors.push(String(e)))
  page.on('requestfailed', (r) => failed.push(`${r.method()} ${r.url()} ${r.failure()?.errorText}`))

  await page.goto(NEXT, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1500)
  await shot(page, '01-login')
  await login(page, admin)
  await shot(page, '02-overview', true)
  await auditPage(page, 'overview', problems)

  const pagesToVisit = [
    ['servers', '/next/#/servers'],
    ['vps', '/next/#/vps'],
    ['networking', '/next/#/networking'],
    ['storage', '/next/#/storage'],
    ['backups', '/next/#/backups'],
    ['activity', '/next/#/activity'],
    ['billing', '/next/#/billing'],
    ['account', '/next/#/account'],
    ['admin', '/next/#/admin'],
    ['admin-users', '/next/#/admin/users'],
    ['admin-nodes', '/next/#/admin/nodes'],
    ['admin-ipam', '/next/#/admin/ipam'],
  ]

  for (const [name, url] of pagesToVisit) {
    await page.goto(`${BASE}${url}`, { waitUntil: 'domcontentloaded' })
    await page.waitForTimeout(1800)
    await shot(page, `10-${name}`)
    await auditPage(page, name, problems)
  }

  // server detail tabs
  const servers = await page.evaluate(() => fetch('/api/admin/servers?per_page=100').then((r) => r.json()))
  const serverId = servers.data?.[0]?.id
  if (!serverId) throw new Error('No server visible to the admin account')
  const tabs = ['overview', 'console', 'files', 'startup', 'resources', 'backups', 'schedules', 'databases', 'allocations', 'network', 'settings']
  for (const tab of tabs) {
    await page.goto(`${BASE}/next/#/servers/${serverId}/${tab}`, { waitUntil: 'domcontentloaded' })
    await page.waitForTimeout(1500)
    await shot(page, `20-server-${tab}`)
    await auditPage(page, `server-${tab}`, problems)
  }

  // mobile
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto(`${BASE}/next/#/`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2000)
  await shot(page, '30-mobile-overview')
  await page.click('button[aria-label="Open navigation"]')
  await page.waitForTimeout(400)
  await shot(page, '31-mobile-drawer')
  await page.keyboard.press('Escape')
  await page.click('button[aria-label="Close navigation"]').catch(() => {})
  await page.waitForTimeout(300)

  // legacy still works
  const legacy = await ctx.newPage()
  const legacyResp = await legacy.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  const legacyStatus = legacyResp ? legacyResp.status() : 0
  await legacy.waitForTimeout(1200)
  await legacy.screenshot({ path: path.join(SHOTS, '40-legacy.png') })

  // ---------- customer ----------
  const cctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
  const cpage = await cctx.newPage()
  const cErrors = []
  cpage.on('console', (m) => { if (m.type() === 'error') cErrors.push(m.text()) })
  cpage.on('pageerror', (e) => cErrors.push(String(e)))
  await login(cpage, client)
  await cpage.goto(`${BASE}/next/#/servers`, { waitUntil: 'domcontentloaded' })
  await cpage.waitForTimeout(2000)
  const customerCards = await cpage.locator('.server-card').count()
  await shot(cpage, '50-customer-servers')
  // customer can open their own server detail
  const cservers = await cpage.evaluate(() => fetch('/api/client/servers?per_page=100').then((r) => r.json()))
  const ownId = cservers.data?.[0]?.id
  if (ownId) {
    await cpage.goto(`${BASE}/next/#/servers/${ownId}/overview`, { waitUntil: 'domcontentloaded' })
    await cpage.waitForTimeout(1800)
    await shot(cpage, '52-customer-server')
    const ownText = await cpage.locator('body').innerText()
    if (ownText.includes('Server not found')) problems.push('customer cannot open their own server')
    if (!ownText.includes('Live state')) problems.push('customer server detail did not render live state')
    // foreign server must be indistinguishable from missing
    await cpage.goto(`${BASE}/next/#/servers/${serverId}/overview`, { waitUntil: 'domcontentloaded' })
    await cpage.waitForTimeout(1500)
    const foreignText = await cpage.locator('body').innerText()
    if (!foreignText.includes('Server not found')) problems.push('customer can see a foreign server detail')
  }

  await cpage.goto(`${BASE}/next/#/admin`, { waitUntil: 'domcontentloaded' })
  await cpage.waitForTimeout(1200)
  const customerHash = await cpage.evaluate(() => location.hash)
  await shot(cpage, '51-customer-admin-redirect')
  if (!(customerHash === '#/' || customerHash.includes('overview'))) problems.push(`customer admin route did not redirect (hash=${customerHash})`)
  if (customerCards === 0) problems.push('customer sees no server cards')

  await browser.close()

  const noise = (list) => list.filter((e) => !/favicon|chrome-extension|Download the React DevTools/i.test(e))
  const result = {
    legacyStatus,
    customerCards,
    consoleErrors: noise(consoleErrors),
    pageErrors: noise(pageErrors),
    failedRequests: noise(failed),
    customerConsoleErrors: noise(cErrors),
    problems,
  }
  fs.writeFileSync(path.join(__dirname, 'e2e-result.json'), JSON.stringify(result, null, 2))
  console.log(JSON.stringify(result, null, 2))
})().catch((err) => {
  console.error('E2E FAILED:', err)
  process.exit(1)
})
