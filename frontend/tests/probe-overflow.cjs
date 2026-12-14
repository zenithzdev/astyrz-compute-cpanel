const { chromium } = require('playwright')
const BASE='https://cpanel.astyrz.com'
;(async()=>{
 const b=await chromium.launch(); const ctx=await b.newContext({viewport:{width:390,height:844}}); const p=await ctx.newPage()
 await p.goto(`${BASE}/login`,{waitUntil:'domcontentloaded'})
 await p.fill('input[type=email]',process.env.E2E_EMAIL); await p.fill('input[type=password]',process.env.E2E_PASSWORD)
 await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('/login'),{timeout:20000})
 await p.goto(`${BASE}/admin`,{waitUntil:'domcontentloaded'}); await p.waitForTimeout(1500)
 const info = await p.evaluate(()=>{
   const vw = window.innerWidth, out=[]
   document.querySelectorAll('*').forEach(el=>{
     const r=el.getBoundingClientRect()
     if (r.right > vw + 1 && r.width > 0 && !el.closest('nav[aria-label="Sections"]') && !el.closest('nav[aria-label="Server sections"]')) out.push({tag:el.tagName, cls:(el.className||'').toString().slice(0,80), right:Math.round(r.right), w:Math.round(r.width)})
   })
   return {vw, doc: document.documentElement.scrollWidth, items: out.slice(0,8)}
 })
 console.log(JSON.stringify(info,null,1))
 await b.close()
})()
