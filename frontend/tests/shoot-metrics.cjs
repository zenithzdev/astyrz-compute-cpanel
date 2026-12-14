const { chromium } = require('playwright')
const BASE = process.env.BASE || 'https://cpanel.astyrz.com'
const EMAIL = process.env.EMAIL, PASSWORD = process.env.PASSWORD
;(async () => {
  const b = await chromium.launch()
  const p = await b.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
  await p.goto(BASE + '/login', { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', EMAIL)
  await p.fill('input[type=password]', PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 15000 })
  await p.goto(BASE + '/servers', { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(1200)
  await p.click('a[href^="/servers/"]')
  await p.waitForTimeout(1500)
  await p.getByRole('tab', { name: /metrics/i }).click()
  await p.waitForTimeout(2200)
  await p.screenshot({ path: 'screenshots/v2/05-server-metrics.png', fullPage: true })
  const ticks = await p.$$eval('svg text', els =>
    els.map(e => ({
      text: (e.textContent || '').trim(),
      h: Math.round(e.getBoundingClientRect().height),
      w: Math.round(e.getBoundingClientRect().width),
      lines: e.querySelectorAll('tspan').length,
      parent: (e.parentElement?.getAttribute('class') || '').slice(0, 60),
    })).filter(t => t.parent.includes('axis')))
  console.log('Y TICKS', JSON.stringify(ticks))
  await p.getByRole('tab', { name: /console/i }).click()
  await p.waitForTimeout(2000)
  await p.screenshot({ path: 'screenshots/v2/06-server-console.png', fullPage: true })
  await p.goto(BASE + '/admin', { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(1800)
  await p.screenshot({ path: 'screenshots/v2/07-admin.png', fullPage: true })
  await b.close()
  console.log('shot ok')
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
