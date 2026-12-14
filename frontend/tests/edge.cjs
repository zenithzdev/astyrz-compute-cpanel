const { chromium } = require('playwright')
const BASE = 'https://cpanel.astyrz.com'
;(async () => {
  const b = await chromium.launch()
  const ctx = await b.newContext({ ignoreHTTPSErrors: false })
  const p = await ctx.newPage()
  const errs = []
  p.on('console', m => { if (m.type() === 'error') errs.push(m.text()) })
  p.on('pageerror', e => errs.push('PAGEERROR ' + e.message))

  // 1. plain http must not serve the app
  const httpResp = await ctx.request.get('http://cpanel.astyrz.com/', { maxRedirects: 0 })
  console.log('http status:', httpResp.status(), '->', httpResp.headers()['location'])

  // 2. certificate is trusted by the browser
  await p.goto(BASE + '/login', { waitUntil: 'domcontentloaded' })
  const sec = await p.evaluate(() => ({ proto: location.protocol, secure: window.isSecureContext }))
  console.log('page:', JSON.stringify(sec))

  // 3. sign in over TLS
  await p.fill('input[type=email]', process.env.EMAIL)
  await p.fill('input[type=password]', process.env.PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 20000 })
  console.log('signed in at:', p.url())

  // 4. cookie flags
  const cookies = await ctx.cookies(BASE)
  for (const c of cookies) {
    console.log(`cookie ${c.name}: secure=${c.secure} httpOnly=${c.httpOnly} sameSite=${c.sameSite}`)
  }

  // 5. authenticated api call through the proxy
  const me = await p.evaluate(async () => {
    const r = await fetch('/api/v1/me', { credentials: 'include' })
    return { status: r.status }
  })
  console.log('GET /me:', JSON.stringify(me))

  // 6. CSRF must still be enforced behind the proxy: mutation with no token
  const csrf = await p.evaluate(async () => {
    const r = await fetch('/api/v1/me/sessions/00000000-0000-0000-0000-000000000000', {
      method: 'DELETE', credentials: 'include',
    })
    return { status: r.status }
  })
  console.log('DELETE without csrf:', JSON.stringify(csrf))

  // 7. console websocket route must be routed (401/400), not a proxy error
  const ws = await p.evaluate(async () => {
    const r = await fetch('/api/v1/ws', { credentials: 'include' })
    return { status: r.status }
  })
  console.log('GET /ws (no upgrade):', JSON.stringify(ws))

  await p.goto(BASE + '/servers', { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(2000)
  await p.screenshot({ path: 'screenshots/v2/10-https-servers.png', fullPage: true })

  console.log('console errors:', errs.length ? JSON.stringify(errs) : 'none')
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
