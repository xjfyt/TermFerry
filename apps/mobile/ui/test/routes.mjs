import { chromium } from 'playwright'
import assert from 'node:assert/strict'

function mock(asynchronous) {
  const hop={id:'a'.repeat(32),label:'Gateway',host:'hop.example',port:22,username:'alice',group:'',favorite:false}
  const target={...hop,id:'b'.repeat(32),label:'Database',host:'db.example',jumpId:hop.id}
  const pins={'hop.example:22':'SHA256:'+'A'.repeat(43),'db.example:22':'SHA256:'+'C'.repeat(43)}
  const value={version:1,hosts:[hop,target],pins,font:14,language:'system',resume:[target.id]}
  const events=[]
  const calls=[]
  const f=window.flow={value,events,calls}
  const challenge=(id,round)=>events.push({id,type:'challenge',challenge:'question'+round,name:'<b>Verify</b>',
    instructions:'Verify sign-in',prompts:round===1?[{text:'User',echo:true},{text:'Password',echo:false}]:[{text:'Code',echo:false}]})
  const bridge=json=>{
    const msg=JSON.parse(json)
    const {op,id,host}=msg
    const response={ok:true}
    if (op==='load') response.value=JSON.stringify(f.value)
    if (op==='save') f.value=JSON.parse(msg.value)
    if (op==='poll' && !f.paused) response.events=events.splice(0)
    if (op==='vaultInfo') response.kind='password'
    if (op==='identityList') response.identities=[{keyId:'c'.repeat(32),name:'Local',publicKey:'ssh-ed25519 fixture',fingerprint:pins['hop.example:22']}]
    if (['probe','connect','connectSaved','connectIdentity','answer','close','input','vaultSave'].includes(op)) calls.push(msg)
    if (op==='probe') {
      if (f.fail && host===target.host) return JSON.stringify({ok:false,error:'route'})
      events.push({id,type:'fingerprint',fingerprint:host===target.host?'SHA256:'+'B'.repeat(43):pins['hop.example:22']})
    }
    if (op.startsWith('connect')) {
      if (msg.interactive) challenge(id,1)
      else events.push({id,type:'ready'})
    }
    if (op==='answer') {
      if (msg.challenge==='question1') challenge(id,2)
      else events.push({id,type:'ready'})
    }
    return JSON.stringify(response)
  }
  if (asynchronous) window.webkit={messageHandlers:{termferry:{postMessage:async text=>bridge(text)}}}
  else window.TermFerry={request:bridge}
}

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,viewport:{width:360,height:650},isMobile:true,hasTouch:true})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',err=>errors.push(err.message))
    await page.addInitScript(mock,locale==='en')
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const tap=s=>page.locator(s).tap()
    const read=()=>page.evaluate(()=>window.flow)
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const home=async()=>{await back();await visible('.host-link:has-text("Database")')}
    const target=()=>tap('.host-link:has-text("Database")')
    // With the asynchronous bridge, switch to Hosts before the reply.
    // Only reselecting the owning tab may continue the route or ask for input.
    const start=async state=>{
      if (locale==='zh-CN') return tap('.auth .primary')
      await page.evaluate(()=>{window.flow.paused=true})
      await tap('.auth .primary')
      await page.waitForFunction(()=>window.flow.events.length>0)
      await tap('.tab-home')
      await page.evaluate(()=>{window.flow.paused=false})
      const tab='.tab-item:has(.tab-marker[data-state='+state+']) .tab-activate'
      await visible(tab)
      await visible('.host-link:has-text("Database")')
      assert.equal(await page.locator('dialog[open]').count(),0)
      if (state==='live') assert(!(await read()).calls.some(c=>c.host==='db.example'))
      await tap(tab)
    }
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    await tap('.tab-picker')
    await tap('.tf-session-picker .resume-link')
    assert.deepEqual((await read()).calls,[])
    await tap('.jump-prompt .primary')
    await visible('.auth .saved-hint')
    await start('live')
    await visible('.auth .fingerprint')
    const [probe,jump,via]=(await read()).calls
    assert.equal(probe.host,'hop.example')
    assert.equal(jump.op,'connectSaved')
    assert.equal(via.via,jump.id)
    await tap('.auth .primary')
    const pins=(await read()).value.pins
    assert.equal(pins['db.example:22'],'SHA256:'+'C'.repeat(43))
    assert.equal(pins['via/'+('a'.repeat(32))+'/db.example:22'],'SHA256:'+'B'.repeat(43))
    await tap('.auth .interactive')
    await start('waiting')
    await visible('.challenge')
    const login=(await read()).calls.at(-1)
    assert(login.interactive && !('password' in login) && !('slot' in login))
    assert.equal(login.via,jump.id)
    assert.equal(await page.locator('.challenge b').count(),0)
    await page.fill('.challenge input[type=text]','fixture-only')
    await page.fill('.challenge input[type=password]','one-time')
    await page.setViewportSize({width:320,height:260})
    await tap('.challenge .primary')
    await visible('.challenge:has-text("Code")')
    await page.fill('.challenge input','fixture-otp')
    await tap('.challenge .primary')
    await visible('.term-head .live')
    const completed=await read()
    assert.deepEqual(completed.calls.filter(c=>c.op==='answer').map(c=>[c.challenge,...c.answers]),
      [['question1','fixture-only','one-time'],['question2','fixture-otp']])
    assert(!/one-time|fixture-/.test(JSON.stringify(completed.value)))
    assert(!completed.calls.some(c=>c.op==='vaultSave'||c.op==='input'))
    await page.setViewportSize({width:1152,height:740})
    await home()
    await target()
    await tap('.auth .segmented button:last-child')
    await page.selectOption('.identity-select','c'.repeat(32))
    await tap('.auth .primary')
    await visible('.term-head .live')
    const auth=(await read()).calls.at(-1)
    assert.equal(auth.op,'connectIdentity')
    assert.equal(auth.via,jump.id)
    assert(!('privateKey' in auth))
    await home()
    await target()
    await tap('.auth .interactive')
    await tap('.auth .primary')
    await visible('.challenge')
    const id=(await read()).calls.at(-1).id
    await back()
    await visible('.term-head .closed')
    assert.deepEqual((await read()).calls.at(-1),{op:'close',id})
    await page.evaluate(id=>window.flow.events.push({type:'ready',id}),id)
    await home()
    await page.evaluate(()=>{window.flow.fail=true})
    await target()
    await visible('.auth[open] .red')
    await tap('.auth .primary')
    await visible('.auth[open] .red')
    const final=await read()
    for (const c of final.calls.filter(c=>c.host==='db.example')) assert.equal(c.via,jump.id)
    assert.equal(final.calls.filter(c=>c.host==='hop.example' && c.op==='probe').length,1)
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'jump trust, multi-round login, shared keys, cancellation and no direct fallback passed')
  }
} finally {await browser.close()}
