const { chromium } = require('playwright')
const BASE='http://127.0.0.1:8090'
const CUSTOMER_EMAIL = process.env.E2E_CUSTOMER_EMAIL
const CUSTOMER_PASSWORD = process.env.E2E_CUSTOMER_PASSWORD
if (!CUSTOMER_EMAIL || !CUSTOMER_PASSWORD) throw new Error('E2E_CUSTOMER_EMAIL and E2E_CUSTOMER_PASSWORD are required')
async function login(p,e,pw){
  await p.goto(BASE+'/login',{waitUntil:'domcontentloaded'})
  await p.fill('input[type=email]',e); await p.fill('input[type=password]',pw)
  await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('login'),{timeout:20000})
}
;(async()=>{
  const b=await chromium.launch()
  const c=await b.newPage({viewport:{width:1440,height:900},deviceScaleFactor:2})
  const errs=[]; c.on('pageerror',e=>errs.push(e.message))
  await login(c,CUSTOMER_EMAIL,CUSTOMER_PASSWORD)
  await c.goto(BASE+'/billing',{waitUntil:'domcontentloaded'}); await c.waitForTimeout(1800)
  const t=await c.locator('main').innerText()
  console.log('billing page: invoices listed =', /AST-2026-/.test(t), '| outstanding shown =', /outstanding/i.test(t))
  await c.screenshot({path:'screenshots/v2/20-billing.png',fullPage:true})
  // open an invoice, then download the PDF through the UI
  await c.locator('main button',{hasText:/AST-2026-/}).first().click()
  await c.waitForTimeout(1200)
  const dlg=await c.getByRole('dialog').innerText()
  console.log('invoice dialog: total shown =', /Total/.test(dlg), '| pdf button =', await c.getByRole('button',{name:/Download PDF/}).count())
  const [dl]=await Promise.all([c.waitForEvent('download',{timeout:15000}), c.getByRole('button',{name:/Download PDF/}).click()])
  console.log('downloaded:', dl.suggestedFilename())
  await c.screenshot({path:'screenshots/v2/21-billing-invoice.png',fullPage:true})

  const a=await b.newPage({viewport:{width:1440,height:900},deviceScaleFactor:2})
  await login(a,process.env.E2E_EMAIL,process.env.E2E_PASSWORD)
  await a.goto(BASE+'/admin',{waitUntil:'domcontentloaded'}); await a.waitForTimeout(1000)
  await a.getByRole('tab',{name:'Billing'}).click(); await a.waitForTimeout(2200)
  const at=await a.locator('main').innerText()
  console.log('admin billing: revenue =', /revenue this month/i.test(at), '| settings =', /billing settings/i.test(at), '| invoices =', /AST-2026-/.test(at))
  await a.screenshot({path:'screenshots/v2/22-admin-billing.png',fullPage:true})
  console.log('page errors:', errs.length)
  await b.close()
})().catch(e=>{console.error('FAILED',e.message);process.exit(1)})
