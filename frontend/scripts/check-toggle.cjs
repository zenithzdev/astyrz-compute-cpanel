const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')
const BASE = 'http://127.0.0.1:8090'
const OUT = path.join(__dirname, '..', 'screenshots', 'themes')
const TOKEN = fs.readFileSync('/tmp/astyrz_shot_token', 'utf8').match(/TOK=(\S+)/)[1]

;(async () => {
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 412, height: 915 } })
  await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
  const page = await ctx.newPage()
  const errs = []
  page.on('pageerror', (e) => errs.push(String(e)))

  await page.goto(`${BASE}/`, { waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1800)
  console.log('default theme:', await page.evaluate(() => document.documentElement.dataset.theme))
  await page.screenshot({ path: path.join(OUT, 'mobile-dark.png'), fullPage: false })

  const overflowDark = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
  await page.getByRole('button', { name: /Switch to light theme/ }).click()
  await page.waitForTimeout(600)
  console.log('after toggle:', await page.evaluate(() => document.documentElement.dataset.theme))
  await page.screenshot({ path: path.join(OUT, 'mobile-light.png'), fullPage: false })

  await page.reload({ waitUntil: 'domcontentloaded' })
  await page.waitForTimeout(1500)
  console.log('persisted after reload:', await page.evaluate(() => document.documentElement.dataset.theme))

  // back to dark (the product default) and confirm the choice sticks
  await page.getByRole('button', { name: /Switch to dark theme/ }).click()
  await page.waitForTimeout(600)
  const overflowLight = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
  console.log('overflow dark/light:', overflowDark, overflowLight, '| errors:', errs.length)
  await browser.close()
})()
