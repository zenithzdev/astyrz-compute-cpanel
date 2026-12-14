const { chromium } = require('playwright')
;(async () => {
  const b = await chromium.launch()
  for (const acct of (process.env.ACCOUNTS ? JSON.parse(process.env.ACCOUNTS) : [])) {
    const p = await b.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
    const errs = []
    p.on('pageerror', e => errs.push(e.message))
    await p.goto('https://cpanel.astyrz.com/login', { waitUntil: 'domcontentloaded' })
    await p.fill('input[type=email]', acct.email)
    await p.fill('input[type=password]', acct.password)
    await p.click('button[type=submit]')
    try {
      await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 20000 })
    } catch {
      console.log('LOGIN FAILED', acct.email); await p.close(); continue
    }
    await p.goto('https://cpanel.astyrz.com/servers', { waitUntil: 'domcontentloaded' })
    await p.waitForTimeout(1800)
    const names = await p.$$eval('main a[href^="/servers/"] > div > div > div > div > div:first-child', els => els.map(e => e.textContent.trim()))
    const adminLink = await p.locator('a[href="/admin"]').count()
    console.log(`${acct.email} -> signed in, sees ${names.length} server(s), admin nav present: ${adminLink > 0}, page errors: ${errs.length}`)
    if (acct.email.startsWith('rivernode')) await p.screenshot({ path: 'screenshots/v2/11-customer-rivernode.png', fullPage: true })
    await p.close()
  }
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
