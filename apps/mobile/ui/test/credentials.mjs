// Browser-only fixtures. The native vault returns a kind, never the stored secret.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(asyncBridge) {
  const hosts=['Alpha','Beta','Other port','Untrusted'].map((label,i)=>({
    id:String(i+1).repeat(32),label,host:'host.example',port:[22,22,2222,2223][i],
    username:i===1?'other':'demo',group:'',favorite:false
  }))
  const fingerprint='SHA256:'+'A'.repeat(43)
  const pins={'host.example:22':fingerprint,'host.example:2222':fingerprint}
  const state=window.fixture={
    profile:{version:1,hosts,pins,font:14,language:'en'},fingerprint,events:[],connections:[],
    vault:{[hosts[1].id]:'password',[hosts[2].id]:'key'},writes:[],removed:[],lookups:[],saves:[]
  }
  const request=json=>{
    const msg=JSON.parse(json)
    const {op,id,slot}=msg
    const reply=(data={})=>JSON.stringify({ok:true,...data})
    if (op==='load') return reply({value:JSON.stringify(state.profile)})
    if (op==='save') {
      state.saves.push(msg.value)
      state.profile=JSON.parse(msg.value)
    }
    if (op==='poll') return reply({events:state.events.splice(0)})
    if (op==='probe') state.events.push({type:'fingerprint',id,fingerprint:state.fingerprint})
    if (op==='vaultInfo') {
      state.lookups.push(slot)
      return reply({kind:state.vault[slot] ?? null})
    }
    if (op==='vaultSave') {
      state.writes.push(msg)
      state.vault[slot]=msg.privateKey?'key':'password'
    }
    if (op==='vaultDelete') {
      if (state.locked) return reply({ok:false,error:'vault'})
      state.removed.push(slot)
      delete state.vault[slot]
    }
    if (op==='connect' || op==='connectSaved') state.connections.push(msg)
    return reply()
  }
  if (asyncBridge) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [width,height,asyncBridge] of [[320,568,false],[1024,768,true]]) {
    const page=await browser.newPage({viewport:{width,height},isMobile:true,hasTouch:true})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',e=>errors.push(String(e)))
    await page.addInitScript(installBridge,asyncBridge)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert.equal(await page.evaluate(()=>window.termferryBack()),true)
    async function returnToHosts() {
      await back()
      await visible('.hosts')
    }
    const read=key=>page.evaluate(key=>window.fixture[key],key)
    const start=async()=>{
      const n=(await read('connections')).length
      await tap('.auth .primary')
      await page.waitForFunction(n=>window.fixture.connections.length>n,n)
      return (await read('connections'))[n]
    }
    const complete=async(type='ready')=>{
      await page.evaluate(type=>{
        const f=window.fixture
        f.events.push({id:f.connections.at(-1).id,type,reason:'auth'})
      },type)
      await visible('.term-head .tab-marker.'+(type==='ready'?'live':'closed'))
    }
    const host=label=>tap('.host-link:has-text("'+label+'")')
    const edit=label=>page.locator('.host-link:has(strong:text-is("'+label+'"))').press('F2')
    const checkbox=page.locator('.remember-login input')
    const password=page.locator('.auth input[type=password]')
    const [alpha,beta,other]=(await read('profile')).hosts.map(h=>h.id)

    // Neither one-time trust nor a quick connection to an existing endpoint
    // may look up the stored login for that address.
    await host('Untrusted')
    await tap('.auth button:text-is("Trust once")')
    await password.waitFor()
    assert(!await checkbox.isVisible())
    await back()
    await page.locator('.quick input').fill('other@host.example')
    await tap('.quick button')
    await password.waitFor()
    assert(!await checkbox.isVisible())
    await back() // Close the sign-in dialog before clearing the quick search.
    await returnToHosts()
    await page.evaluate(()=>{window.fixture.fingerprint='SHA256:'+'B'.repeat(43)})
    await host('Beta')
    await visible('.auth .red')
    assert.equal(await page.locator('.auth input').count(),0)
    assert.deepEqual(await read('connections'),[])
    assert.deepEqual(await read('lookups'),[])
    await back()
    await page.evaluate(()=>{window.fixture.fingerprint=window.fixture.profile.pins['host.example:22']})

    await host('Alpha')
    await checkbox.waitFor()
    assert(!await checkbox.isChecked())
    await checkbox.check()
    const username=page.locator('.auth input[type=text]')
    await username.fill('someone-else')
    assert(!await checkbox.isVisible())
    await username.fill('demo')
    assert(!await checkbox.isChecked())
    await password.fill('fixture-password')
    await start()
    await complete()
    assert.deepEqual(await read('writes'),[])
    await returnToHosts()
    await host('Alpha')
    await password.fill('fixture-password')
    await checkbox.check()
    await start()
    await complete('closed')
    assert.deepEqual(await read('writes'),[])

    await tap('.session-state button')
    await tap('.auth .segmented button:last-child')
    await page.locator('.auth textarea').fill('fixture-key')
    await password.fill('fixture-passphrase')
    await checkbox.check()
    await start()
    assert.deepEqual(await read('writes'),[])
    await complete()
    const identity={slot:alpha,host:'host.example',username:'demo',port:22,fingerprint:await read('fingerprint')}
    assert.deepEqual(await read('writes'),[
      {op:'vaultSave',...identity,privateKey:'fixture-key',passphrase:'fixture-passphrase'}
    ])
    await returnToHosts()
    await edit('Alpha')
    await page.locator('.editor input').first().fill('Renamed')
    await tap('.editor .sheet-foot .subtle')
    await host('Renamed')
    await visible('.auth .saved-hint')
    assert.equal(await password.count(),0)
    const {id,rows,cols,...saved}=await start()
    assert.deepEqual(saved,{op:'connectSaved',...identity})
    await complete()
    assert.equal((await read('writes')).length,1)
    assert.deepEqual(await read('removed'),[])
    await returnToHosts()

    // Forget during an in-flight replacement must invalidate a late ready.
    await host('Renamed')
    await tap('.auth .segmented button:text-is("Password")')
    await password.fill('fixture-replacement')
    await checkbox.check()
    await start()
    await returnToHosts()
    await edit('Renamed')
    await tap('.editor .forget-login')
    await tap('.alert .danger')
    await page.locator('.editor .forget-login').waitFor({state:'hidden'})
    await back()
    await tap('.tab-item:has-text("Renamed"):has(.tab-marker[data-state=opening]) .tab-activate')
    await complete()
    assert.equal((await read('writes')).length,1)
    assert.deepEqual(await read('removed'),[alpha])
    await returnToHosts()

    await host('Renamed')
    await password.fill('fixture-password')
    await checkbox.check()
    await start()
    await complete()
    assert.deepEqual((await read('writes'))[1],{op:'vaultSave',...identity,password:'fixture-password'})
    await returnToHosts()
    await edit('Renamed')
    await page.locator('.editor input').nth(3).fill('changed')
    await tap('.editor .sheet-foot .subtle')
    await tap('.alert .subtle')
    assert.equal((await read('vault'))[alpha],'password')
    await page.evaluate(()=>{window.fixture.locked=true})
    await tap('.editor .sheet-foot .subtle')
    await tap('.alert .danger')
    await visible('.editor .toast')
    assert.equal((await read('profile')).hosts[0].username,'demo')
    await page.evaluate(()=>{window.fixture.locked=false})
    await tap('.editor .sheet-foot .subtle')
    await tap('.alert .danger')
    await page.locator('.editor').waitFor({state:'hidden'})
    assert.equal((await read('profile')).hosts[0].username,'changed')
    assert.deepEqual(await read('removed'),[alpha,alpha])

    // Both users on the same port now have saved logins.
    await host('Renamed')
    await password.fill('fixture-changed')
    await checkbox.check()
    await start()
    await complete()
    assert.deepEqual(await read('vault'),{[alpha]:'password',[beta]:'password',[other]:'key'})
    await returnToHosts()
    await tap('.nav button:last-child')
    await tap('button.pref:has-text("Trusted hosts")')
    await tap('button[aria-label="Forget key host.example:22"]')
    await tap('.alert .danger')
    await page.locator('button[aria-label="Forget key host.example:22"]').waitFor({state:'hidden'})
    assert.deepEqual(await read('removed'),[alpha,alpha,alpha,beta])
    assert.deepEqual(await read('vault'),{[other]:'key'})
    assert.deepEqual(Object.keys((await read('profile')).pins),['host.example:2222'])
    await back() // Leave the trusted hosts settings.
    await returnToHosts()
    await edit('Other port')
    await tap('.editor .sheet-foot .red')
    await tap('.alert .danger')
    await page.locator('.editor').waitFor({state:'hidden'})
    assert.deepEqual(await read('vault'),{})
    const profile=await read('profile')
    assert(!profile.hosts.some(h=>h.id===other))
    assert.deepEqual(Object.keys(profile.pins),['host.example:2222'])
    assert(!(await read('saves')).join('').includes('fixture-'))
    assert.deepEqual(errors,[])
    console.log(width,'credential lifecycle passed')
    await page.close()
  }
} finally { await browser.close() }
