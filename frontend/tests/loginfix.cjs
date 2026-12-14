const { chromium } = require('playwright')
;(async () => {
  const b = await chromium.launch()
  const ctx = await b.newContext()
  // plant the exact condition that locked everyone out: a revoked session cookie
  await ctx.addCookies([{ name: 'astyrz_session', value: 'deadbeef'.repeat(8), domain: 'cpanel.astyrz.com', path: '/', secure: true, httpOnly: true, sameSite: 'Lax' }])
  const p = await ctx.newPage()
  const errs = []; p.on('pageerror', e => errs.push(e.message))
  const api = []
  p.on('response', r => { if (r.url().includes('/auth/login')) api.push(r.status()) })
  await p.goto('https://cpanel.astyrz.com/login', { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', 'rivernode69@gmail.com')
  await p.fill('input[type=password]', '7P2fTPt6J2g2mgfPwBjeF7nH-HaAi21OoWnMsjEi_Rg-VLCa9b3TElzVgdXPjSP76vJmyzKvbldm3c4tZM9k_vI')
  await p.click('button[type=submit]')
  try {
    await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 20000 })
    console.log('login with stale cookie -> reached', new URL(p.url()).pathname, '| login API:', api.join(','))
  } catch {
    console.log('STILL BLOCKED | login API:', api.join(','))
    const txt = await p.locator('body').innerText()
    console.log('page says:', txt.split('\n').filter(l => /CSRF|required/i.test(l)).slice(0,2).join(' | '))
  }
  console.log('page errors:', errs.length)
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
