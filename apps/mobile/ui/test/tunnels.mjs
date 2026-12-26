import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:360,height:720}})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(4000)
    await page.addInitScript(()=>{
      const host={host:'host.example',username:'demo',port:22,id:'a'.repeat(32),label:'Unit',favorite:false,group:''}
      const fingerprint='SHA256:'+'A'.repeat(43)
      const profile={version:1,hosts:[host],pins:{'host.example:22':fingerprint},font:14,language:'system'}
      const {events,requests}=window.fixture={events:[],requests:[],saved:''}
      window.TermFerry={request(json) {
        const message=JSON.parse(json)
        const {id,op,rule}=message
        const answer={ok:true}
        if(op==='load') answer.value=JSON.stringify(profile)
        if(op==='save') window.fixture.saved=message.value
        if(op==='probe') events.push({id,type:'fingerprint',fingerprint})
        if(op==='connect') events.push({id,type:'ready'})
        if(op==='poll') answer.events=events.splice(0)
        if(op==='forward') {
          requests.push(message)
          if (message.localPort===8001) events.push({id,rule,type:'forwardError',reason:'bind'})
          else events.push({id,rule,type:'forwarded',port:message.localPort || 34567})
        }
        if(op==='unforward') {
          requests.push(message)
          if (window.fixture.failClose) return JSON.stringify({ok:false,error:'busy'})
          events.push({id,rule,type:'unforwarded'})
        }
        return JSON.stringify(answer)
      }}
    })
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const entries=page.locator('.tunnel-rule')
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    await tap('.host-link')
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .primary')
    await visible('.term-head .dot.live')
    await tap('.term-head .more-tools')
    await tap('.terminal-menu .open-tunnels')
    await page.fill('.tunnel-host','app.example:1234')
    await page.fill('.tunnel-port','443')
    await tap('.start-tunnel')
    await visible('.tunnel-error')
    await page.fill('.tunnel-host','app.example')
    await page.fill('.tunnel-port','65536')
    await tap('.start-tunnel')
    assert.equal(await page.evaluate(()=>window.fixture.requests.length),0)
    await page.fill('.tunnel-port','443')
    await page.setViewportSize({width:320,height:240})
    await tap('.start-tunnel')
    await visible('.tunnel-rule code:text-is("127.0.0.1:34567")')
    const first=await page.evaluate(()=>window.fixture.requests[0])
    assert.match(first.rule,/^[0-9a-f]{32}$/)
    assert.deepEqual(first,{op:'forward',id:first.id,rule:first.rule,localPort:0,port:443,host:'app.example'})
    await back()
    await page.setViewportSize({width:1200,height:768})
    await tap('.term-head .open-tunnels')
    await visible('.tunnel-rule code:text-is("127.0.0.1:34567")')
    await page.fill('.tunnel-host','[::1]')
    await page.fill('.tunnel-port','8080')
    await page.fill('.tunnel-local','8001')
    await tap('.start-tunnel')
    await visible('.tunnel-error')
    assert.equal(await entries.count(),1)
    await page.fill('.tunnel-local','8002')
    await tap('.start-tunnel')
    await visible('.tunnel-rule code:text-is("127.0.0.1:8002")')
    await visible('.tunnel-rule bdi:text-is("[::1]:8080")')
    await page.evaluate(first=>{
      window.fixture.failClose=true
      window.fixture.events.push({...first,id:'wrong',type:'unforwarded'})
    },first)
    await entries.first().locator('.stop-tunnel').tap()
    await visible('.tunnel-error')
    assert.equal(await entries.count(),2)
    await page.evaluate(()=>{window.fixture.failClose=false})
    await entries.first().locator('.stop-tunnel').tap()
    await page.waitForFunction(()=>document.querySelectorAll('.tunnel-rule').length===1)
    assert.deepEqual(await page.evaluate(()=>window.fixture.requests.at(-1)),{op:'unforward',id:first.id,rule:first.rule})
    for (let i=3;i<=9;i++) {
      await page.fill('.tunnel-local','800'+i)
      await tap('.start-tunnel')
      await visible('.tunnel-rule code:text-is("127.0.0.1:800'+i+'")')
    }
    assert.equal(await entries.count(),8)
    assert(await page.locator('.start-tunnel').isDisabled())
    await entries.first().locator('.stop-tunnel').tap()
    await page.waitForFunction(()=>document.querySelectorAll('.tunnel-rule').length===7)
    assert(await page.locator('.start-tunnel').isEnabled())
    assert(!(await page.evaluate(()=>window.fixture.saved)).includes('app.example'))
    await page.evaluate(first=>window.fixture.events.push({id:first.id,type:'closed',reason:'network'}),first)
    await page.locator('.tunnels').waitFor({state:'detached'})
    assert(await page.locator('.term-head .open-tunnels').isDisabled())
    assert.deepEqual(errors,[])
    console.log(locale,'session port forwarding, window resizing, retry and teardown passed')
    await page.close()
  }
} finally { await browser.close() }
