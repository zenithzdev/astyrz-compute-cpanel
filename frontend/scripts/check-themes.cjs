/* Theme verification: screenshots in both modes + a WCAG contrast audit of real rendered
   text/badge pairs. Usage: node scripts/check-themes.cjs */
const { chromium } = require('playwright')
const fs = require('fs')
const path = require('path')

const BASE = 'http://127.0.0.1:8090'
const OUT = path.join(__dirname, '..', 'screenshots', 'themes')
const TOKEN = fs.readFileSync('/tmp/astyrz_shot_token', 'utf8').match(/TOK=(\S+)/)[1]

const ROUTES = [
  ['/', 'dashboard'],
  ['/servers', 'servers'],
  ['/admin', 'admin'],
  ['/account', 'account'],
]

function srgb(c) {
  c /= 255
  return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4)
}
function lum([r, g, b]) {
  return 0.2126 * srgb(r) + 0.7152 * srgb(g) + 0.0722 * srgb(b)
}
function ratio(a, b) {
  const [l1, l2] = [lum(a), lum(b)].sort((x, y) => y - x)
  return (l1 + 0.05) / (l2 + 0.05)
}
const parse = (s) => (s.match(/\d+(\.\d+)?/g) || []).slice(0, 3).map(Number)

;(async () => {
  fs.mkdirSync(OUT, { recursive: true })
  const browser = await chromium.launch()
  const problems = []

  for (const theme of ['dark', 'light']) {
    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
    await ctx.addCookies([{ name: 'astyrz_session', value: TOKEN, url: BASE }])
    await ctx.addInitScript((t) => {
      if (t === 'default') return
      localStorage.setItem('astyrz-theme', t)
    }, theme)
    const page = await ctx.newPage()
    page.on('pageerror', (e) => problems.push(`${theme} pageerror: ${e}`))

    for (const [route, name] of ROUTES) {
      await page.goto(`${BASE}${route}`, { waitUntil: 'domcontentloaded' })
      await page.waitForTimeout(2200)
      await page.screenshot({ path: path.join(OUT, `${name}-${theme}.png`), fullPage: false })

      const applied = await page.evaluate(() => document.documentElement.dataset.theme)
      if (applied !== theme) problems.push(`${theme} ${route}: theme is ${applied}`)

      // Audit the most important text colours against the surface behind them.
      const samples = await page.evaluate(() => {
        const out = []
        const walk = (el) => {
          for (const node of el.querySelectorAll('*')) {
            const text = node.textContent?.trim() || ''
            if (!text || node.children.length > 0) continue
            const cs = getComputedStyle(node)
            if (cs.visibility === 'hidden' || cs.display === 'none' || Number(cs.opacity) < 0.9) continue
            // Composite every semi-transparent layer down to the first opaque one.
            const layers = []
            let bgEl = node
            while (bgEl) {
              const b = getComputedStyle(bgEl).backgroundColor
              const m = (b.match(/[\d.]+/g) || []).map(Number)
              if (m.length >= 3) {
                const a = m.length >= 4 ? m[3] : 1
                if (a > 0) layers.push([m[0], m[1], m[2], a])
                if (a >= 1) break
              }
              bgEl = bgEl.parentElement
            }
            let rgb = [9, 9, 12]
            for (let i = layers.length - 1; i >= 0; i--) {
              const [r, g, b, a] = layers[i]
              rgb = [
                Math.round(r * a + rgb[0] * (1 - a)),
                Math.round(g * a + rgb[1] * (1 - a)),
                Math.round(b * a + rgb[2] * (1 - a)),
              ]
            }
            out.push({
              cls: node.className && typeof node.className === 'string' ? node.className.slice(0, 90) : '',
              color: cs.color,
              bg: `rgb(${rgb.join(',')})`,
              size: parseFloat(cs.fontSize),
              text: text.slice(0, 32),
            })
          }
        }
        walk(document.body)
        return out.slice(0, 400)
      })

      for (const s of samples) {
        const fg = parse(s.color)
        const bg = parse(s.bg)
        if (fg.length < 3 || bg.length < 3) continue
        const r = ratio(fg, bg)
        const min = s.size >= 18 ? 3 : 4.5
        if (r < min) {
          problems.push(
            `${theme} ${route}: contrast ${r.toFixed(2)} (need ${min}) "${s.text}" ${s.color} on ${s.bg} [${s.cls}]`,
          )
        }
      }
    }
    await ctx.close()
  }

  await browser.close()
  const uniq = [...new Set(problems)]
  console.log(uniq.length ? uniq.slice(0, 25).join('\n') : 'PASS: both themes applied, no contrast failures')
  console.log(`checked ${uniq.length} issues`)
  process.exit(uniq.length ? 1 : 0)
})()
