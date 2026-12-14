const { chromium } = require('playwright')
const BASE='https://cpanel.astyrz.com'
;(async()=>{
 const b=await chromium.launch(); const ctx=await b.newContext({viewport:{width:390,height:844}}); const p=await ctx.newPage()
 await p.goto(`${BASE}/login`,{waitUntil:'domcontentloaded'})
 await p.fill('input[type=email]',process.env.E2E_EMAIL); await p.fill('input[type=password]',process.env.E2E_PASSWORD)
 await p.click('button[type=submit]'); await p.waitForURL(u=>!u.pathname.includes('/login'),{timeout:20000})
 await p.goto(`${BASE}/admin`,{waitUntil:'domcontentloaded'}); await p.waitForTimeout(1200)
 console.log(await p.evaluate(()=>{
   const col=document.querySelector('.flex.min-w-0.flex-1.flex-col')
   const lines=[]
   for (const child of [...col.children]) {
     const prev=child.style.display
     child.style.display='none'
     const w1=document.documentElement.scrollWidth
     child.style.display=prev
     lines.push(`${child.tagName}.${(child.className||'').toString().split(' ').slice(0,2).join('.')} -> doc ${w1}`)
   }
   return `doc before ${document.documentElement.scrollWidth}\n`+lines.join('\n')
 }))
 await b.close()
})()
