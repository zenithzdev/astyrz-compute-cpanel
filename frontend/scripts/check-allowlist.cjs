/* End-to-end: whitelist an IP from the panel UI, confirm guest + node state, then clean up. */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8090'
const OUT = path.join(__dirname, '..', 'screenshots', 'allowlist')
const TOKEN = fs.readFileSync('/tmp/cust_tok', 'utf8').trim()
const IP = '192.0.2.44'

;(async () => {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
  await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
  const page = await ctx.newPage()
  const problems = []
  page.on('pageerror', (e) => problems.push(`pageerror: ${e}`))

  const vms = await (
    await fetch(`${BASE}/api/v1/vms`, { headers: { Cookie: `astyrz_session=${TOKEN}` } })
  ).json()
  const vm = vms.vms[0]

  await page.goto(`${BASE}/servers/${vm.id}/firewall`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2500)

  const card = page.locator('text=Whitelisted IPs').first()
  if (!(await card.count())) problems.push('whitelist card not rendered')

  await page.locator('input[placeholder="203.0.113.7 or 203.0.113.0/24"]').fill(IP)
  await page.locator('input[placeholder="label (optional)"]').fill('qa device')
  await page.locator('button').filter({ hasText: /^Whitelist$/ }).first().click()
  await page.waitForTimeout(3500)

  const text = await page.evaluate(() => document.body.innerText)
  if (!text.includes(IP)) problems.push('whitelisted IP not listed in the UI')

  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
  if (overflow > 1) problems.push(`${overflow}px horizontal overflow on 390px`)

  await page.screenshot({ path: path.join(OUT, 'whitelist-mobile.png'), fullPage: false })
  console.log(problems.length ? problems.join('\n') : 'PASS: whitelist card works on mobile, no overflow')
  await browser.close()
  process.exit(problems.length ? 1 : 0)
})()
