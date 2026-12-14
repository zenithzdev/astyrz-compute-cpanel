// Drives the staff IPAM screen and the customer request card in a real browser.
const { chromium } = require('playwright')

const BASE = process.env.BASE || 'https://cpanel.astyrz.com'
const ADMIN = { email: process.env.EMAIL, password: process.env.PASSWORD }
const CUST = { email: process.env.CUST_EMAIL, password: process.env.CUST_PASSWORD }

async function login(page, creds) {
  await page.goto(`${BASE}/login`, { waitUntil: 'networkidle' })
  await page.fill('input[type=email]', creds.email)
  await page.fill('input[type=password]', creds.password)
  await page.click('button[type=submit]')
  await page.waitForURL((u) => !u.pathname.includes('/login'), { timeout: 20000 })
}

;(async () => {
  const browser = await chromium.launch()
  const errors = []
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
  const page = await ctx.newPage()
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))

  await login(page, ADMIN)
  await page.goto(`${BASE}/admin`, { waitUntil: 'domcontentloaded' })
  await page.click('button:has-text("Network")')
  await page.waitForSelector('text=Pools', { timeout: 15000 })
  const poolRows = await page.locator('button:has-text("/")').count()
  console.log('pool rows visible:', poolRows)

  // open the first pool
  await page.locator('button:has-text("/")').first().click()
  await page.waitForSelector('text=Addresses', { timeout: 15000 })
  const addrRows = await page.locator('span.font-mono').count()
  console.log('address rows visible:', addrRows)
  await page.screenshot({ path: 'screenshots/v2/23-admin-ipam-pool.png', fullPage: true })

  // back, then create-pool modal opens and validates
  await page.click('button:has-text("Back to pools")')
  await page.click('button:has-text("Add pool")')
  await page.waitForSelector('text=Add address pool')
  await page.screenshot({ path: 'screenshots/v2/24-admin-ipam-new-pool.png' })
  await page.fill('input[placeholder="ams-public-v4"]', 'ui-test-pool')
  await page.fill('input[placeholder="203.0.113.0/24"]', '192.0.2.9/29')
  await page.click('button:has-text("Create pool")')
  const err = await page.waitForSelector('text=inside the network', { timeout: 10000 }).catch(() => null)
  console.log('invalid network rejected in UI:', Boolean(err))
  await page.click('button:has-text("Cancel")')

  // customer side
  const cctx = await browser.newContext({ viewport: { width: 390, height: 844 } })
  const cpage = await cctx.newPage()
  cpage.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
  await login(cpage, CUST)
  await cpage.goto(`${BASE}/servers`, { waitUntil: 'domcontentloaded' })
  await cpage.locator('a[href^="/servers/"]').first().click()
  await cpage.waitForLoadState('domcontentloaded')
  await cpage.click('button:has-text("Network")')
  await cpage.waitForSelector('text=Additional addresses', { timeout: 15000 })
  await cpage.click('button:has-text("Request")')
  await cpage.waitForSelector('text=Request additional addresses')
  await cpage.screenshot({ path: 'screenshots/v2/25-customer-ip-request.png' })
  const overflow = await cpage.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
  console.log('mobile horizontal overflow px:', overflow)
  console.log('console errors:', errors.length ? errors : 'none')
  await browser.close()
})()
