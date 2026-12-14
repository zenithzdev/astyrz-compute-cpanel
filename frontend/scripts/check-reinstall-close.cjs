/* Verifies the reinstall confirm dialog closes on submit, and the floating bar takes over. */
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

  await page.goto(`${BASE}/servers/${vm.id}/reinstall`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2200)

  await page.locator('button').filter({ hasText: /Ubuntu 24\.04/ }).first().click()
  await page.locator('button').filter({ hasText: /Reinstall this server/ }).first().click()
  await page.waitForTimeout(700)
  const dialogBefore = await page.locator('[role=dialog]').count()
  await page.locator('[role=dialog] input').first().fill(vm.hostname || vm.name)
  await page.locator('button').filter({ hasText: /Destroy and reinstall/ }).first().click()

  // Dialog must disappear quickly once the operation is accepted.
  let dialogAfter = 1
  for (let i = 0; i < 12; i++) {
    await page.waitForTimeout(500)
    dialogAfter = await page.locator('[role=dialog]').count()
    if (dialogAfter === 0) break
  }
  const body = await page.evaluate(() => document.body.innerText)
  const barVisible = /Reinstalling |\d+%/.test(body)

  console.log('dialog before click:', dialogBefore, '| after click:', dialogAfter)
  console.log('floating progress visible:', barVisible)
  if (dialogBefore === 0) problems.push('confirm dialog never opened')
  if (dialogAfter !== 0) problems.push('confirm dialog did not close after submit')
  if (!barVisible) problems.push('floating progress bar not shown')
  console.log(problems.length ? problems.join('\n') : 'PASS: dialog closes on submit, progress bar shows')
  await b.close()
  process.exit(problems.length ? 1 : 0)
})()
