// Walks every per-server section route in a real browser and reports load/error state.
const { chromium } = require('playwright')
const BASE = process.env.BASE || 'https://cpanel.astyrz.com'
const SECTIONS = ['', 'console', 'power', 'reinstall', 'credentials', 'hostname', 'networking',
  'dns', 'ssh-keys', 'firewall', 'backups', 'snapshots', 'monitoring', 'hardware', 'iso',
  'rescue', 'schedules', 'activity', 'settings']

;(async () => {
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 950 } })
  const page = await ctx.newPage()
  const errors = []
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))

  await page.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await page.fill('input[type=email]', process.env.CUST_EMAIL)
  await page.fill('input[type=password]', process.env.CUST_PASSWORD)
  await page.click('button[type=submit]')
  await page.waitForURL((u) => !u.pathname.includes('/login'), { timeout: 20000 })

  await page.goto(`${BASE}/servers`, { waitUntil: 'domcontentloaded' })
  const href = await page.locator('a[href^="/servers/"]').first().getAttribute('href')
  const id = href.split('/')[2]
  console.log('server:', id)

  let ok = 0
  for (const s of SECTIONS) {
    const url = `${BASE}/servers/${id}${s ? '/' + s : ''}`
    const res = await page.goto(url, { waitUntil: 'domcontentloaded' })
    await page.waitForTimeout(900)
    const body = await page.locator('body').innerText()
    const failed = /Could not load|error occurred|Something went wrong/i.test(body) && !/guest agent unavailable/i.test(body)
    const blank = body.length < 60
    console.log(`${(s || 'overview').padEnd(11)} ${res.status()} ${blank ? 'BLANK ' : ''}${failed ? 'ERROR ' : ''}${body.length}b`)
    if (!blank && !failed) ok++
    if (s === 'credentials' || s === 'firewall') {
      await page.screenshot({ path: `screenshots/v2/section-${s}.png`, fullPage: true })
    }
  }
  console.log(`\n${ok}/${SECTIONS.length} sections rendered`)
  console.log('console errors:', errors.filter((e) => !e.includes('401')).slice(0, 5))
  await browser.close()
})()
