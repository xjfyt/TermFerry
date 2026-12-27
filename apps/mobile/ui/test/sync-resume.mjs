// Exercise recovery from a transient error while the user is watching the
// sync summary. Keep real accounts, system browsers and network calls out.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(asyncBridge) {
  const local={version:1,hosts:[],snippets:[],resume:[],pins:{},font:14,language:'system'}
  const host={id:'a'.repeat(32),label:'Cached',host:'demo.example',port:22,username:'demo',group:'',favorite:false}
  const data={...local,hosts:[host]}
  const f=window.fixture={
    calls:[],busy:'',collisions:0,hold:false,offline:true,fault:null,deviceFault:null,lastSync:1710000000,
  }
  const request=json=>{
    const {op,action}=JSON.parse(json)
    const reply=fields=>JSON.stringify({ok:true,...fields})
    if (op==='load') return reply({value:JSON.stringify({...local,accountView:true})})
    if (op!=='sync') return reply({ok:false,error:'invalid'})
    if (action==='run' || action==='devices') {
      f.calls.push(action)
      if (f.busy) {
        f.collisions++
        return reply({ok:false,error:'busy'})
      }
      f.busy=action
      return reply({busy:true})
    }
    if (action!=='status') return reply({ok:false,error:'invalid'})
    if (f.busy) {
      if (f.hold) return reply({busy:true})
      f.deviceFault=f.busy==='devices'?'serverBusy':null
      if (f.busy==='run') f.fault=f.offline?'network':null
      if (!f.fault && !f.deviceFault) {
        f.lastSync++
        host.label='Updated'
      }
      f.busy=''
    }
    return reply({busy:false,loggedIn:true,approved:true,managed:true,delegated:true,
      server:'https://sync.example',name:'Example',deviceId:'b'.repeat(32),generation:1,
      data,identities:{},devices:[],pending:0,conflicts:0,skipped:0,lastSync:f.lastSync,fault:f.fault,deviceFault:f.deviceFault})
  }
  if (asyncBridge) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,asyncBridge] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:390,height:812}})
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    page.setDefaultTimeout(4000)
    await page.clock.install({time:new Date('2025-01-01T00:00:00Z')})
    await page.clock.pauseAt(new Date('2025-01-01T00:01:00Z'))
    await page.addInitScript(installBridge,asyncBridge)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=selector=>page.locator(selector).tap()
    const tick=ms=>page.clock.runFor(ms)
    const set=patch=>page.evaluate(p=>Object.assign(window.fixture,p),patch)
    const read=()=>page.evaluate(()=>window.fixture)
    const signal=(name='online')=>page.evaluate(type=>window.dispatchEvent(new Event(type)),name)
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const show=()=>tap('.host-heading .sync-open')
    const visible=selector=>page.locator(selector).isVisible()

    // A failed foreground poll leaves a usable offline profile.
    await tick(2500)
    assert.deepEqual((await read()).calls,['run'])
    assert(await visible('.host-link:has-text("Cached")'))
    await show()
    assert(await visible('.sync-sheet .sync-error'))
    const panel=await page.locator('.sync-sheet').elementHandle()
    await set({offline:false,hold:true})
    await signal()
    await tick(2000)
    assert.equal((await read()).busy,'run','the summary must allow online recovery')
    assert.equal(await panel.getAttribute('aria-busy'),'true')
    assert(await visible('.sync-numbers'),'background retries must keep the summary visible')
    assert(await visible('.sync-stop'),'slow background sync can be cancelled')
    assert(!await visible('.sync-sheet .working'))
    // Repeated online events and a competing manual refresh must not open
    // another native job. A disabled button is a valid way to guard this.
    await page.evaluate(()=>document.querySelector('.sync-run')?.click())
    await signal()
    await tick(2500)
    assert.deepEqual((await read()).calls,['run','run'])
    await set({hold:false})
    await tick(500)
    assert(await panel.evaluate(node=>node.open && node.isConnected))
    assert.equal(await panel.getAttribute('aria-busy'),'false')
    assert(await visible('.sync-numbers'))
    assert(!await visible('.sync-sheet .sync-error'))
    assert(await visible('.host-link:has-text("Updated")'))

    // A device-list outage cannot turn a successful record sync into a
    // failed one on the summary.
    await tap('.sync-devices')
    await tick(500)
    assert(await visible('.sync-sheet [role=alert]'))
    assert.match(await page.locator('.sync-sheet [role=alert]').innerText(),/频繁|Too many requests/)
    await tap('.sync-sheet .sheet-foot .subtle')
    assert(await visible('.sync-numbers'))
    assert(!await visible('.sync-sheet .sync-error'))
    await back()

    // A real editor still blocks automatic pulls, including the timer that
    // is queued on resume. No draft may be replaced by a remote result.
    await page.locator('.host-link').press('F2')
    const name=page.locator('.editor .edit-name')
    await name.fill('Unsaved draft')
    await signal()
    await tick(18000)
    assert.equal(await name.inputValue(),'Unsaved draft')
    assert.deepEqual((await read()).calls,['run','run','devices'])
    await back()
    await tap('.editor-discard[open] .subtle')
    assert.equal(await name.inputValue(),'Unsaved draft')
    await back()
    await tap('.editor-discard[open] .danger')
    assert(!await visible('.editor[open]'))
    await signal('termferryResume')
    await tick(2500)
    assert.deepEqual((await read()).calls,['run','run','devices','run'])

    // Exercise the opposite order as well. A return to the foreground
    // during a manual sync must keep polling the same job.
    await show()
    await set({hold:true})
    await tap('.sync-run')
    await signal('termferryResume')
    await tick(3000)
    assert.equal((await read()).busy,'run')
    await set({hold:false})
    await tick(500)
    assert.deepEqual((await read()).calls,['run','run','devices','run','run'])
    assert(await visible('.sync-numbers'))
    const when=(await read()).lastSync
    await tick(16500)
    assert.equal((await read()).lastSync,when+1,'the open summary continues polling without network events')
    assert.equal((await read()).collisions,0)
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'open-panel retry, stable summary, single job, device errors and draft protection passed')
  }
} finally {await browser.close()}
