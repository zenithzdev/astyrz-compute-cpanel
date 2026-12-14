/* Screenshots for the multi-OS reinstall surfaces: admin OS images + customer reinstall. */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8090'
const OUT = path.join(__dirname, '..', 'screenshots', 'reinstall-v4')
const TOKEN = fs.readFileSync('/tmp/astyrz_shot_token', 'utf8').match(/TOK=(\S+)/)[1]

;(async () => {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const problems = []

  const res = await fetch(`${BASE}/api/v1/vms`, { headers: { Cookie: `astyrz_session=${TOKEN}` } })
  const vms = (await res.json()).vms || []
  const vmId = process.env.VMID || (vms[0] && vms[0].id)

  async function shoot(viewport, tag) {
    const ctx = await browser.newContext({ viewport, deviceScaleFactor: 1 })
    const page = await ctx.newPage()
    page.on('console', (m) => m.type() === 'error' && problems.push(`${tag} console: ${m.text()}`))
    page.on('pageerror', (e) => problems.push(`${tag} pageerror: ${e}`))
    await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])

    // admin → OS images
    await page.goto(`${BASE}/admin`, { waitUntil: 'domcontentloaded' })
    await page.locator('[role=tablist] button', { hasText: 'OS images' }).first().click()
    await page.waitForTimeout(1200)
    await page.screenshot({ path: path.join(OUT, `admin-os-images-${tag}.png`), fullPage: true })
    const adminOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    )
    if (adminOverflow > 1) problems.push(`${tag} /admin OS images: ${adminOverflow}px overflow`)

    // customer → server reinstall tab
    if (vmId) {
      await page.goto(`${BASE}/servers/${vmId}/reinstall`, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(1200)
      await page.screenshot({ path: path.join(OUT, `reinstall-${tag}.png`), fullPage: true })
      const ov = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
      if (ov > 1) problems.push(`${tag} reinstall: ${ov}px overflow`)
    }
    await ctx.close()
  }

  await shoot({ width: 1440, height: 900 }, 'desktop')
  await shoot({ width: 412, height: 915 }, 'mobile-412')
  await shoot({ width: 360, height: 800 }, 'mobile-360')

  await browser.close()
  console.log(problems.length ? problems.join('\n') : 'no console errors, no horizontal overflow')
})()
