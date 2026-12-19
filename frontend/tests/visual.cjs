/**
 * Visual check of the real built panel against the running API.
 * Signs in, walks the main surfaces and writes PNGs to screenshots/v2/.
 */
const { chromium } = require('playwright')
const fs = require('fs')

const BASE = process.env.BASE || 'http://127.0.0.1:8090'
const EMAIL = process.env.EMAIL
const PASSWORD = process.env.PASSWORD
if (!EMAIL || !PASSWORD) throw new Error('EMAIL and PASSWORD are required')
const OUT = 'screenshots/v2'

async function main() {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })
  const page = await ctx.newPage()

  const problems = []
  page.on('console', (m) => {
    if (m.type() === 'error') problems.push(`console: ${m.text()}`)
  })
  page.on('pageerror', (e) => problems.push(`pageerror: ${e.message}`))
  page.on('response', (r) => {
    if (r.status() >= 400) problems.push(`http ${r.status()} ${r.url()}`)
  })

  await page.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await page.screenshot({ path: `${OUT}/01-login.png` })

  await page.fill('input[type=email]', EMAIL)
  await page.fill('input[type=password]', PASSWORD)
  await page.click('button[type=submit]')
  await page.waitForURL(`${BASE}/`, { timeout: 15000 })
  await page.waitForTimeout(1800)
  await page.screenshot({ path: `${OUT}/02-dashboard.png`, fullPage: true })

  await page.goto(`${BASE}/servers`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1200)
  await page.screenshot({ path: `${OUT}/03-servers.png`, fullPage: true })

  // First server card
  const card = page.locator('a[href^="/servers/"]').first()
  if (await card.count()) {
    await card.click()
    await page.waitForTimeout(1500)
    await page.screenshot({ path: `${OUT}/04-server-overview.png`, fullPage: true })

    // Metrics tab
    const metrics = page.getByRole('button', { name: 'Metrics' })
    if (await metrics.count()) {
      await metrics.click()
      await page.waitForTimeout(2500)
      // Recharts + ResponsiveContainer collapse during a full-page capture (the page is
      // resized to its full height, which re-measures the charts mid-shot). Capture the
      // viewport for the page and the chart element separately so the series is visible.
      await page.screenshot({ path: `${OUT}/05-server-metrics.png` })
      const charts = page.locator('div.recharts-responsive-container')
      if (await charts.count()) {
        await charts.nth(0).screenshot({ path: `${OUT}/05a-cpu-chart.png` })
        if ((await charts.count()) > 1) await charts.nth(1).screenshot({ path: `${OUT}/05b-mem-chart.png` })
      }
    }

    const net = page.getByRole('button', { name: 'Network' })
    if (await net.count()) {
      await net.click()
      await page.waitForTimeout(1200)
      await page.screenshot({ path: `${OUT}/06-server-network.png`, fullPage: true })
    }

    const settings = page.getByRole('button', { name: 'Settings' })
    if (await settings.count()) {
      await settings.click()
      await page.waitForTimeout(500)
      await page.screenshot({ path: `${OUT}/07-server-settings.png`, fullPage: true })
    }
  }

  await page.goto(`${BASE}/account`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1000)
  await page.screenshot({ path: `${OUT}/08-account.png`, fullPage: true })

  await page.goto(`${BASE}/admin`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1500)
  await page.screenshot({ path: `${OUT}/09-admin.png`, fullPage: true })

  const disc = page.getByRole('button', { name: 'Discovery' })
  if (await disc.count()) {
    await disc.click()
    await page.waitForTimeout(1600)
    await page.screenshot({ path: `${OUT}/10-admin-discovery.png`, fullPage: true })
  }

  // Mobile
  const mobile = await ctx.newPage()
  await mobile.setViewportSize({ width: 390, height: 844 })
  await mobile.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  await mobile.waitForTimeout(1500)
  await mobile.screenshot({ path: `${OUT}/11-mobile.png`, fullPage: true })

  await browser.close()

  fs.writeFileSync(`${OUT}/report.json`, JSON.stringify({ problems: [...new Set(problems)] }, null, 2))
  console.log(problems.length ? `PROBLEMS:\n${[...new Set(problems)].join('\n')}` : 'clean: no console errors, no failed requests')
}

main().catch((e) => {
  console.error('FAILED', e.message)
  process.exit(1)
})
