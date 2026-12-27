// Exercise the bundled page through each public host bridge. The fixture has
// no credentials, storage key, OAuth callback URL or account token to return.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(asyncBridge) {
  const saved={id:'1'.repeat(32),host:'desk.example',label:'Desk',username:'demo',port:22,group:'Lab',favorite:false}
  const local={...saved,id:'2'.repeat(32),host:'tablet.example',label:'Tablet',favorite:true}
  const profile={version:1,font:14,language:'system',hosts:[saved],pins:{},snippets:[],resume:[]}
  const f=window.fixture={
    local:{...profile,hosts:[local],pins:{'tablet.example:22':'SHA256:'+'C'.repeat(43)},
      snippets:[{id:'3'.repeat(32),name:'Local command',command:'echo local-only'}],resume:[local.id]},
    data:profile,requests:[],events:[],pending:0,generation:1,server:'',name:'',
    loggedIn:false,approved:false,offline:false,fault:null,job:null,review:[],
    fingerprint:'SHA256:'+'B'.repeat(43),
    peer:{name:'Other tablet',platform:'android',version:'0.4.0',approved:false,revoked:false,
      id:'12345678-0123-4567-8901-234567890abc',lastActive:null,pairing:'BEEF01234567CAFE'}
  }
  const request=json=>{
    const message=JSON.parse(json)
    const {op,id,action}=message
    const reply=(extra={})=>JSON.stringify({ok:true,...extra})
    const error=reason=>reply({ok:false,error:reason})
    if (op==='poll') return reply({events:f.events.splice(0)})
    f.requests.push(message)
    if (op==='load') return reply({value:JSON.stringify(f.local)})
    if (op==='save') {
      f.local=JSON.parse(message.value)
      return reply()
    }
    if (op==='probe') {
      f.events.push({id,type:'fingerprint',fingerprint:f.fingerprint})
      return reply()
    }
    if (op==='close' || op==='resize') return reply()
    if (op!=='sync') return error('invalid')
    if (action==='connect') {
      if (!f.approved || message.hostId!==saved.id || message.fingerprint!==f.data.pins['desk.example:22'])
        return error('vault')
      f.events.push({id,type:'ready'})
      return reply()
    }
    if (action==='save') {
      if (!f.approved || f.generation!==message.generation) return error('stale')
      f.data=message.data
      f.pending++
      f.generation++
    } else if (action==='logout') {
      f.approved=f.loggedIn=false
      f.fault=null
    } else if (action==='cancel') {
      f.job=null
      f.fault='cancelled'
    } else if (action==='acceptRemote') {
      if (!f.approved || message.generation!==f.generation) return error('stale')
      f.review=f.review.filter(c=>c.id!==message.id)
      f.generation++
    } else if (action!=='status') {
      if (f.job) return error('busy')
      f.job=message
      return reply({busy:true})
    } else if (f.job && !f.pause) {
      const task=f.job
      f.job=null
      f.fault=f.offline?'network':null
      if (!f.offline) switch (task.action) {
        case 'login':
          f.server=task.server
          f.name=task.name
          f.loggedIn=true
          break
        case 'run':
          f.approved=f.loggedIn && !!f.granted
          f.pending=0
          break
        case 'devices': break
        case 'approve':
          if (task.id===f.peer.id && task.pairing===f.peer.pairing) f.peer.approved=true
          else f.fault='approval'
          break
        case 'revoke':
          if (task.id===f.peer.id) f.peer.revoked=true
          break
        default: return error('invalid')
      }
    }
    if (f.job) return reply({busy:true})
    return reply({busy:false,loggedIn:f.loggedIn,approved:f.approved,server:f.server,name:f.name,
      generation:f.generation,deviceId:'f49ac44e-fc52-4814-acea-9385a31a7442',managed:false,
      delegated:false,fault:f.fault,pairing:f.loggedIn?'0123456789ABCDEF':undefined,
      ...(f.approved?{data:f.data,skipped:0,identities:{[saved.id]:'password'},pending:f.pending,
        lastSync:1725000000,conflicts:f.review.length,review:f.review,devices:[f.peer]}:{})})
  }
  if (asyncBridge) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,asyncBridge] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({viewport:{width:320,height:568},isMobile:true,hasTouch:true,locale})
    const errors=[]
    page.setDefaultTimeout(6000)
    page.on('pageerror',e=>errors.push(e.message))
    await page.addInitScript(installBridge,asyncBridge)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const hidden=s=>page.locator(s).waitFor({state:'hidden'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const read=()=>page.evaluate(()=>window.fixture)
    const set=patch=>page.evaluate(patch=>Object.assign(window.fixture,patch),patch)
    const actions=async action=>(await read()).requests.filter(m=>m.op==='sync' && m.action===action)
    const show=async()=>{
      await tap('.host-heading .sync-open')
      await visible('dialog.sync-sheet')
    }
    const resize=async(width,height)=>{
      await page.setViewportSize({width,height})
      const overflow=await page.evaluate(()=>Array.from(document.querySelectorAll('dialog[open] input,dialog[open] button'))
        .filter(el=>el.offsetHeight && (el.getBoundingClientRect().left< -1 || el.getBoundingClientRect().right>innerWidth+1))
        .map(el=>el.className))
      assert.deepEqual(overflow,[],locale+' '+width+'×'+height)
    }
    const openLab=()=>tap('.group-link:has-text("Lab")')
    await openLab()
    await visible('.host-link:has-text("Tablet")')
    const initial=(await read()).local
    assert.deepEqual((await read()).requests.map(m=>m.op),['load'])
    await show()
    await page.fill('.sync-server','http://sync.example')
    await tap('.sync-login')
    await visible('.sync-sheet .toast')
    assert.equal((await actions('login')).length,0)
    await page.fill('.sync-server','https://sync.example')
    await page.fill('.sync-name','Example phone')
    await resize(320,240)
    assert.equal(await page.inputValue('.sync-name'),'Example phone')
    for (const selector of ['.sync-server','.sync-name','.sync-port summary']) {
      const rect=await page.locator(selector).evaluate(field=>{
        field.scrollIntoView({block:'center'})
        const {top,bottom}=field.getBoundingClientRect()
        const head=document.querySelector('.sync-sheet .sheet-head').getBoundingClientRect()
        const foot=document.querySelector('.sync-sheet .sheet-foot').getBoundingClientRect()
        return {top,bottom,head:head.bottom,foot:foot.top}
      })
      assert(rect.top>=rect.head && rect.bottom<=rect.foot,selector+' under header or footer')
    }
    await tap('.sync-port summary')
    await page.fill('.sync-port input','1023')
    await tap('.sync-login')
    assert.equal((await actions('login')).length,0)
    await page.fill('.sync-port input','31337')
    await resize(320,568)
    await set({pause:true})
    await tap('.sync-login')
    await tap('.sync-stop')
    await visible('.sync-error')
    assert.equal((await actions('cancel')).length,1)
    assert.equal(await page.inputValue('.sync-port input'),'31337')
    await set({pause:false})
    await tap('.sync-login')
    await visible('.sync-pairing')
    assert.equal(await page.textContent('.sync-pairing'),'0123456789ABCDEF')
    assert.equal((await actions('login'))[0].name,'Example phone')
    assert.equal((await actions('login'))[0].port,31337)
    assert.equal(await page.locator('.sync-copy-open').count(),0)
    assert.equal((await actions('save')).length,0)
    await set({granted:true})
    await tap('.sync-run')
    await visible('.sync-cloud[aria-pressed=true]')
    assert.equal((await actions('save')).length,0)
    await resize(320,240)
    await resize(1024,768)

    // Device approval requires the complete matching code. Revocation is confirmed separately.
    await tap('.sync-devices')
    await tap('.sync-device .subtle')
    await page.fill('.approve-device input','DEAD01234567CAFE')
    await tap('.approve-device .primary')
    await visible('.approve-device .toast')
    assert.equal((await actions('approve')).length,0)
    await page.fill('.approve-device input','beef-0123-4567-cafe')
    await tap('.approve-device .primary')
    await visible('.sync-device .red')
    assert.equal((await read()).peer.approved,true)
    await tap('.sync-device .red')
    await tap('.alert .danger')
    await visible('.sync-device')
    assert.equal((await read()).peer.revoked,true)
    await tap('.sync-sheet .sheet-foot .subtle')
    await back()
    await openLab()
    await visible('.host-link:has-text("Desk")')
    assert.equal(await page.locator('.host-link:has-text("Tablet")').count(),0)

    // Trust once cannot unlock the synced password. Saving the pin enables
    // it, but starting a connection still takes a separate user action.
    await tap('.host-link')
    await page.getByRole('button',{name:locale==='zh-CN'?'仅本次':'Trust once',exact:true}).tap()
    await visible('.auth input[type=password]')
    assert.equal(await page.locator('.auth .use-cloud').count(),0)
    await back()
    await tap('.host-link')
    await tap('.auth .primary')
    await visible('.use-cloud[aria-pressed=true]')
    await resize(320,568)
    assert.equal(await page.locator('.auth input[type=password]').count(),0)
    assert.equal((await actions('connect')).length,0)
    assert.equal((await read()).data.pins['desk.example:22'],(await read()).fingerprint)
    await tap('.auth .primary')
    await visible('.term-head .tab-marker.live')
    const [{id,rows,cols,generation:version,...connection}]=await actions('connect')
    assert(id && rows>0 && cols>0)
    assert(Number.isSafeInteger(version))
    assert.deepEqual(connection,{op:'sync',action:'connect',hostId:'1'.repeat(32),host:'desk.example',
      username:'demo',port:22,fingerprint:(await read()).fingerprint})
    await tap('.term-head .red')
    await tap('.alert .danger')
    await visible('.host-link')
    await set({fingerprint:'SHA256:'+'X'.repeat(43)})
    await tap('.host-link')
    await visible('.auth .red')
    assert.equal(await page.locator('.use-cloud').count(),0)
    assert.equal((await actions('connect')).length,1)
    await back()

    // A failed pull keeps the durable edit and offers an explicit retry.
    await set({offline:true})
    await page.locator('.host-link').press('F2')
    await page.locator('.editor input').first().fill('Edited desk')
    await tap('.editor .sheet-foot .subtle')
    await visible('.host-link:has-text("Edited desk")')
    await show()
    await tap('.sync-run')
    await visible('.sync-error')
    assert((await read()).pending>0)
    assert.equal((await read()).data.hosts[0].label,'Edited desk')
    await set({offline:false})
    await tap('.sync-run')
    await visible('.sync-numbers')
    await hidden('.sync-error')
    assert.equal((await read()).pending,0)

    // Reviewing, declining and accepting a conflict should affect only
    // the selected version. Never copy desktop pins into mobile trust.
    const generation=(await read()).generation
    const conflict='f787cee1-98c9-486e-8108-4b094daaf38e'
    await set({review:[{id:conflict,local:{kind:'pin',label:''},remote:null}]})
    await tap('.sync-run')
    await tap('.sync-conflicts')
    await tap('.sync-review .subtle')
    await tap('.alert .subtle')
    assert.equal((await actions('acceptRemote')).length,0)
    await tap('.sync-review .subtle')
    await tap('.alert .danger')
    await visible('.sync-copy-open')
    await hidden('.sync-conflicts')
    assert.deepEqual(await actions('acceptRemote'),[{op:'sync',action:'acceptRemote',id:conflict,generation}])
    assert.equal((await read()).data.pins['desk.example:22'],'SHA256:'+'B'.repeat(43))

    await tap('.sync-copy-open')
    assert(await page.locator('.copy-submit').isDisabled())
    await page.locator('.copy-host input').check()
    assert(!await page.locator('.copy-snippet input').isChecked())
    await resize(320,240)
    assert(await page.locator('.copy-host input').isChecked())
    await resize(840,480)
    await tap('.copy-submit')
    await hidden('.sync-copy')
    await visible('.sync-numbers')
    const {data}=await read()
    assert.equal(data.hosts.length,2)
    assert.equal(data.hosts[1].host,'tablet.example')
    assert.notEqual(data.hosts[1].id,initial.hosts[0].id)
    assert.equal(data.hosts[1].favorite,false)
    assert.deepEqual(data.resume,[])
    assert.deepEqual(data.snippets,[])
    assert(!Object.hasOwn(data.pins,'tablet.example:22'))
    await back()
    await visible('.host-link:has-text("Tablet")')
    assert.equal(await page.locator('.host-link').count(),2)
    await show()
    await tap('.sync-local')
    await visible('.sync-local[aria-pressed=true]')
    await back()
    await openLab()
    assert.equal(await page.locator('.host-link').count(),1)
    assert.equal(await page.locator('.star,.edit-host').count(),0)
    assert.equal((await read()).local.hosts[0].favorite,true)
    await show()
    await tap('.sync-cloud')
    await visible('.sync-cloud[aria-pressed=true]')
    await tap('.sync-logout')
    await tap('.alert .danger')
    await visible('.sync-login')
    await back()
    await openLab()
    await visible('.host-link:has-text("Tablet")')
    const final=await read()
    assert.equal(final.loggedIn,false)
    assert.deepEqual(final.local,initial)
    assert(!final.requests.some(m=>m.op.startsWith('vault') || m.op.startsWith('connect')))
    for (const m of final.requests) {
      if (m.op==='save') assert(!m.value.includes('desk.example'))
      if (m.op==='sync') assert(!JSON.stringify(m).includes('local-only'))
    }
    assert.deepEqual(errors,[])
    console.log(locale,'sign-in cancellation, approval, library isolation, synced login, offline retry, conflicts and sign-out passed')
    await page.close()
  }
} finally {await browser.close()}
