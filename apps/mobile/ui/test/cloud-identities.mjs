// No SSH authentication or credentials. Exercise both bridge shapes with
// synthetic account metadata and a separately locked device key store.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(apple) {
  const id=n=>n.toString(16).padStart(32,'0')
  const hosts=['Workshop','Gateway'].map((label,i)=>({
    id:id(i+1),host:'lab'+i+'.example',label,port:22,username:i?'demo':'build',group:'Lab',favorite:false,
  }))
  const profile={version:1,font:14,language:'system',hosts:[],pins:{},snippets:[],resume:[]}
  const key={publicKey:'ssh-ed25519 '+'X'.repeat(68),fingerprint:'SHA256:'+'X'.repeat(43)}
  const state=window.fixture={
    locked:true,copied:'',writes:[],local:{...profile,accountView:true},
    account:{approved:true,loggedIn:true,busy:false,server:'https://sync.example',name:'Tablet',generation:1,
      deviceId:id(16),managed:true,delegated:true,
      data:{...profile,hosts:[...hosts,{...hosts[0],label:'Desk',host:'desk.example',id:id(10)}]},
      hostMeta:{[id(1)]:{identityId:id(3)},[id(2)]:{identityId:id(3)},[id(10)]:{identityId:id(11)}},
      identityList:[
        {id:id(3),kind:'key',label:'Team',username:'',available:true,hostIds:hosts.map(h=>h.id),...key},
        {id:id(4),kind:'password',label:'Reviewer',username:'view',available:true,hostIds:[]},
        {id:id(5),kind:'keyFile',label:'Desktop',username:'',available:false,hostIds:[],reason:'keyFile'},
        {id:id(6),kind:'interactive',label:'Challenge',username:'',available:false,hostIds:[],reason:'interactive'},
        {id:id(7),kind:'key',label:'Draft',username:'',available:false,hostIds:[],reason:'missing'},
        {id:id(8),kind:'password',label:'Copy'+'w'.repeat(90),username:'',available:false,hostIds:[],reason:'conflict'},
      ]},
  }
  document.execCommand=cmd=>{
    if (cmd!=='copy') return false
    state.copied=document.activeElement.value
    return true
  }
  const request=json=>{
    const m=JSON.parse(json)
    const reply=extra=>JSON.stringify({ok:true,...extra})
    if (m.op==='load') return reply({value:JSON.stringify(state.local)})
    if (m.op==='sync' && ['run','status'].includes(m.action)) return reply(state.account)
    if (m.op==='identityList') return state.locked?reply({ok:false,error:'storage'}):
      reply({identities:[{keyId:id(9),name:'Backup',...key}]})
    if (m.op==='poll') return reply({events:[]})
    state.writes.push(m)
    if (m.op==='save') state.local=JSON.parse(m.value)
    return reply({})
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,viewport:{width:320,height:568},isMobile:true,hasTouch:true})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    await page.addInitScript(installBridge,locale==='en')
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const cards=page.locator('.synced-identity')
    const device=page.locator('.device-identity')
    const search=page.locator('.identity-title input')
    const detail=page.locator('.cloud-identity[open]')
    const inside=async()=>{
      const overflow=await page.evaluate(()=>[...document.querySelectorAll('.main,.identity-section,.identity-section header,.identity-view,.sheet-body')]
        .filter(n=>n.scrollWidth>n.clientWidth+1).map(n=>n.className))
      assert.deepEqual(overflow,[])
      assert(await page.locator('.identity-symbol').evaluateAll(nodes=>nodes.every(n=>n.clientWidth===n.clientHeight)))
    }
    await tap('.nav-keys')
    await page.locator('.identity-empty button').waitFor()
    assert.equal(await cards.count(),6)
    assert.equal(await cards.locator('.identity-warning').count(),4)
    await tap('.identity-missing')
    assert.equal(await detail.locator('.identity-host').count(),1)
    assert.match(await detail.innerText(),/上传身份凭据|Upload credentials/)
    assert.match(await detail.innerText(),/desk\.example/)
    await back()
    await page.evaluate(()=>window.fixture.locked=false)
    await tap('.identity-empty button')
    await device.waitFor()
    for (const [width,height] of [[320,240],[393,852],[768,540],[1363,876],[320,568]]) {
      await page.setViewportSize({width,height})
      await inside()
      if (height===240) {
        await page.selectOption('.identity-source','device')
        assert.equal(await cards.count(),0)
        await page.selectOption('.identity-source','all')
      }
    }
    await tap('[data-source=device]')
    assert.equal(await cards.count(),0)
    await tap('[data-source=cloud]')
    assert.equal(await device.count(),0)
    await search.fill('gateWAY')
    await cards.locator('button').tap()
    assert.equal(await detail.locator('.identity-host').count(),2)
    assert.match(await detail.innerText(),/build@lab0\.example:22/)
    assert.equal(await detail.locator('textarea[readonly]').inputValue(),'ssh-ed25519 '+'X'.repeat(68))
    await inside()
    await tap('.cloud-identity .primary')
    assert.equal(await page.evaluate(()=>window.fixture.copied),'ssh-ed25519 '+'X'.repeat(68))
    await back()
    await search.fill('SHA256:XXXX')
    assert.equal(await cards.count(),1)
    await search.fill('view')
    await cards.locator('button').tap()
    assert.equal(await detail.locator('input,textarea,.red').count(),0)
    await back()
    await search.fill('Desktop')
    await cards.locator('button').tap()
    assert.match(await detail.innerText(),/桌面端的文件|desktop file/)
    await back()
    await page.evaluate(()=>{
      window.fixture.account.identityList[2].label='Desktop copy'
      window.dispatchEvent(new Event('termferryResume'))
    })
    await cards.filter({hasText:'Desktop copy'}).waitFor()
    assert.equal(await search.inputValue(),'Desktop')
    assert.equal(await page.locator('[data-source=cloud]').getAttribute('aria-pressed'),'true')
    assert.deepEqual(await page.evaluate(()=>window.fixture.writes),[])
    await tap('.identity-title .sync-open')
    await tap('.sync-local')
    await back()
    await device.waitFor()
    assert.equal(await cards.count(),0)
    assert(!await page.locator('.identity-filters').isVisible())
    assert.doesNotMatch(await page.evaluate(()=>JSON.stringify(window.fixture.local)),/Team|Desktop|identityList|publicKey/)
    assert.deepEqual(errors,[])
    console.log(locale,'synced identities, linked hosts, device isolation, public key and refresh passed')
    await page.close()
  }
} finally { await browser.close() }
