const { chromium } = require('playwright')
const BASE = process.env.BASE || 'https://cpanel.astyrz.com'
const VIEWPORTS = [
  { name: 'mobile', width: 390, height: 844 },
  { name: 'tablet', width: 834, height: 1112 },
  { name: 'desktop', width: 1440, height: 900 },
]
const PAGES = ['/', '/servers', '/admin', '/account']
;(async () => {
  const b = await chromium.launch()
  const ctx = await b.newContext({ viewport: VIEWPORTS[2] })
  const p = await ctx.newPage()
  await p.goto(BASE + '/login', { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', process.env.EMAIL)
  await p.fill('input[type=password]', process.env.PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 15000 })
  for (const v of VIEWPORTS) {
    await p.setViewportSize({ width: v.width, height: v.height })
    for (const path of PAGES) {
      await p.goto(BASE + path, { waitUntil: 'domcontentloaded' })
      await p.waitForTimeout(1400)
      const r = await p.evaluate(() => {
        const de = document.documentElement
        const wide = []
        for (const el of document.querySelectorAll('main *')) {
          const b = el.getBoundingClientRect()
          if (b.width > 0 && b.right > de.clientWidth + 1) {
            wide.push(`${el.tagName.toLowerCase()}.${String(el.className).slice(0, 40)}@${Math.round(b.right)}`)
          }
        }
        // any text smaller than 11px hurts legibility on mobile
        const tiny = [...document.querySelectorAll('main *')].filter(
          el => el.children.length === 0 && (el.textContent || '').trim() &&
            parseFloat(getComputedStyle(el).fontSize) < 10.5
        ).length
        return { overflow: de.scrollWidth - de.clientWidth, wide: wide.slice(0, 3), tiny }
      })
      console.log(`${v.name.padEnd(8)} ${path.padEnd(10)} overflow=${r.overflow} tiny=${r.tiny} ${r.wide.length ? 'WIDE ' + r.wide.join(' | ') : ''}`)
    }
  }
  for (const v of VIEWPORTS) {
    await p.setViewportSize({ width: v.width, height: 900 })
    await p.goto(BASE + '/', { waitUntil: 'domcontentloaded' })
    await p.waitForTimeout(1400)
    await p.screenshot({ path: `screenshots/v2/resp-${v.name}.png`, fullPage: true })
  }
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
