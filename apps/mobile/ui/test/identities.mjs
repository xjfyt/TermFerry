// Exercise the UI contract only. All key material is synthetic, no SSH server is used.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(asyncBridge) {
  const host={id:'a'.repeat(32),host:'host.example',port:22,label:'Demo',username:'demo',group:'',favorite:false}
  const fingerprint='SHA256:'+'H'.repeat(43)
  const profile={version:1,hosts:[host],pins:{'host.example:22':fingerprint},font:14,language:'system'}
  const state=window.fixture={keys:[],creates:[],deletes:[],saves:[],connections:[],events:[]}
  document.execCommand=cmd=>{
    if (cmd!=='copy') return false
    const el=document.activeElement
    state.copied=el.value.slice(el.selectionStart,el.selectionEnd)
    return true
  }
  const request=json=>{
    const msg=JSON.parse(json)
    const {op,keyId,name,id}=msg
    const reply=(data={})=>JSON.stringify({ok:true,...data})
    if (op==='load') return reply({value:JSON.stringify(profile)})
    if (op==='save') state.saves.push(msg.value)
    if (op==='identityList') return reply({identities:state.keys})
    if (op==='identityCreate') {
      state.creates.push(msg)
      const imported='privateKey' in msg
      if (imported && msg.passphrase!=='fixture-pass') return reply({ok:false,error:'key'})
      const marker=imported?'I':'G'
      state.keys.push({keyId,name,publicKey:'ssh-ed25519 '+marker.repeat(68),fingerprint:'SHA256:'+marker.repeat(43)})
    }
    if (op==='identityDelete') {
      state.deletes.push(msg)
      state.keys=state.keys.filter(k=>k.keyId!==keyId)
    }
    if (op==='probe') state.events.push({type:'fingerprint',id,fingerprint})
    if (op.startsWith('connect')) {
      state.connections.push(msg)
      state.events.push({type:'ready',id})
    }
    if (op==='poll') return reply({events:state.events.splice(0)})
    return reply()
  }
  if (asyncBridge) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,width,height] of [['zh-CN',320,568],['en',1024,768]]) {
    const page=await browser.newPage({locale,viewport:{width,height},isMobile:true,hasTouch:true})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(5000)
    await page.addInitScript(installBridge,locale==='en')
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const read=field=>page.evaluate(field=>window.fixture[field],field)
    const card=name=>page.locator('.identity-card').filter({hasText:name})
    const submit=()=>tap('.identity-editor .primary')
    const name=page.locator('.identity-editor input[type=text]')
    const key=page.locator('.identity-editor textarea')
    const passphrase=page.locator('.identity-editor input[type=password]')
    const view=async item=>{
      await card(item.name).locator('.identity-view').tap()
      const detail=page.locator('.identity-detail textarea[readonly]')
      assert.equal(await detail.inputValue(),item.publicKey)
      assert((await page.locator('.identity-detail').innerText()).includes(item.fingerprint))
      assert(await detail.evaluate(el=>el.getBoundingClientRect().right<=innerWidth+1))
    }

    await tap('.nav-keys')
    await tap('.new-key')
    await name.fill('Alpha')
    await submit()
    await card('Alpha').waitFor()
    const [generated]=await read('keys')
    assert.match(generated.keyId,/^[0-9a-f]{32}$/)
    assert.deepEqual(await read('creates'),[{op:'identityCreate',keyId:generated.keyId,name:'Alpha'}])
    await view(generated)
    await tap('.identity-detail .primary')
    assert.equal(await read('copied'),generated.publicKey)
    await back()

    await tap('.new-key')
    await name.fill('Alpha')
    await submit()
    await visible('.identity-editor [role=alert]')
    assert.equal((await read('creates')).length,1)
    await back()

    await tap('.import-key')
    await name.fill('Beta')
    await key.fill('fixture-private')
    await passphrase.fill('fixture-wrong')
    await submit()
    await visible('.identity-editor [role=alert]')
    assert.equal(await passphrase.inputValue(),'')
    assert.equal(await key.inputValue(),'fixture-private')
    assert.deepEqual(await read('keys'),[generated])
    assert.equal((await read('creates'))[1].passphrase,'fixture-wrong')
    await page.setViewportSize({width:320,height:260})
    await passphrase.fill('fixture-pass')
    await submit()
    await card('Beta').waitFor()
    await page.setViewportSize({width,height})
    const imported=(await read('keys'))[1]
    assert.match(imported.keyId,/^[0-9a-f]{32}$/)
    assert.notEqual(imported.keyId,generated.keyId)
    assert.deepEqual((await read('creates'))[2],{op:'identityCreate',name:'Beta',keyId:imported.keyId,
      privateKey:'fixture-private',passphrase:'fixture-pass'})
    const search=page.locator('.main .quick input')
    await search.fill(imported.fingerprint.slice(-12))
    assert.equal(await page.locator('.identity-card').count(),1)
    await view(imported)
    assert(!(await page.locator('body').innerText()).includes('fixture-'))
    await back()

    // A selected identity crosses the bridge by ID only. Exercise profile persistence too.
    await tap('.nav button:first-of-type')
    await tap('.host-layout')
    await visible('.listing.list')
    await tap('.host-link')
    await tap('.auth .segmented button:last-child')
    await page.selectOption('.identity-select',imported.keyId)
    assert.equal(await page.locator('.auth .fingerprint').textContent(),imported.fingerprint)
    assert(!await page.locator('.auth textarea').isVisible())
    assert(!await page.locator('.auth .remember-login').isVisible())
    await tap('.auth .primary')
    await visible('.term-head .tab-marker.live')
    const [connection]=await read('connections')
    assert.equal(connection.op,'connectIdentity')
    assert.equal(connection.keyId,imported.keyId)
    const saves=await read('saves')
    assert(saves.length>0)
    assert.doesNotMatch(saves.join('')+JSON.stringify(connection),/fixture-|privateKey|passphrase|password/)
    await back()
    await tap('.nav-keys')
    await view(imported)
    await tap('.identity-detail .red')
    await tap('.alert .subtle')
    assert.deepEqual(await read('deletes'),[])
    await tap('.identity-detail .red')
    await tap('.alert .danger')
    await card('Beta').waitFor({state:'detached'})
    assert.deepEqual(await read('deletes'),[{op:'identityDelete',keyId:imported.keyId}])
    assert.deepEqual(await read('keys'),[generated])
    await card('Alpha').waitFor()
    assert.deepEqual(errors,[])
    console.log(locale,'key generation, import, validation, public details, sign-in and removal passed')
    await page.close()
  }
} finally { await browser.close() }
