/* Proves the state badge flips by itself after a power action — no manual refresh.
   Usage: node check-live-state.cjs <vm-uuid> start|stop EXPECT */
const { chromium } = require('playwright')
const fs = require('fs')

const BASE = 'http://127.0.0.1:8090'
const TOKEN = fs.readFileSync('/tmp/astyrz_shot_token', 'utf8').match(/TOK=(\S+)/)[1]
const VM = process.argv[2]
const ACTION = process.argv[3] || 'start'
const EXPECT = process.argv[4] || 'RUNNING'

;(async () => {
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } })
  await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
  const page = await ctx.newPage()
  let polls = 0
  page.on('response', (r) => {
    if (/\/api\/v1\/vms\/[0-9a-f-]{36}$/.test(r.url())) polls++
  })

  await page.goto(`${BASE}/servers/${VM}`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(2500)
  const text = () => page.evaluate(() => document.body.innerText)
  const before = await text()
  console.log('before:', /RUNNING/.test(before) ? 'RUNNING' : /STOPPED/.test(before) ? 'STOPPED' : 'unknown')

  // Power section holds the action buttons.
  await page.goto(`${BASE}/servers/${VM}/power`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1500)
  await page
    .locator('button')
    .filter({ hasText: ACTION === 'start' ? /^Start/ : /^Graceful shutdown/ })
    .first()
    .click()

  // Shutdown/reboot ask for confirmation in a dialog.
  if (ACTION !== 'start') {
    await page.waitForTimeout(600)
    await page.locator('button').filter({ hasText: /^Graceful shutdown/ }).last().click()
  }

  const t0 = Date.now()
  let seen = 'unknown'
  for (let i = 0; i < 110; i++) {
    await page.waitForTimeout(750)
    const t = await text()
    seen = /RUNNING/.test(t) ? 'RUNNING' : /STOPPED/.test(t) ? 'STOPPED' : 'unknown'
    if (seen === EXPECT) break
  }
  const secs = ((Date.now() - t0) / 1000).toFixed(1)
  const url = page.url()
  console.log(seen === EXPECT
    ? `PASS: badge became ${EXPECT} in ${secs}s with no reload (state polls: ${polls})`
    : `FAIL: badge stuck at ${seen} after ${secs}s (polls: ${polls})`)
  console.log('no navigation happened:', url.includes('/power') ? 'yes' : `NO (${url})`)
  await browser.close()
  process.exit(seen === EXPECT ? 0 : 1)
})()
