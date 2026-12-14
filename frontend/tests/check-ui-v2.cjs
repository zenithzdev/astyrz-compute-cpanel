const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')
const OUT = '/root/astyrz/frontend/screenshots/redesign-v2'
const BASE = 'http://127.0.0.1:8090'
;(async () => {
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })
  const page = await ctx.newPage()
  const errors = []
  const failed = []
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text()) })
  page.on('pageerror', e => errors.push('PAGEERROR ' + String(e)))
  page.on('requestfailed', r => failed.push(`${r.method()} ${r.url()} ${r.failure()?.errorText}`))

  await page.goto(BASE + '/login', { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(800)
  await page.screenshot({ path: path.join(OUT, '01-login.png'), fullPage: true })
  await page.fill('input[type=email]', process.env.E2E_EMAIL)
  await page.fill('input[type=password]', process.env.E2E_PASSWORD)
  await page.click('button[type=submit]')
  await page.waitForSelector('input[aria-label="Search servers and pages"]', { timeout: 20000 })
  await page.waitForTimeout(2500)
  await page.screenshot({ path: path.join(OUT, '02-dashboard.png'), fullPage: true })
  console.log('dashboard h1:', await page.locator('h1').first().innerText())
  console.log('body overflow:', await page.evaluate(() => ({sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth})))

  // search interaction
  await page.fill('input[aria-label="Search servers and pages"]', 'river')
  await page.waitForTimeout(600)
  const searchText = await page.locator('body').innerText()
  console.log('search finds server:', /river/i.test(searchText))
  await page.keyboard.press('Escape')

  // open first server
  await page.goto(BASE + '/servers', { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2000)
  await page.screenshot({ path: path.join(OUT, '03-servers.png'), fullPage: true })
  const href = await page.locator('a[href^="/servers/"]').first().getAttribute('href')
  console.log('server href', href)
  await page.goto(BASE + href, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2200)
  await page.screenshot({ path: path.join(OUT, '04-server-overview.png'), fullPage: true })
  for (const [slug, name] of [['console','05-console'],['power','06-power'],['reinstall','07-reinstall'],['storage','08-storage'],['monitoring','09-monitoring'],['settings','10-settings']]) {
    await page.goto(BASE + href + '/' + slug, { waitUntil: 'domcontentloaded' })
    await page.waitForTimeout(1200)
    await page.screenshot({ path: path.join(OUT, name + '.png'), fullPage: true })
  }

  // mobile
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto(BASE + '/', { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2000)
  await page.screenshot({ path: path.join(OUT, '11-mobile-dashboard.png'), fullPage: true })
  console.log('mobile overflow:', await page.evaluate(() => ({sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth})))
  await page.getByRole('button', { name: 'Open navigation' }).click()
  await page.waitForTimeout(500)
  await page.screenshot({ path: path.join(OUT, '12-mobile-drawer.png') })
  await page.keyboard.press('Escape')
  await page.goto(BASE + href + '/console', { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1500)
  await page.screenshot({ path: path.join(OUT, '13-mobile-console.png'), fullPage: true })
  console.log('mobile console overflow:', await page.evaluate(() => ({sw: document.documentElement.scrollWidth, cw: document.documentElement.clientWidth})))

  console.log('CONSOLE ERRORS', JSON.stringify(errors.slice(0, 20), null, 1))
  console.log('FAILED REQUESTS', JSON.stringify(failed.slice(0, 20), null, 1))
  await browser.close()
})().catch(e => { console.error(e); process.exit(1) })
