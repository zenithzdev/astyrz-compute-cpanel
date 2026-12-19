const { chromium } = require('playwright')
const BASE='http://127.0.0.1:8090'
const CUSTOMER_EMAIL = process.env.E2E_CUSTOMER_EMAIL
const CUSTOMER_PASSWORD = process.env.E2E_CUSTOMER_PASSWORD
if (!CUSTOMER_EMAIL || !CUSTOMER_PASSWORD) throw new Error('E2E_CUSTOMER_EMAIL and E2E_CUSTOMER_PASSWORD are required')
async function login(p, email, pw) {
  await p.goto(BASE+'/login', { waitUntil: 'domcontentloaded' })
  await p.fill('input[type=email]', email); await p.fill('input[type=password]', pw)
  await p.click('button[type=submit]')
  await p.waitForURL(u => !u.pathname.includes('login'), { timeout: 20000 })
}
;(async () => {
  const b = await chromium.launch()
  const c = await b.newPage({ viewport:{width:1440,height:900}, deviceScaleFactor:2 })
  const errs=[]; c.on('pageerror', e=>errs.push(e.message))
  await login(c, CUSTOMER_EMAIL, CUSTOMER_PASSWORD)
  await c.goto(BASE+'/support', { waitUntil:'domcontentloaded' })
  await c.waitForTimeout(1600)
  console.log('ticket rows visible:', await c.locator('main button').filter({ hasText: /Network drops/ }).count())
  await c.locator('main button', { hasText: 'Network drops' }).first().click()
  await c.waitForTimeout(1200)
  await c.screenshot({ path:'screenshots/v2/15-support-thread.png', fullPage:true })
  // open a new ticket through the UI
  await c.getByRole('button', { name: /New ticket/ }).click()
  await c.waitForTimeout(500)
  await c.fill('input[placeholder="Short summary of the problem"]', 'Console disconnects after a minute')
  await c.fill('textarea[placeholder^="What happened"]', 'The VNC console drops with no message after about 60 seconds.')
  await c.locator('select').first().selectOption('technical')
  await c.getByRole('button', { name: 'Open ticket' }).click()
  await c.waitForTimeout(2000)
  const t = await c.locator('main').innerText()
  console.log('created via UI ->', t.includes('Console disconnects'))
  await c.screenshot({ path:'screenshots/v2/16-support-new.png', fullPage:true })
  console.log('customer page errors:', errs.length)

  // staff side
  const a = await b.newPage({ viewport:{width:1440,height:900}, deviceScaleFactor:2 })
  await login(a, process.env.E2E_EMAIL, process.env.E2E_PASSWORD)
  await a.goto(BASE+'/admin', { waitUntil:'domcontentloaded' })
  await a.waitForTimeout(1200)
  await a.getByRole('tab', { name: 'Tickets' }).click()
  await a.waitForTimeout(1800)
  await a.screenshot({ path:'screenshots/v2/17-admin-tickets.png', fullPage:true })
  const adminText = await a.locator('main').innerText()
  console.log('admin sees customer queue:', adminText.includes(CUSTOMER_EMAIL), '| rows:', await a.locator('main button').count())
  await b.close()
})().catch(e => { console.error('FAILED', e.message); process.exit(1) })
