const { chromium } = require('playwright')
const BASE='https://cpanel.astyrz.com'
;(async()=>{
 const b=await chromium.launch()
 for (const w of [390, 834]) {
  const ctx=await b.newContext({viewport:{width:w,height:900}}); const p=await ctx.newPage()
  await p.goto(`${BASE}/login`,{waitUntil:'domcontentloaded'})
  await p.fill('input[type=email]',process.env.CUST_EMAIL); await p.fill('input[type=password]',process.env.CUST_PASSWORD)
  await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('/login'),{timeout:20000})
  await p.goto(`${BASE}/servers`,{waitUntil:'domcontentloaded'})
  const href=await p.locator('a[href^="/servers/"]').first().getAttribute('href')
  for (const s of ['','firewall','credentials']) {
    await p.goto(`${BASE}${href}${s?'/'+s:''}`,{waitUntil:'domcontentloaded'}); await p.waitForTimeout(700)
    const o=await p.evaluate(()=>document.documentElement.scrollWidth-innerWidth)
    console.log(`${w}px ${(s||'overview').padEnd(11)} overflow=${o}`)
  }
  if (w===390) await p.screenshot({path:'screenshots/v2/section-mobile-nav.png',fullPage:true})
  await ctx.close()
 }
 await b.close()
})()
