// Model the public account projection. No local or remote secret is sent
// through the page, even when the host overrides an identity's username.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(apple) {
  const id=n=>String(n).repeat(32)
  const fp='SHA256:'+'A'.repeat(43)
  const endpoint=h=>h.host+':'+h.port
  const hosts=['Bound','Choose','Review','Conflict'].map((label,i)=>({
    id:id(i+1),host:label.toLowerCase()+'.example',port:i===1?2222:22,
    label,username:'deploy',group:'',favorite:false,
  }))
  // A different SSH service at the same hostname needs its own pin.
  hosts[2].host=hosts[0].host
  hosts[2].port=2200
  const profile={version:1,language:'system',font:14,hosts:[],snippets:[],resume:[],pins:{}}
  const password={id:id(5),label:'Password',username:'admin',kind:'password',available:true,hostIds:[]}
  const key={id:id(6),label:'Signing key',username:'',kind:'key',available:true,hostIds:[]}
  const linked={ [hosts[0].id]:password.id,[hosts[2].id]:key.id,[hosts[3].id]:password.id }
  const data={...profile,hosts}
  const pins={[endpoint(hosts[0])]:fp,[endpoint(hosts[1])]:fp}
  const conflict=endpoint(hosts[3])
  const f=window.fixture={
    events:[],requests:[],generation:5,hold:false,busy:false,fp,
    identityList:[password,key,{id:id(7),label:'Not portable',username:'',kind:'keyFile',
      reason:'keyFile',available:false,hostIds:[]}],
  }
  const reply=(fields={})=>JSON.stringify({ok:true,...fields})
  const fail=error=>reply({ok:false,error})
  function status() {
    const identities={},hostMeta={},knownHosts=[]
    for (const item of f.identityList) item.hostIds=[]
    for (const h of hosts) {
      const item=f.identityList.find(v=>v.id===linked[h.id])
      if (item) {
        item.hostIds.push(h.id)
        hostMeta[h.id]={identityId:item.id}
        if (h===hosts[0]) hostMeta[h.id].theme='forest'
        if (item.available && h.username) identities[h.id]=item.kind
      }
      const k=endpoint(h)
      if (pins[k] || k===conflict) knownHosts.push({host:h.host,port:h.port,fingerprint:fp,conflict:k===conflict})
    }
    return reply({loggedIn:true,approved:true,busy:false,server:'https://sync.example',name:'Tablet',
      deviceId:id(8),managed:true,delegated:true,data,generation:f.generation,pending:0,fault:null,
      identities,hostMeta,identityList:f.identityList,knownHosts,accountPins:pins,pinConflicts:[conflict]})
  }
  const request=json=>{
    const m=JSON.parse(json)
    if (m.op==='poll') return reply({events:f.events.splice(0)})
    f.requests.push(m)
    if (m.op==='load') return reply({value:JSON.stringify({...profile,accountView:true})})
    if (m.op==='close' || m.op==='resize') return reply()
    if (m.op==='probe') {
      f.events.push({id:m.id,type:'fingerprint',fingerprint:fp})
      return reply()
    }
    if (m.op!=='sync') return fail('invalid')
    if (m.action==='status' || m.action==='run') {
      f.busy=f.hold && (m.action==='run' || f.busy)
      return f.busy?reply({busy:true}):status()
    }
    if (f.busy || m.generation!==f.generation) return fail('stale')
    if (m.action==='connect') {
      const h=hosts.find(v=>v.id===m.hostId)
      if (!h || h.host!==m.host || h.port!==m.port || pins[endpoint(h)]!==m.fingerprint ||
        !f.identityList.some(v=>v.id===(m.identityId ?? linked[h.id]) && v.available)) return fail('vault')
      f.events.push({id:m.id,type:'ready'})
      return reply()
    }
    if (m.action==='trust') {
      pins[endpoint(m)]=m.fingerprint
    } else if (m.action==='save') {
      if (m.binding) linked[m.binding.hostId]=m.binding.identityId
      Object.assign(data,m.data)
    } else return fail('invalid')
    f.generation++
    return status()
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,apple] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({locale,hasTouch:true,isMobile:true,
      viewport:apple?{width:320,height:568}:{width:1363,height:876}})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    await page.addInitScript(installBridge,apple)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const id=n=>String(n).repeat(32)
    const tap=selector=>page.locator(selector).tap()
    const card=label=>page.locator('.host-card').filter({hasText:label})
    const open=label=>card(label).locator('.host-link').tap()
    const wait=selector=>page.locator(selector).waitFor({state:'visible'})
    const read=()=>page.evaluate(()=>window.fixture)
    const actions=async name=>(await read()).requests.filter(m=>m.action===name)
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const disconnect=async()=>{
      await tap('.term-head .red')
      await tap('.alert .danger')
      await card('Bound').waitFor()
    }
    await card('Bound').waitFor()
    const initial=await read()
    assert(!initial.requests.some(m=>m.op==='probe' || m.action==='connect'))
    await open('Bound')
    await wait('.term-head .tab-marker.live')
    assert(!(await read()).requests.some(m=>m.op==='probe'))
    assert.equal((await actions('connect')).length,1)
    const [{id:session,cols,rows,...first}]=await actions('connect')
    assert(session && cols>0 && rows>0)
    assert.deepEqual(first,{op:'sync',action:'connect',hostId:id(1),host:'bound.example',port:22,
      username:'deploy',fingerprint:initial.fp,generation:initial.generation})
    await disconnect()

    // Bypass one-click sign-in from the host menu, without losing the
    // linked account or sending it before a deliberate confirmation.
    await card('Bound').dispatchEvent('contextmenu')
    await page.getByRole('button',{name:apple?'Choose sign-in method':'选择登录方式',exact:true}).tap()
    await wait('.auth .use-cloud[aria-pressed=true]')
    assert.equal(await page.inputValue('.auth input[type=text]'),'deploy')
    assert.equal((await actions('connect')).length,1)
    await back()

    // The user may pick a different account for one connection without
    // changing the association or treating that username as a new default.
    await open('Choose')
    await tap('.auth .use-cloud')
    assert.equal(await page.locator('.cloud-choice option[value="'+id(7)+'"]:enabled').count(),0)
    await page.selectOption('.auth .cloud-choice',id(6))
    await page.fill('.auth input[type=text]','reviewer')
    await tap('.auth .primary')
    await wait('.term-head .tab-marker.live')
    const once=(await actions('connect')).at(-1)
    assert.equal(once.hostId,id(2))
    assert.equal(once.identityId,id(6))
    assert.equal(once.port,2222)
    assert.equal(once.username,'reviewer')
    assert(!(await actions('save')).some(m=>m.binding))
    await disconnect()

    const bind=async(identityId)=>{
      await card('Choose').locator('.host-link').press('F2')
      await page.selectOption('.editor .cloud-binding',identityId ?? '')
      await tap('.editor .sheet-foot .subtle')
      await tap('.alert .danger')
      await page.locator('.editor[open]').waitFor({state:'hidden'})
      assert.deepEqual((await actions('save')).at(-1).binding,{hostId:id(2),identityId})
    }
    await bind(id(6))
    const probes=async()=>(await read()).requests.filter(m=>m.op==='probe').length
    const before=await probes()
    await open('Choose')
    await wait('.term-head .tab-marker.live')
    assert.equal(await probes(),before)
    assert.equal((await actions('connect')).at(-1).username,'deploy')
    await disconnect()
    await bind(null)
    await open('Choose')
    await wait('.auth .use-cloud')
    assert.equal(await probes(),before+1)
    await back()

    // A new endpoint needs explicit trust. A temporary decision cannot
    // unlock either a linked credential or the reusable account picker.
    await open('Review')
    await page.getByRole('button',{name:apple?'Trust once':'仅本次',exact:true}).tap()
    await wait('.auth input[type=password]')
    assert.equal(await page.locator('.auth .use-cloud').count(),0)
    assert.equal((await actions('trust')).length,0)
    await back()
    await open('Review')
    const generation=(await read()).generation
    await tap('.auth .primary')
    await wait('.auth .use-cloud[aria-pressed=true]')
    assert.deepEqual(await actions('trust'),[{op:'sync',action:'trust',host:'bound.example',
      port:2200,fingerprint:initial.fp,generation}])
    assert.equal((await actions('connect')).length,3)
    await tap('.auth .primary')
    await wait('.term-head .tab-marker.live')
    await disconnect()

    await open('Conflict')
    await wait('.auth .red')
    assert.equal(await page.locator('.auth input,.auth .use-cloud').count(),0)
    assert.equal((await actions('connect')).length,4)
    await back()

    // A login queued behind a pull must stop when the vault generation
    // advances, even if the public projection looks unchanged.
    await page.evaluate(()=>{
      window.fixture.hold=true
      window.dispatchEvent(new Event('termferryResume'))
    })
    await page.waitForFunction(()=>window.fixture.busy)
    await open('Bound')
    await wait('.term-head .tab-marker.opening')
    await page.evaluate(()=>{
      window.fixture.generation++
      window.fixture.hold=false
    })
    await wait('.session-pane.ended')
    assert.equal((await actions('connect')).length,4)
    const {requests}=await read()
    assert(!requests.some(m=>m.op.startsWith('connect') || m.op.startsWith('vault') || m.op==='save'))
    assert(!requests.some(m=>/"(password|privateKey|passphrase|identityList|accountPins)":/.test(JSON.stringify(m))))
    for (const m of await actions('save')) {
      assert.deepEqual(m.data.pins,{})
      assert(!JSON.stringify(m.data).includes('forest'))
    }

    // A host override follows that tab only. The xterm viewport, its margins
    // and the shared title bar must agree when switching either way.
    await page.reload()
    const colors=()=>page.evaluate(()=>{
      const panel=document.querySelector('.session-pane:not([hidden])')
      const bg=selector=>getComputedStyle(panel.querySelector(selector)).backgroundColor
      return [bg('.tf-terminal'),bg('.xterm-viewport'),
        getComputedStyle(document.querySelector('.term-head')).getPropertyValue('--term-bg').trim()]
    })
    const forest=['rgb(17, 38, 34)','rgb(17, 38, 34)','#112622']
    await open('Bound')
    await wait('.term-head .tab-marker.live')
    assert.deepEqual(await colors(),forest)
    await tap('.tab-new')
    await open('Choose')
    await tap('.auth .use-cloud')
    await page.selectOption('.auth .cloud-choice',id(6))
    await tap('.auth .primary')
    await wait('.term-head .tab-marker.live')
    assert.deepEqual(await colors(),['rgb(0, 0, 0)','rgb(0, 0, 0)','#000000'])
    await tap('.tab-item:has-text("Bound") .tab-activate')
    assert.deepEqual(await colors(),forest)
    assert.equal((await actions('connect')).length,2)
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'synced direct and one-time login, binding, trust, conflict and stale pull passed')
  }
} finally { await browser.close() }
