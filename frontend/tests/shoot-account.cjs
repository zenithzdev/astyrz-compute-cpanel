const { chromium } = require('playwright')
;(async () => {
  const b = await chromium.launch()
  const p = await b.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 })
  await p.goto('http://127.0.0.1:8090/login', { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', process.env.EMAIL)
  await p.fill('input[type=password]', process.env.PASSWORD)
  await p.click('button[type=submit]')
  await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 15000 })
  await p.goto('http://127.0.0.1:8090/account', { waitUntil: 'domcontentloaded' })
  await p.waitForTimeout(1600)
  await p.screenshot({ path: 'screenshots/v2/08-account.png', fullPage: true })
  // open the 2FA dialog to prove it renders as a real dialog, not window.prompt
  const btn = p.getByRole('button', { name: /disable 2fa/i })
  if (await btn.count()) {
    await btn.first().click()
    await p.waitForTimeout(500)
    await p.screenshot({ path: 'screenshots/v2/09-account-2fa-dialog.png' })
    console.log('dialog open:', await p.getByRole('dialog').count())
  } else {
    console.log('2fa not enabled on this account; dialog not exercised')
  }
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
