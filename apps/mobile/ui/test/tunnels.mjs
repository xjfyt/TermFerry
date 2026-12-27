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
      const request=json=>{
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
          if (window.fixture.hold) return JSON.stringify(answer)
          if (message.localPort===8001) events.push({id,rule,type:'forwardError',reason:'bind'})
          else events.push({id,rule,type:'forwarded',port:message.localPort || 34567})
        }
        if(op==='unforward') {
          requests.push(message)
          if (window.fixture.failClose) return JSON.stringify({ok:false,error:'busy'})
          if (window.fixture.remoteStopFailure) events.push({id,rule,type:'forwardError',reason:'stop'})
          else events.push({id,rule,type:'unforwarded'})
        }
        return JSON.stringify(answer)
      }
      if (navigator.language==='en') window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
      else window.TermFerry={request}
    })
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const entries=page.locator('.tunnel-rule')
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    await tap('.host-link')
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .primary')
    await visible('.term-head .tab-marker.live')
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
    assert.deepEqual(first,{op:'forward',id:first.id,kind:'local',rule:first.rule,localPort:0,port:443,host:'app.example'})
    await back()
    await page.setViewportSize({width:1200,height:768})
    await tap('.term-head .open-tunnels')
    await visible('.tunnel-rule code:text-is("127.0.0.1:34567")')
    await tap('.browse-tunnel')
    await visible('.browser-sheet')
    assert.equal(await page.inputValue('.browser-address'),'https://app.example:443')
    await back()
    await tap('.term-head .open-tunnels')
    const requests=()=>page.evaluate(()=>window.fixture.requests)
    assert.equal((await requests()).length,1)
    await page.evaluate(()=>{
      document.execCommand=command=>{
        if (command==='copy') window.fixture.copied=window.getSelection().toString()
        return command==='copy'
      }
    })
    await tap('.copy-tunnel')
    assert.equal(await page.evaluate(()=>window.fixture.copied),'127.0.0.1:34567')
    const mode=kind=>tap('.tunnel-modes [data-kind='+kind+']')
    await mode('dynamic')
    assert(await page.locator('.tunnel-host').isHidden())
    await page.fill('.tunnel-local','1080')
    await tap('.start-tunnel')
    await visible('.tunnel-rule[data-kind=dynamic] code:text-is("127.0.0.1:1080")')
    const proxy=(await requests()).at(-1)
    assert.deepEqual(proxy,{op:'forward',id:first.id,kind:'dynamic',rule:proxy.rule,localPort:1080})
    assert.equal(await page.locator('.browse-tunnel').count(),1)
    await mode('remote')
    assert.equal(await page.inputValue('.tunnel-local'),'')
    await page.fill('.tunnel-host','127.0.0.1')
    await page.fill('.tunnel-port','4000')
    await page.fill('.tunnel-local','9000')
    await tap('.start-tunnel')
    await visible('.tunnel-rule[data-kind=remote] code:text-is("127.0.0.1:9000")')
    const reverse=(await requests()).at(-1)
    assert.deepEqual(reverse,{op:'forward',id:first.id,kind:'remote',rule:reverse.rule,localPort:9000,host:'127.0.0.1',port:4000})
    assert.equal(await page.locator('.browse-tunnel').count(),1)
    for (const [width,height] of [[320,240],[375,670],[390,480],[1200,768]]) {
      await page.setViewportSize({width,height})
      const bad=await page.evaluate(()=>{
        const results=[]
        for (const n of document.querySelectorAll('.tunnels button,.tunnels input,.tunnel-rule')) {
          if (!n.offsetHeight) continue
          const r=n.getBoundingClientRect()
          if (r.left< -1 || r.right>innerWidth+1 || (n.tagName==='BUTTON' && (r.width<44 || r.height<44))) results.push(n.className)
        }
        return results
      })
      assert.deepEqual(bad,[],width+' × '+height)
    }
    await page.evaluate(()=>{window.fixture.remoteStopFailure=true})
    await tap('.tunnel-rule[data-kind=remote] .stop-tunnel')
    await visible('.tunnel-error')
    assert.match(await page.textContent('.tunnel-error'),/服务器|server/)
    assert.equal(await entries.count(),2)
    await page.evaluate(()=>{window.fixture.remoteStopFailure=false})
    await tap('.tunnel-rule[data-kind=dynamic] .stop-tunnel')
    await page.locator('.tunnel-rule[data-kind=dynamic]').waitFor({state:'detached'})
    await page.evaluate(()=>{window.fixture.hold=true})
    await tap('.start-tunnel')
    assert(await page.locator('.start-tunnel').isDisabled())
    await tap('.tunnel-rule[data-kind=remote] .stop-tunnel')
    await page.locator('.tunnel-rule[data-kind=remote]').waitFor({state:'detached'})
    await page.evaluate(()=>{window.fixture.hold=false})
    await mode('dynamic')
    assert.equal(await page.inputValue('.tunnel-local'),'1080')
    await mode('local')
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
    console.log(locale,'local, reverse and SOCKS5 forwarding, copy, browser, cancellation and teardown passed')
    await page.close()
  }
} finally { await browser.close() }
