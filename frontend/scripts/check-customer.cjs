const { chromium } = require('playwright')
const BASE = 'http://127.0.0.1:8090'
const EMAIL = process.env.E2E_CUSTOMER_EMAIL
const PASSWORD = process.env.E2E_CUSTOMER_PASSWORD
if (!EMAIL || !PASSWORD) throw new Error('E2E_CUSTOMER_EMAIL and E2E_CUSTOMER_PASSWORD are required')
;(async () => {
  const b = await chromium.launch()
  const p = await (await b.newContext({ viewport: { width: 1280, height: 900 } })).newPage()
  const errs = []
  p.on('pageerror', (e) => errs.push(String(e)))
  await p.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', EMAIL)
  await p.fill('input[type=password]', PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForTimeout(4000)
  const url = p.url()
  const text = await p.evaluate(() => document.body.innerText)
  console.log('after login url:', url)
  console.log('sees VM:', /test-vps/.test(text), '| sees servers nav:', /Servers/.test(text), '| admin nav:', /Administration/.test(text))
  await p.goto(`${BASE}/servers`, { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(2500)
  const list = await p.evaluate(() => document.body.innerText.replace(/\s+/g, ' '))
  console.log('servers page has test-vps:', /test-vps/.test(list), '| errors:', errs.length)
  await p.screenshot({ path: 'screenshots/themes/customer-servers.png', fullPage: false })
  await b.close()
})()
