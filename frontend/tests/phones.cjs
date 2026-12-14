// Every phone width we support, plus desktop: overflow, tap-target size and nav reachability.
const { chromium } = require('playwright')
const BASE = process.env.BASE || 'https://cpanel.astyrz.com'
const WIDTHS = [320, 360, 375, 390, 412, 430, 480, 768, 1024, 1440, 1920]
const PATHS = ['/', '/servers', '/billing', '/support', '/account']

;(async () => {
  const browser = await chromium.launch()
  const ctx0 = await browser.newContext({ viewport: { width: 390, height: 844 } })
  const p0 = await ctx0.newPage()
  await p0.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await p0.fill('input[type=email]', process.env.CUST_EMAIL)
  await p0.fill('input[type=password]', process.env.CUST_PASSWORD)
  await p0.click('button[type=submit]')
  await p0.waitForURL((u) => !u.pathname.includes('/login'), { timeout: 20000 })
  const cookies = await ctx0.cookies()
  const vmHref = await (async () => {
    await p0.goto(`${BASE}/servers`, { waitUntil: 'domcontentloaded' })
    return p0.locator('a[href^="/servers/"]').first().getAttribute('href')
  })()

  let problems = 0
  for (const w of WIDTHS) {
    const ctx = await browser.newContext({ viewport: { width: w, height: 900 } })
    await ctx.addCookies(cookies)
    const page = await ctx.newPage()
    const paths = [...PATHS, vmHref, `${vmHref}/firewall`]
    const rows = []
    for (const path of paths) {
      await page.goto(BASE + path, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(500)
      const m = await page.evaluate(() => {
        const doc = document.documentElement
        const tiny = [...document.querySelectorAll('button, a, input, select')].filter((el) => {
          const r = el.getBoundingClientRect()
          return r.width > 0 && r.height > 0 && r.height < 32 && !el.closest('table')
        }).length
        // the mobile nav rail must actually be scrollable, not clipped away
        const rail = document.querySelector('nav[aria-label="Sections"]')
        return {
          overflow: doc.scrollWidth - window.innerWidth,
          tiny,
          railH: rail ? Math.round(rail.getBoundingClientRect().height) : -1,
          railScrolls: rail ? rail.scrollWidth > rail.clientWidth : false,
        }
      })
      rows.push(`${path.padEnd(24)} ovf=${m.overflow} tiny=${m.tiny}${w < 1024 ? ` rail=${m.railH}px scroll=${m.railScrolls}` : ''}`)
      if (m.overflow > 0 || m.tiny > 4) problems++
    }
    console.log(`\n=== ${w}px ===`)
    rows.forEach((r) => console.log('  ' + r))
    if (w === 390 || w === 1440) {
      await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(400)
      await page.screenshot({ path: `screenshots/v3/dash-${w}.png`, fullPage: true })
      await page.goto(BASE + `${vmHref}/credentials`, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(600)
      await page.screenshot({ path: `screenshots/v3/server-${w}.png`, fullPage: true })
    }
    await ctx.close()
  }
  console.log(`\nproblems: ${problems}`)
  await browser.close()
})()
