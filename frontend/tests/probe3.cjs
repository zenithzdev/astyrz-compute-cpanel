const { chromium } = require('playwright')
const BASE='https://cpanel.astyrz.com'
;(async()=>{
 const b=await chromium.launch(); const ctx=await b.newContext({viewport:{width:390,height:844}}); const p=await ctx.newPage()
 await p.goto(`${BASE}/login`,{waitUntil:'domcontentloaded'})
 await p.fill('input[type=email]',process.env.E2E_EMAIL); await p.fill('input[type=password]',process.env.E2E_PASSWORD)
 await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('/login'),{timeout:20000})
 await p.goto(`${BASE}/admin`,{waitUntil:'domcontentloaded'}); await p.waitForTimeout(1200)
 console.log(await p.evaluate(()=>{
   const root=document.querySelector('main .space-y-5')
   const out=[]
   const walk=(el,d)=>{
     const r=el.getBoundingClientRect()
     if(r.width>360 && d<=4) out.push(`${' '.repeat(d)}${el.tagName} w=${Math.round(r.width)} ${(el.className||'').toString().slice(0,50)}`)
     for(const c of el.children) walk(c,d+1)
   }
   walk(root,0)
   return out.slice(0,14).join('\n')
 }))
 await b.close()
})()
