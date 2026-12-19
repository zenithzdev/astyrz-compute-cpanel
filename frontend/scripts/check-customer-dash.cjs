const { chromium } = require('playwright')
const BASE = 'http://127.0.0.1:8090'
const EMAIL = process.env.E2E_CUSTOMER_EMAIL
const PASSWORD = process.env.E2E_CUSTOMER_PASSWORD
if (!EMAIL || !PASSWORD) throw new Error('E2E_CUSTOMER_EMAIL and E2E_CUSTOMER_PASSWORD are required')
;(async () => {
  const b = await chromium.launch()
  const p = await (await b.newContext({ viewport: { width: 1280, height: 900 } })).newPage()
  await p.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', EMAIL)
  await p.fill('input[type=password]', PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForTimeout(4000)
  const t = await p.evaluate(() => document.body.innerText)
  const checks = {
    'no Infrastructure status': !/Infrastructure status/.test(t),
    'no Host CPU': !/Host CPU/.test(t),
    'no node cores': !/\bcores\b/.test(t),
    'has Your resources': /Your resources/.test(t),
    'shows 2 vCPU': /2/.test(t),
  }
  console.log(checks)
  await p.screenshot({ path: 'screenshots/themes/customer-dashboard.png', fullPage: false })
  await b.close()
})()
