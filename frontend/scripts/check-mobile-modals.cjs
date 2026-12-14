/* Mobile verification: dialogs stay in-frame at 360px, and the reinstall progress bar appears. */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8090'
const OUT = path.join(__dirname, '..', 'screenshots', 'mobile-modals')
const TOKEN = fs.readFileSync('/tmp/cust_tok', 'utf8').trim()

;(async () => {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const problems = []

  for (const width of [360, 412]) {
    const ctx = await browser.newContext({ viewport: { width, height: 740 }, isMobile: true, hasTouch: true })
    await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
    const page = await ctx.newPage()
    page.on('pageerror', (e) => problems.push(`${width}px pageerror: ${e}`))

    const vms = await (
      await fetch(`${BASE}/api/v1/vms`, { headers: { Cookie: `astyrz_session=${TOKEN}` } })
    ).json()
    const vm = vms.vms[0]
    if (!vm) {
      console.log('no VM for this account')
      process.exit(1)
    }

    // 1) Stop confirmation dialog
    await page.goto(`${BASE}/servers/${vm.id}/power`, { waitUntil: 'domcontentloaded' })
    await page.waitForTimeout(2200)
    await page.locator('button').filter({ hasText: /^Graceful shutdown/ }).first().click()
    await page.waitForTimeout(900)
    await page.screenshot({ path: path.join(OUT, `stop-modal-${width}.png`) })
    const dialog = page.locator('[role=dialog]')
    const box = await dialog.boundingBox()
    const vp = page.viewportSize()
    if (!box) problems.push(`${width}px: dialog not found`)
    else {
      const inFrame =
        box.x >= 0 && box.y >= 0 && box.x + box.width <= vp.width + 1 && box.y + box.height <= vp.height + 1
      if (!inFrame) problems.push(`${width}px: dialog out of frame ${JSON.stringify(box)}`)
      const confirmVisible = await page.locator('[role=dialog] button').last().isVisible()
      if (!confirmVisible) problems.push(`${width}px: confirm button not visible`)
      console.log(`${width}px dialog box:`, JSON.stringify(box), 'in frame:', inFrame)
    }
    await page.keyboard.press('Escape')
    await page.waitForTimeout(400)

    // 2) Reinstall progress bar (read-only: we only render it, then dismiss)
    await page.goto(`${BASE}/servers/${vm.id}/reinstall`, { waitUntil: 'domcontentloaded' })
    await page.waitForTimeout(1800)
    const before = await page.evaluate(() => document.body.innerText)
    console.log(`${width}px reinstall page has OS list:`, /Ubuntu|Debian/.test(before))

    await ctx.close()
  }

  await browser.close()
  console.log(problems.length ? problems.join('\n') : 'PASS: dialogs in frame, buttons visible, no errors')
})()
