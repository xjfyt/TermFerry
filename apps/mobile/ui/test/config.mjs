import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:320,height:568}})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(4500)
    await page.addInitScript(()=>{
      const first={id:'a'.repeat(32),host:'host.example',port:22,label:'demo',username:'user',group:'sensitive',favorite:true}
      const via={...first,id:'b'.repeat(32),host:'routed.example',label:'private',jumpId:first.id}
      const pins={'host.example:22':'SHA256:'+'Y'.repeat(43)}
      const profile={version:1,language:'system',font:14,hosts:[first,via],pins,snippets:[{id:'c',name:'local',command:'echo local'}]}
      window.fixture={profile,writes:[],calls:[],error:false}
      window.TermFerry={request(json){
        const {op,value}=JSON.parse(json)
        const state=window.fixture
        state.calls.push(op)
        if(op==='load') return JSON.stringify({ok:true,value:JSON.stringify(state.profile)})
        if(op==='save' && !state.error) {
          state.profile=JSON.parse(value)
          state.writes.push(value)
          return JSON.stringify({ok:true})
        }
        return JSON.stringify({ok:false,error:'storage'})
      }}
    })
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const snapshot=()=>page.evaluate(()=>window.fixture)
    const input=page.locator('.config-sheet textarea')
    const sample='Host 开发机\n    HostName 2001:db8::5\n    User demo\n    Port 2222\n'
    await tap('.nav button:last-child')
    await tap('.config-action')
    await input.fill(sample+'  ProxyJump via.example')
    await tap('.config-preview')
    await visible('.config-sheet [role=alert]')
    assert.equal((await snapshot()).writes.length,0)
    await input.fill(sample+'\nHost repeated\nHostName host.example\nUser user\nHost spare\nUser other')
    await tap('.config-preview')
    const boxes=page.locator('.config-rows input')
    assert.equal(await boxes.count(),2)
    await boxes.last().uncheck()
    await page.setViewportSize({width:320,height:240})
    assert.equal(await boxes.last().isChecked(),false)
    await page.evaluate(()=>{window.fixture.error=true})
    await tap('.config-confirm')
    await visible('.config-sheet .toast')
    assert.equal((await snapshot()).writes.length,0)
    await page.evaluate(()=>{window.fixture.error=false})
    await tap('.config-confirm')
    await page.locator('.config-sheet').waitFor({state:'detached'})
    const state=await snapshot()
    assert.equal(state.writes.length,1)
    const {hosts,pins}=state.profile
    assert.equal(hosts.length,3)
    assert.equal(hosts[0].favorite,true)
    assert.equal(hosts[1].jumpId,hosts[0].id)
    assert.match(hosts[2].id,/^[a-f0-9]{32}$/)
    assert.deepEqual(hosts[2],{id:hosts[2].id,host:'2001:db8::5',label:'开发机',port:2222,username:'demo',group:'',favorite:false})
    assert.deepEqual(pins,{'host.example:22':'SHA256:'+'Y'.repeat(43)})
    await page.setViewportSize({width:1024,height:768})
    await tap('.config-action')
    await input.fill(sample)
    await tap('.config-preview')
    assert(await page.locator('.config-confirm').isDisabled())
    await tap('.config-export')
    assert.equal(await boxes.count(),2)
    assert(await page.locator('.config-confirm').isDisabled())
    await boxes.last().check()
    await tap('.config-confirm')
    assert.equal(await input.inputValue(),sample)
    await page.evaluate(()=>{document.execCommand=()=>false})
    await tap('.config-copy')
    await visible('.config-sheet .toast')
    await tap('.config-sheet .subtle')
    await tap('.config-all')
    await tap('.config-confirm')
    assert.equal(await input.inputValue(),'Host demo\n    HostName host.example\n    User user\n    Port 22\n\n'+sample)
    assert.deepEqual((await snapshot()).calls,['load','save','save'])
    assert.deepEqual(errors,[])
    console.log(locale,'OpenSSH review, rejection, storage retry, duplicate filtering and direct-host-only export passed')
    await page.close()
  }
} finally {await browser.close()}
