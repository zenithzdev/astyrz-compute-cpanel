const { chromium } = require('playwright')
const BASE='https://cpanel.astyrz.com'
;(async()=>{
 const b=await chromium.launch(); const ctx=await b.newContext({viewport:{width:390,height:844}}); const p=await ctx.newPage()
 await p.goto(`${BASE}/login`,{waitUntil:'domcontentloaded'})
 await p.fill('input[type=email]',process.env.E2E_EMAIL); await p.fill('input[type=password]',process.env.E2E_PASSWORD)
 await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('/login'),{timeout:20000})
 await p.goto(`${BASE}/admin`,{waitUntil:'domcontentloaded'}); await p.waitForTimeout(1200)
 console.log(await p.evaluate(()=>{
   const rows=[]
   const walk=(el,depth)=>{
     if(depth>6) return
     const sw=el.scrollWidth, cw=el.clientWidth
     if (sw > cw + 1) rows.push({d:depth, tag:el.tagName, cls:(el.className||'').toString().slice(0,60), sw, cw})
     for(const c of el.children) walk(c, depth+1)
   }
   walk(document.body,0)
   return JSON.stringify(rows.slice(3,18),null,1)
 }))
 await b.close()
})()
