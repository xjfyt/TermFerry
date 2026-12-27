// Exercise both bridges without launching an external browser or contacting a service.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function bridge(apple) {
  const data={version:1,hosts:[],pins:{},snippets:[],resume:[],font:14,language:'system'}
  const f=window.fixture={local:data,server:'',loggedIn:false,requests:[],pending:0}
  const request=json=>{
    const m=JSON.parse(json)
    const reply=body=>JSON.stringify({ok:true,...body})
    if (m.op==='load') return reply({value:JSON.stringify(f.local)})
    if (m.op==='save') {f.local=JSON.parse(m.value);return reply()}
    if (m.op!=='sync') return reply({ok:false,error:'invalid'})
    f.requests.push(m)
    if (m.action==='switchServer') {
      if (f.loggedIn) return reply({ok:false,error:'account'})
      f.server=m.server
    }
    if (m.action==='login') {
      if (f.server && m.server!==f.server) return reply({ok:false,error:'account'})
      f.loggedIn=true
      f.server=m.server
    }
    if (m.action==='logout') f.loggedIn=false
    return reply({defaultServer:'https://sync.example',server:f.server,loggedIn:f.loggedIn,
      approved:f.loggedIn,name:f.loggedIn?'Tablet':'',generation:1,busy:false,devices:[],
      ...(f.loggedIn?{pending:f.pending,data,identityList:[],knownHosts:[],accountPins:{}}:{})})
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [apple,locale] of [[true,'en'],[false,'zh-CN']]) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:360,height:640}})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    await page.addInitScript(bridge,apple)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const state=()=>page.evaluate(()=>window.fixture)
    const open=()=>tap('.settings .sync-open')
    await tap('.nav button:last-child')
    await open()
    const url=page.locator('dialog[open] .sync-server')
    assert.equal(await url.inputValue(),'https://sync.example')
    for (const bad of ['http://sync.example','https://user@sync.example','https://sync.example/path?query','https://sync.example:0']) {
      await url.fill(bad)
      await tap('.sync-save-url')
    }
    assert.equal((await state()).requests.filter(m=>m.action==='switchServer').length,0)
    await url.fill('https://Other.example:443/Org/')
    await tap('.sync-save-url')
    assert.equal((await state()).server,'https://other.example/Org')
    await page.evaluate(()=>window.termferryBack())
    await open()
    assert.equal(await url.inputValue(),'https://other.example/Org')
    await tap('.sync-reset')
    await tap('.sync-login')
    await page.waitForSelector('.sync-edit-url')
    let f=await state()
    assert.deepEqual(f.requests.filter(m=>m.action!=='status').map(m=>m.action),['switchServer','switchServer','login'])
    assert.equal(f.server,'https://sync.example')
    assert(f.loggedIn)
    await tap('.sync-edit-url')
    await url.fill('https://other.example')
    await tap('.sync-server-editor .primary')
    await tap('.alert .subtle')
    assert((await state()).loggedIn)
    await tap('.sync-server-editor .primary')
    await tap('.alert .danger')
    await page.waitForSelector('.sync-login')
    f=await state()
    assert(!f.loggedIn)
    assert.equal(f.server,'https://other.example')
    assert.deepEqual(f.requests.slice(-2),[{op:'sync',action:'logout'},{op:'sync',action:'switchServer',server:f.server}])
    assert(!JSON.stringify(f.local).includes('.example'))
    assert.equal(await url.inputValue(),f.server)
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'sync server prefill, validation, restore, isolation and confirmed switch passed')
  }
} finally {await browser.close()}
