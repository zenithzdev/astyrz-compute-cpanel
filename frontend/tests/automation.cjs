// Staff automation screen + customer notification bell, in a real browser.
const { chromium } = require('playwright')
const BASE = process.env.BASE || 'https://cpanel.astyrz.com'

async function login(page, c) {
  await page.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await page.fill('input[type=email]', c.email)
  await page.fill('input[type=password]', c.password)
  await page.click('button[type=submit]')
  await page.waitForURL((u) => !u.pathname.includes('/login'), { timeout: 20000 })
}

;(async () => {
  const browser = await chromium.launch()
  const errors = []
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 950 } })
  const page = await ctx.newPage()
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))

  await login(page, { email: process.env.EMAIL, password: process.env.PASSWORD })
  await page.goto(`${BASE}/admin`, { waitUntil: 'domcontentloaded' })
  await page.click('button:has-text("Automation")')
  await page.waitForSelector('text=Job queue', { timeout: 15000 })
  const jobs = await page.locator('text=/attempt \\d+\\/\\d+/').count()
  const schedules = await page.locator('text=/^every /').count()
  console.log('job rows:', jobs, '| recurring automations:', schedules)
  await page.screenshot({ path: 'screenshots/v2/26-admin-automation.png', fullPage: true })

  // filter to failed: must not error, may be empty
  await page.selectOption('select', 'failed')
  await page.waitForTimeout(1200)
  console.log('failed filter ok:', await page.locator('text=Job queue').isVisible())

  // scheduling a power action refuses a missing server
  const btn = page.locator('button:has-text("Schedule")').last()
  console.log('schedule disabled without input:', await btn.isDisabled())

  // customer bell
  const cctx = await browser.newContext({ viewport: { width: 390, height: 844 } })
  const cpage = await cctx.newPage()
  cpage.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
  await login(cpage, { email: process.env.CUST_EMAIL, password: process.env.CUST_PASSWORD })
  await cpage.goto(`${BASE}/dashboard`, { waitUntil: 'domcontentloaded' })
  const bell = cpage.locator('button[aria-label*="otification"]').first()
  await bell.click()
  await cpage.waitForSelector('text=Notifications', { timeout: 8000 })
  const items = await cpage.locator('p.text-\\[12\\.5px\\]').count()
  console.log('bell items:', items)
  await cpage.screenshot({ path: 'screenshots/v2/27-notifications.png' })
  console.log('mobile overflow px:', await cpage.evaluate(() => document.documentElement.scrollWidth - innerWidth))
  console.log('console errors:', errors.length ? errors : 'none')
  await browser.close()
})()
