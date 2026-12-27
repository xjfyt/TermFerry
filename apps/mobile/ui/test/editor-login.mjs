// Only references and public metadata may appear in an edited host.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(apple) {
  const id=n=>String(n).repeat(32)
  const fingerprint='SHA256:'+'A'.repeat(43)
  const hosts=['Alpha','Untrusted','Missing','Prompt'].map((label,i)=>({
    id:id(i+1),label,host:label.toLowerCase()+'.example',port:22,username:'demo',group:'',favorite:false,
    ...(!i?{}:{options:i===3?{auth:'interactive'}:{auth:'key',keyId:id(i===2?9:6)}})
  }))
  const pins={'alpha.example:22':fingerprint,'missing.example:22':fingerprint,'prompt.example:22':fingerprint}
  const f=window.fixture={
    profile:{version:1,language:'system',font:14,hosts,resume:[],snippets:[],pins},
    writes:[],events:[],connections:[],requests:[],identityList:Array.from({length:8},(_,i)=>({
      keyId:id(i+1),name:'Fixture '+(i+1),fingerprint,publicKey:'mock-public-key'
    }))
  }
  const reply=fields=>JSON.stringify({ok:true,...fields})
  const handle=json=>{
    const msg=JSON.parse(json)
    const {op,id}=msg
    f.requests.push(op)
    if (op==='load') return reply({value:JSON.stringify(f.profile)})
    if (op==='save') {
      f.writes.push(msg.value)
      f.profile=JSON.parse(msg.value)
    }
    if (op==='probe') f.events.push({type:'fingerprint',id,fingerprint})
    if (op==='poll') return reply({events:f.events.splice(0)})
    if (op==='identityList') return reply({identities:f.identityList})
    if (op.startsWith('connect')) f.connections.push(msg)
    return reply()
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>{
    if (window.hold && JSON.parse(json).op==='identityList') await new Promise(resolve=>{window.release=resolve})
    return handle(json)
  }}}}
  else window.TermFerry={request:handle}
}

function installAccount() {
  const id=n=>String(n).repeat(32)
  const data={version:1,language:'system',font:14,resume:[],snippets:[],pins:{},
    hosts:['Alpha','Beta'].map((label,i)=>({id:id(i+1),label,host:label.toLowerCase()+'.example',
      port:22,username:'',group:'',favorite:false}))}
  const account={loggedIn:true,approved:true,busy:false,generation:1,data,
    identityList:Array.from({length:8},(_,i)=>({id:id(i+1),kind:'password',
      label:'Account '+(i+1),username:'user'+(i+1),available:i!==7,hostIds:[]}))}
  const fixture=window.fixture={requests:[]}
  window.TermFerry={request:json=>{
    const m=JSON.parse(json)
    fixture.requests.push(m)
    const reply=fields=>JSON.stringify({ok:true,...fields})
    if (m.op==='load') return reply({value:JSON.stringify({...data,hosts:[],accountView:true})})
    if (m.op==='sync') {
      if (m.action==='save') {account.data=m.data;account.generation++}
      return reply(account)
    }
    return reply()
  }}
}

const browser=await chromium.launch()
try {
  for (const [locale,apple] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({locale,hasTouch:true,isMobile:true,
      viewport:apple?{width:320,height:568}:{width:1180,height:760}})
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    page.setDefaultTimeout(4500)
    await page.addInitScript(installBridge,apple)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const host=label=>page.locator('.host-link').filter({hasText:label})
    const read=()=>page.evaluate(()=>window.fixture)
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const save=async()=>{
      await page.locator('.editor .sheet-foot .subtle').tap()
      await page.locator('.editor[open]').waitFor({state:'hidden'})
    }
    const auth=page.locator('.editor .device-auth')
    const key=page.locator('.editor .device-key')
    const source=page.locator('.auth .identity-select')
    const confirm=page.locator('.auth .primary')
    const keyId='6'.repeat(32)
    await host('Alpha').press('F2')
    await auth.selectOption('key')
    const search=page.locator('.editor-login .login-search')
    await search.fill('fixture 6')
    assert.equal(await key.locator('option').count(),2)
    await key.selectOption(keyId)
    await search.fill('unknown')
    assert.equal(await key.inputValue(),keyId)
    await save()
    const edited=await read()
    assert.equal(edited.profile.hosts[0].options.auth,'key')
    assert.equal(edited.profile.hosts[0].options.keyId,keyId)
    assert(!edited.requests.some(op=>op==='vaultSave' || op.startsWith('connect')))
    assert(!/Fixture |mock-public-key|"(?:password|privateKey|passphrase)":/.test(edited.writes.join('')))

    // Trust-once and a removed device key must never silently select a key.
    await host('Untrusted').tap()
    await page.locator('.auth .sheet-foot .subtle').last().tap()
    await source.waitFor()
    assert.equal(await source.inputValue(),'')
    await back()
    await host('Missing').tap()
    await source.waitFor()
    assert(await confirm.isDisabled())
    await source.selectOption('')
    assert(await confirm.isEnabled())
    await back()
    await host('Missing').press('F2')
    await search.waitFor()
    assert.equal(await key.inputValue(),'9'.repeat(32))
    await page.locator('.editor .edit-name').fill('Renamed')
    await save()
    assert.equal((await read()).profile.hosts[2].options.keyId,'9'.repeat(32))

    await host('Prompt').tap()
    await page.locator('.auth .interactive[aria-pressed=true]').waitFor()
    await back()
    await host('Prompt').press('F2')
    await auth.selectOption('password')
    await save()
    await host('Prompt').tap()
    await page.locator('.auth input[type=password]').waitFor()
    await back()
    if (apple) {
      await page.evaluate(()=>{window.hold=true})
      await host('Alpha').tap()
      await page.waitForFunction(()=>!!window.release)
      assert(await confirm.isDisabled())
      await page.locator('.auth .interactive').tap()
      await page.evaluate(()=>{window.hold=false;window.release()})
      await page.locator('.auth .segmented button:last-child').tap()
      await page.waitForFunction(()=>document.querySelector('.identity-select')?.options.length===9)
      assert.equal(await source.inputValue(),'')
      await back()
    }

    await host('Alpha').tap()
    await page.waitForFunction(id=>document.querySelector('.identity-select')?.value===id,keyId)
    await page.locator('.auth input[type=text]').fill('other')
    assert.equal(await source.inputValue(),'')
    await back()
    assert.deepEqual((await read()).connections,[])
    await host('Alpha').tap()
    await page.waitForFunction(id=>document.querySelector('.identity-select')?.value===id,keyId)
    await confirm.tap()
    await page.waitForFunction(()=>window.fixture.connections.length>0)
    const [login]=(await read()).connections
    assert.equal(login.op,'connectIdentity')
    assert.equal(login.keyId,keyId)
    assert.equal(login.username,'demo')
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'device login preferences, trusted key selection, stale keys and explicit sign-in passed')
  }
  const page=await browser.newPage({locale:'zh-CN',hasTouch:true,isMobile:true,viewport:{width:390,height:780}})
  page.setDefaultTimeout(4500)
  await page.addInitScript(installAccount)
  await page.goto(new URL('../../dist/index.html',import.meta.url).href)
  await page.locator('.host-link').filter({hasText:'Alpha'}).press('F2')
  const user=page.locator('.editor .edit-user')
  const search=page.locator('.editor-login .login-search')
  const select=page.locator('.editor .cloud-binding')
  const id=n=>String(n).repeat(32)
  assert(!await page.locator('.editor .device-auth').count())
  assert(await select.locator('option[value="'+id(8)+'"]').evaluate(option=>option.disabled))
  await search.fill('no match')
  await user.fill('draft')
  await user.fill('')
  await search.fill('user5')
  await search.press('Enter')
  assert(await select.isVisible())
  assert.equal(await select.locator('option').count(),2)
  await select.selectOption(id(5))
  assert.equal(await user.inputValue(),'user5')
  await search.fill('')
  await select.selectOption(id(6))
  assert.equal(await user.inputValue(),'user6')
  await user.fill('deploy')
  await select.selectOption(id(3))
  assert.equal(await user.inputValue(),'deploy')
  await page.locator('.editor .pick-jump').tap()
  await page.locator('.jump-option[data-id="'+id(2)+'"]').tap()
  assert(!await search.isVisible() && !await select.isVisible())
  await page.locator('.editor .pick-jump').tap()
  await page.locator('.jump-option[data-id=""]').tap()
  assert.equal(await select.inputValue(),'')
  await select.selectOption(id(3))
  await page.locator('.editor .sheet-foot .subtle').tap()
  await page.locator('.alert .danger').tap()
  await page.locator('.editor[open]').waitFor({state:'hidden'})
  const requests=await page.evaluate(()=>window.fixture.requests)
  const edits=requests.filter(m=>m.action==='save')
  assert.equal(edits.length,1)
  assert.deepEqual(edits[0].binding,{hostId:id(1),identityId:id(3)})
  assert.equal(edits[0].data.hosts[0].username,'deploy')
  assert(!requests.some(m=>m.op.startsWith('vault') || m.op==='identityList'))
  assert(!/Account |"keyId"|"identityList"|"password"/.test(JSON.stringify(edits)))
  await page.close()
  console.log('Synced login search, username override, jump reset and credential isolation passed')
} finally {await browser.close()}
