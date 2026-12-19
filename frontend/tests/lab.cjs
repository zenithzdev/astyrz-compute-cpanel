/* Browser regression checks for the isolated audit lab.
 *
 * The runner supplies a synthetic account and an ephemeral panel URL. This file deliberately
 * does not print credentials, response bodies, cookies, or screenshots.
 */
const { chromium } = require('playwright')
const { randomBytes } = require('node:crypto')

const base = process.env.PANEL_LAB_URL
const email = process.env.PANEL_LAB_USER
const password = process.env.PANEL_LAB_PASSWORD

if (!base || !/^http:\/\/127\.0\.0\.1:\d+$/.test(base) || !email?.endsWith('@example.invalid') || !password) {
  throw new Error('Run the isolated panel lab with synthetic identities on loopback')
}

let stage = 'launch'
function check(value, name) {
  if (!value) throw new Error(`check: ${name}`)
}

async function layout(page, name) {
  await page.evaluate(() => document.fonts.ready)
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)
  check(overflow <= 1, `${name} overflows by ${overflow}px at ${page.viewportSize().width}px`)
  check(await page.locator('main').count() === 1, `${name} main landmark`)
}

async function signIn(page, user, pw) {
  const actor = stage
  stage = actor + ' login form'
  await page.goto(`${base}/login`, { waitUntil: 'domcontentloaded' })
  await page.getByRole('heading', { name: 'Sign in' }).waitFor()
  await layout(page, 'login')
  await page.getByLabel('Email', {exact: true}).fill(user)
  await page.getByLabel('Password', {exact: true}).fill(pw)
  stage = actor + ' login submission'
  const response = page.waitForResponse(r => new URL(r.url()).pathname === '/api/v1/auth/login')
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()
  const result = await response
  check(result.ok(), `sign-in HTTP ${result.status()}`)
  stage = actor + ' dashboard redirect'
  await page.waitForURL(url => url.pathname === '/')
  stage = actor + ' first server'
  await page.locator('main article').first().waitFor()
  stage = actor
}

async function main() {
  const browser = await chromium.launch({ headless: true })
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } })
  page.setDefaultTimeout(10000)
  let details = 0, inventory = 0, errors = 0, charts = 0
  page.on('pageerror', () => errors++)
  page.on('response', r => { if (r.status() >= 500) errors++ })
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname
    if (path.startsWith('/api/v1/vms/')) details++
    if (path === '/api/v1/vms') inventory++
    if (path.startsWith('/assets/charts-')) charts++
  })

  try {
    stage = 'desktop sign-in'
    await signIn(page, email, password)
    const initial = await page.evaluate(async () => {
      const html = await fetch('/')
      const js = await fetch(document.querySelector('script[src*="/assets/index-"]').src)
      return {html:html.headers.get('cache-control'),csp:html.headers.get('content-security-policy'),
        cache:js.headers.get('cache-control'),encoding:js.headers.get('content-encoding')}
    })
    check(initial.csp?.includes("frame-ancestors 'none'") && initial.html === 'no-cache', 'HTML headers')
    check(initial.cache?.includes('immutable') && initial.encoding, 'compressed immutable assets')
    await page.getByRole('heading', {name:'Fleet overview'}).waitFor()
    check(details === 0 && charts === 0, 'dashboard requested a detail or charts')
    await layout(page, 'dashboard')
    stage = 'inventory'
    inventory = 0
    await page.goto(`${base}/servers`)
    await page.locator('article').nth(11).waitFor()
    check(inventory === 1 && details === 0, 'inventory request count')
    const firstPage = await page.locator('article a').first().getAttribute('href')
    await page.getByRole('button', {name:'Next',exact:true}).click()
    await page.getByText('Page 2 of 10').waitFor()
    check(firstPage !== await page.locator('article a').first().getAttribute('href'), 'pagination did not advance')
    const search = page.getByRole('searchbox', {name:'Search inventory'})
    await search.fill('lab-110')
    await page.getByText('1 server matching your search').waitFor()
    check(await page.locator('article').count() === 1, 'search mismatch')
    stage = 'keyboard dialog'
    const stop = page.getByRole('button', {name:'Stop', exact:true})
    await stop.click()
    await page.getByRole('dialog').waitFor()
    await page.keyboard.press('Shift+Tab')
    check(await page.evaluate(() => !!document.activeElement.closest('[role="dialog"]')), 'dialog focus escaped')
    await page.keyboard.press('Escape')
    await page.getByRole('dialog').waitFor({state:'hidden'})
    check(await stop.evaluate(el => el === document.activeElement), 'dialog trigger focus')
    await search.fill('no-match')
    await page.getByText('No matching servers').waitFor()
    await page.getByRole('button', {name:'Clear search'}).click()
    await page.locator('article').nth(11).waitFor()
    check(details === 0, 'per-VM request fan-out')
    console.log('PASS dashboard and inventory: one inventory request, zero detail requests, no chart preload; search, paging and dialog focus')

    stage = 'activity'
    await page.goto(`${base}/activity`)
    await page.getByRole('heading', { name: 'Activity' }).waitFor()
    await page.getByRole('button', {name:'Next', exact:true}).click()
    await page.getByText('Page 2', {exact:true}).waitFor()
    check(await page.locator('time').count()===5, 'activity page count')

    for (const [path, heading] of [['/account','Account settings'], ['/support','Support'], ['/billing','Billing'],
      ['/admin','Administration'], ['/servers','All servers'], ['/','Fleet overview'], [firstPage, 'lab-1']]) {
      stage = heading
      await page.goto(base + path)
      await page.getByRole('heading',{name:heading,exact:true}).first().waitFor()
      if (path === '/account') {
        await page.getByRole('tab', {name:'Security'}).focus()
        await page.keyboard.press('ArrowRight')
        check(await page.getByRole('tab',{name:'API tokens'}).getAttribute('aria-selected') === 'true','tab keyboard')
      }
      if (path === '/servers') await page.locator('article').nth(11).waitFor()
      if (path === firstPage) await page.getByText(/Live status unavailable/).waitFor()
      for (const width of [1280,768,390,320]) {
        await page.setViewportSize({width,height:844})
        await layout(page, heading)
      }
    }
    stage = 'navigation drawer'
    await page.getByRole('button', {name:'Open navigation'}).click()
    await page.getByRole('dialog', {name:'Navigation'}).waitFor()
    await page.keyboard.press('Escape')
    await page.getByRole('dialog').waitFor({state:'hidden'})

    const focus = await page.evaluate(() => {
      const target = document.querySelector('main')
      target?.focus()
      return document.activeElement === target
    })
    check(focus, 'main content focus')
    check(errors === 0, 'uncaught exception or server error')
    console.log('PASS activity pagination, keyboard tabs, drawer, offline VM and 7 pages at widths 1280/768/390/320')
    if (process.env.PANEL_LAB_CUSTOMER) {
      stage = 'customer'
      const customerContext = await browser.newContext({viewport:{width:390,height:844},reducedMotion:'reduce'})
      const client = await customerContext.newPage()
      client.setDefaultTimeout(10000)
      client.on('pageerror', () => errors++)
      await signIn(client, process.env.PANEL_LAB_CUSTOMER, process.env.PANEL_LAB_CUSTOMER_PASSWORD)
      check(await client.locator('article').count()===1,'customer inventory')
      const mail = await customerContext.newPage()
      mail.setDefaultTimeout(10000)
      stage = 'mail verification'
      await mail.goto(`${base}/verify-email#token=${process.env.PANEL_LAB_VERIFY}`)
      await mail.getByRole('button',{name:'Confirm email address'}).click()
      await mail.getByText('Email verified').waitFor()
      check(mail.url()===base+'/verify-email','verification history')
      stage = 'legacy reset link'
      await mail.goto(`${base}/reset-password?token=legacy-placeholder`)
      await mail.getByPlaceholder('New password').waitFor()
      check(mail.url()===base+'/reset-password','legacy reset history')
      stage = 'customer snapshot'
      const snapshot = await client.evaluate(() => new Promise(resolve => {
        const ws = new WebSocket('ws://' + location.host + '/api/v1/ws')
        window.panelTestClosed = new Promise(done => { ws.onclose = () => done(true) })
        const timer = setTimeout(() => resolve(false),5000)
        ws.onmessage = event => {
          const frame = JSON.parse(event.data)
          clearTimeout(timer)
          resolve(frame.type === 'snapshot' && frame.vms.length === 1 && frame.nodes.length === 0)
        }
      }))
      check(snapshot,'customer WebSocket tenant snapshot')
      stage = 'password reset'
      await mail.goto(`${base}/reset-password#token=${process.env.PANEL_LAB_RESET}`)
      const replacement = randomBytes(24).toString('base64url') + '!1xB'
      await mail.getByPlaceholder('New password').fill(replacement)
      await mail.getByPlaceholder('Repeat the password').fill(replacement)
      check(mail.url()===base+'/reset-password','fragment reset history')
      await mail.getByRole('button',{name:'Update password'}).click()
      await mail.getByRole('heading', {name:'Password updated'}).waitFor()
      stage = 'revocation'
      check(await client.evaluate(() => Promise.race([window.panelTestClosed, new Promise(done => setTimeout(() => done(false),20000))])), 'WebSocket stayed open after reset')
      await signIn(mail,process.env.PANEL_LAB_CUSTOMER,replacement)
      check(errors===0,'customer browser error')
      console.log('PASS customer snapshot isolation, mail history, reset, socket revocation and sign-in with new password')
    }
  } finally {
    await browser.close()
  }
}

main().catch((error) => {
  // Playwright call logs may include input values, cookies and links.
  console.error('Browser regression failed at ' + stage + (error?.message?.startsWith('check:') ? ': ' + error.message : ''))
  process.exitCode = 1
})
