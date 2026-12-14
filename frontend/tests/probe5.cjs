const { chromium } = require('playwright')
const BASE='https://cpanel.astyrz.com'
;(async()=>{
 const b=await chromium.launch(); const ctx=await b.newContext({viewport:{width:390,height:844}}); const p=await ctx.newPage()
 await p.goto(`${BASE}/login`,{waitUntil:'domcontentloaded'})
 await p.fill('input[type=email]',process.env.E2E_EMAIL); await p.fill('input[type=password]',process.env.E2E_PASSWORD)
 await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('/login'),{timeout:20000})
 await p.goto(`${BASE}/admin`,{waitUntil:'domcontentloaded'}); await p.waitForTimeout(1200)
 console.log(await p.evaluate(()=>{
   const out=[]
   document.querySelectorAll('main *').forEach(el=>{
     const cs=getComputedStyle(el)
     if (cs.overflowX==='auto'||cs.overflowX==='scroll'||cs.overflowX==='hidden'||cs.overflowX==='clip') return
     if (el.scrollWidth > el.clientWidth + 2 && el.clientWidth > 50)
       out.push(`${el.tagName} w=${el.clientWidth} sw=${el.scrollWidth} ${(el.className||'').toString().slice(0,64)}`)
   })
   return out.slice(0,8).join('\n') || 'none'
 }))
 await b.close()
})()
