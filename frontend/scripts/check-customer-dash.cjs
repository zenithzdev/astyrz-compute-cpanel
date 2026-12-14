const { chromium } = require('playwright')
const BASE = 'http://127.0.0.1:8090'
;(async () => {
  const b = await chromium.launch()
  const p = await (await b.newContext({ viewport: { width: 1280, height: 900 } })).newPage()
  await p.goto(`${BASE}/login`, { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', 'test.customer@astyrz.dev')
  await p.fill('input[type=password]', 'TestPanel#2026')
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
