import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function bridge(asyncBridge) {
  const host={id:'a'.repeat(32),host:'demo.example',port:22,username:'demo',label:'Demo',group:'',favorite:false}
  const fingerprint='SHA256:'+'A'.repeat(43)
  const events=[]
  const state=window.fixture={
    value:{version:1,hosts:[host],pins:{'demo.example:22':fingerprint},font:14,language:'system'},
    calls:[],events
  }
  function request(json) {
    const {op,id,value}=JSON.parse(json)
    const response={ok:true}
    if (op==='load') response.value=JSON.stringify(state.value)
    if (op==='save') state.value=JSON.parse(value)
    if (op==='poll') response.events=events.splice(0)
    if (op==='vaultInfo') response.kind='password'
    if (op==='probe') events.push({id,type:'fingerprint',fingerprint})
    if (['probe','input','close','connect','connectSaved'].includes(op)) state.calls.push(op)
    if (op==='connectSaved' || op==='connect') {
      state.id=id
      events.push({id,type:'ready'},{id,type:'output',data:btoa('line\r\n'.repeat(40)+'<b>archived</b>\r\n')})
    }
    return JSON.stringify(response)
  }
  if (asyncBridge) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,viewport:{width:320,height:568},isMobile:true,hasTouch:true})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',err=>errors.push(err.message))
    await page.addInitScript(bridge,locale==='en')
    const tap=s=>page.locator(s).tap()
    const wait=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const network=()=>page.evaluate(()=>window.fixture.calls)
    const event=name=>page.evaluate(name=>window.dispatchEvent(new Event(name)),name)
    const signIn=async()=>{
      await wait('.auth .saved-hint')
      await tap('.auth .primary')
      await wait('.term-head .live')
      await wait('.xterm-rows:has-text("archived")')
    }
    const disconnect=async()=>{
      await page.evaluate(()=>{
        const {events,id}=window.fixture
        events.push({type:'closed',id,reason:'network'})
      })
      await wait('.term-head .closed')
    }
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    await tap('.host-link')
    await signIn()
    await event('offline')
    await wait('.session-notice')
    await page.setViewportSize({width:320,height:240})
    assert(await page.locator('.session-notice').evaluate(n=>n.scrollWidth<=n.clientWidth))
    await event('online')
    await tap('.retry-session')
    await tap('.alert .subtle')
    await wait('.term-head .live')
    assert.deepEqual(await network(),['probe','connectSaved'])
    await tap('.retry-session')
    await tap('.alert .danger')
    await wait('.auth .saved-hint')
    assert.deepEqual(await network(),['probe','connectSaved','close','probe'])
    await signIn()
    await tap('.more-tools')
    await tap('.terminal-menu .previous-output')
    await wait('.session-output pre')
    assert.match(await page.textContent('.session-output pre'),/<b>archived<\/b>/)
    assert.equal(await page.locator('.session-output pre b').count(),0)
    await back()
    await disconnect()
    await event('online')
    await back()
    await back()
    await tap('.host-link')
    await page.setViewportSize({width:1100,height:700})
    await signIn()
    assert.equal(await page.locator('.side .session-link').count(),1)
    await tap('.term-head .previous-output')
    assert.equal((await page.textContent('.session-output pre')).match(/archived/g).length,2)
    await tap('.session-output .red')
    assert.equal(await page.locator('.previous-output').count(),0)
    assert(!JSON.stringify(await page.evaluate(()=>window.fixture.value)).includes('archived'))
    await page.evaluate(()=>{
      const now=Date.now
      try {
        Date.now=()=>now()-31000
        Object.defineProperty(document,'hidden',{value:true,configurable:true})
        document.dispatchEvent(new Event('visibilitychange'))
      } finally {
        delete document.hidden
        Date.now=now
      }
      document.dispatchEvent(new Event('visibilitychange'))
    })
    await tap('.session-notice .solo')
    assert.deepEqual(await network(),['probe','connectSaved','close','probe','connectSaved','probe','connectSaved'])
    await disconnect()
    await tap('.session-state button')
    await tap('.auth .segmented button:nth-child(2)')
    await page.fill('.auth input[type=text]','other')
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .primary')
    await wait('.term-head .live')
    assert.equal(await page.locator('.side .session-link').count(),2)
    assert.equal(await page.locator('.previous-output').count(),0)
    assert(!(await network()).includes('input'))
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'interruption, manual retry, isolated history and account separation passed')
  }
} finally { await browser.close() }
