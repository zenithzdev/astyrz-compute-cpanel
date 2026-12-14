/* Every action dialog must close immediately after confirming, not after the API returns. */
const { chromium } = require('playwright')
const fs = require('fs')

const BASE = 'http://127.0.0.1:8090'
const TOKEN = fs.readFileSync('/tmp/cust_tok', 'utf8').trim()

;(async () => {
  const b = await chromium.launch()
  const ctx = await b.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
  await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
  const page = await ctx.newPage()
  const problems = []
  page.on('pageerror', (e) => problems.push(`pageerror: ${e}`))

  const vms = await (await fetch(`${BASE}/api/v1/vms`, { headers: { Cookie: `astyrz_session=${TOKEN}` } })).json()
  const vm = vms.vms[0]

  await page.goto(`${BASE}/servers/${vm.id}/power`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2200)

  // Force stop opens a confirmation; the dialog must disappear the moment we confirm.
  await page.locator('button').filter({ hasText: /^Force stop/ }).first().click()
  await page.waitForTimeout(600)
  const openBefore = await page.locator('[role=dialog]').count()
  await page.locator('[role=dialog] button').filter({ hasText: /Force stop/ }).last().click()
  await page.waitForTimeout(700)
  const openAfter = await page.locator('[role=dialog]').count()
  console.log('force-stop dialog before:', openBefore, 'after confirm:', openAfter)
  if (openBefore === 0) problems.push('force stop dialog did not open')
  if (openAfter !== 0) problems.push('force stop dialog stayed open after confirm')

  // Wait for the VM to go down, then bring it back so the fixture stays usable.
  for (let i = 0; i < 20; i++) {
    await page.waitForTimeout(700)
    const t = await page.evaluate(() => document.body.innerText)
    if (/STOPPED/.test(t)) break
  }
  await page.locator('button').filter({ hasText: /^Start/ }).first().click()
  await page.waitForTimeout(1500)
  const afterStart = await page.locator('[role=dialog]').count()
  if (afterStart !== 0) problems.push('start left a dialog open')
  console.log(problems.length ? problems.join('\n') : 'PASS: dialogs close immediately on confirm')
  await b.close()
  process.exit(problems.length ? 1 : 0)
})()
