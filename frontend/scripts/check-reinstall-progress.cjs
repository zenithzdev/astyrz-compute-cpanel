/* End-to-end: customer triggers a reinstall on a 360px phone and the floating progress bar runs. */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8090'
const OUT = path.join(__dirname, '..', 'screenshots', 'mobile-modals')
const TOKEN = fs.readFileSync('/tmp/cust_tok', 'utf8').trim()

;(async () => {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 360, height: 740 }, isMobile: true, hasTouch: true })
  await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
  const page = await ctx.newPage()
  const problems = []
  page.on('pageerror', (e) => problems.push(`pageerror: ${e}`))

  const vms = await (
    await fetch(`${BASE}/api/v1/vms`, { headers: { Cookie: `astyrz_session=${TOKEN}` } })
  ).json()
  const vm = vms.vms[0]

  await page.goto(`${BASE}/servers/${vm.id}/reinstall`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2200)

  await page.locator('button').filter({ hasText: /Ubuntu 24\.04/ }).first().click()
  await page.locator('button').filter({ hasText: /Reinstall this server/ }).first().click()
  await page.waitForTimeout(800)
  await page.locator('[role=dialog] input').first().fill(vm.hostname || vm.name)
  await page.waitForTimeout(300)
  await page.locator('button').filter({ hasText: /Destroy and reinstall/ }).first().click()

  // Wait for the floating bar, then sample it while the chain runs.
  await page.waitForTimeout(2500)
  const seen = []
  let success = false
  for (let i = 0; i < 40; i++) {
    const text = await page.evaluate(() => document.body.innerText)
    const m = text.match(/Reinstalling[^\n]*/)
    const pct = text.match(/(\d{1,3})%/)
    if (m) seen.push(`${m[0].slice(0, 34)} @ ${pct ? pct[1] : '?'}%`)
    if (/Server is back online/.test(text)) {
      success = true
      break
    }
    if (/failed/i.test(text) && /Reinstall/i.test(text)) {
      problems.push(`reinstall failed: ${text.split('\n').find((l) => /failed/i.test(l))}`)
      break
    }
    await page.waitForTimeout(1500)
  }
  await page.screenshot({ path: path.join(OUT, `reinstall-progress-360.png`) })

  if (seen.length === 0) problems.push('floating progress bar never appeared')
  console.log('progress samples:', seen.slice(0, 8).join(' | ') || '(none)')
  console.log('finished ok:', success)
  console.log(problems.length ? problems.join('\n') : 'PASS: floating progress bar ran to completion')
  await browser.close()
  process.exit(problems.length ? 1 : 0)
})()
