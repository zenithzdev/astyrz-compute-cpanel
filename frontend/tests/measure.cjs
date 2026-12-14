const { chromium } = require('playwright')
const BASE = process.env.BASE || 'https://cpanel.astyrz.com'
;(async () => {
  const b = await chromium.launch()
  const p = await b.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
  await p.goto(BASE + '/login', { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', process.env.EMAIL)
  await p.fill('input[type=password]', process.env.PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 15000 })
  for (const path of ['/', '/admin', '/servers']) {
    await p.goto(BASE + path, { waitUntil: 'domcontentloaded' })
    await p.waitForTimeout(1800)
    const m = await p.evaluate(() => {
      const aside = document.querySelector('aside')
      const a = aside?.getBoundingClientRect()
      const chip = aside?.querySelector('div.flex.items-center.gap-2\\.5.rounded-lg')
      const c = chip?.getBoundingClientRect()
      return {
        overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
        aside: a ? { w: Math.round(a.width), right: Math.round(a.right) } : null,
        chip: c ? { w: Math.round(c.width), right: Math.round(c.right) } : null,
        cards: [...document.querySelectorAll('main .grid > div')].length,
      }
    })
    console.log(path, JSON.stringify(m))
  }
  await p.goto(BASE + '/admin', { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(1800)
  await p.screenshot({ path: 'screenshots/v2/07-admin.png', fullPage: true })
  await p.goto(BASE + '/', { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(1800)
  await p.screenshot({ path: 'screenshots/v2/02-dashboard.png', fullPage: true })
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
