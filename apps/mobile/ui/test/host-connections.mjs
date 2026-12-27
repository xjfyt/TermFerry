// Only a local, deterministic bridge handles login. It increments the account
// generation after every save to catch a stale second login in a batch.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function install(cloud) {
  const hosts=['Alpha','Beta','Gamma','Delta','Echo','Foxtrot','Hotel','India','Zulu'].map((label,i)=>({
    id:(i+1).toString().repeat(32),label,host:label.toLowerCase()+'.example',
    port:22,username:'demo',group:'',favorite:false,
  }))
  if (!cloud) hosts[2].jumpId=hosts[3].id
  const key='SHA256:'+'A'.repeat(43)
  const pins=Object.fromEntries(hosts.map(h=>[h.host+':22',key]))
  const profile={version:1,font:14,language:'system',pins,hosts}
  const account={server:'https://sync.example',deviceId:'fixture',approved:true,loggedIn:true,generation:1,
    data:profile,accountPins:pins,identities:Object.fromEntries(hosts.map(h=>[h.id,'key']))}
  const f=window.batch={events:[],log:[]}
  const handle=text=>{
    const m=JSON.parse(text)
    const {op,id,host,action}=m
    const reply=body=>JSON.stringify({ok:true,...body})
    if (op==='load') return reply({value:JSON.stringify({...profile,accountView:cloud})})
    if (op==='poll') return reply({events:f.pause?[]:f.events.splice(0)})
    if (op==='sync' && action!=='connect') {
      if (action==='run' && f.switchLibrary) {
        f.switchLibrary=false
        account.approved=!account.approved
        account.generation++
      }
      if (action==='save') {
        account.generation++
        account.data=m.data
        if (f.replace) account.data.hosts[1].host='replacement.example'
      }
      return reply(account)
    }
    if (op==='vaultInfo') return reply({kind:'password'})
    if (op==='list') f.events.push({type:'directory',id,token:m.token,path:'/demo',entries:[],truncated:false})
    if (op==='probe') f.events.push({type:'fingerprint',id,fingerprint:key})
    if (op==='sync' || op.startsWith('connect') || op==='answer') {
      if (op==='sync' && account.generation!==m.generation) return reply({ok:false,error:'stale'})
      f.events.push(m.interactive?{id,type:'challenge',challenge:'test',name:'Verify',instructions:'',
        prompts:[{text:'Code',echo:false}]}:f.fail && host===f.fail?{id,type:'closed',reason:'auth'}:{id,type:'ready'})
    }
    f.log.push({op,id,host,via:m.via,generation:m.generation})
    return reply()
  }
  if (cloud) window.TermFerry={request:handle}
  else window.webkit={messageHandlers:{termferry:{postMessage:async text=>handle(text)}}}
}

const browser=await chromium.launch()
try {
  for (const cloud of [true,false]) {
    const locale=cloud?'zh-CN':'en'
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,
      viewport:cloud?{width:320,height:520}:{width:960,height:640}})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    await page.addInitScript(install,cloud)
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const tap=s=>page.locator(s).tap()
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const log=op=>page.evaluate(op=>window.batch.log.filter(m=>m.op===op),op)
    async function select(targets,files=false) {
      await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
      await tap('.host-link:has-text("'+targets[0]+'") .badge')
      for (const name of targets.slice(1)) await tap('.host-link:has-text("'+name+'")')
      await tap(files?'.selection-files':'.selection-connect')
      await visible('.batch-start')
      assert.equal(await page.locator('.connection-plan li').count(),targets.length)
      for (const op of ['sync','probe','connectSaved']) assert.deepEqual(await log(op),[])
    }
    if (cloud) {
      // Revoke and then re-approve the account while selecting. A tap
      // must not silently log in to the other library, even with equal IDs.
      await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
      await tap('.host-link:has-text("Alpha") .badge')
      for (let i=0;i<2;i++) {
        await page.evaluate(()=>{window.batch.switchLibrary=true;window.dispatchEvent(new Event('termferryResume'))})
        await page.waitForFunction(()=>!window.batch.switchLibrary && !document.querySelector('.picked'))
        await visible('.host-selection')
        await tap('.host-link:has-text("Beta")')
        await visible('.host-card.picked')
        for (const op of ['sync','probe','connectSaved']) assert.deepEqual(await log(op),[])
      }
      await select(['Alpha','Beta'])
      await back()
      assert.equal(await page.locator('.picked').count(),2)
      await tap('.selection-all')
      await tap('.selection-connect')
      assert(await page.isDisabled('.batch-start'))
      await back()
      assert.deepEqual(await log('sync'),[])

      await select(['Alpha','Beta','Gamma'],true)
      await tap('.batch-start')
      await visible('.files[open] .entries')
      const calls=await log('sync')
      assert.deepEqual(calls.map(c=>c.generation),[1,2,3])
      assert.deepEqual((await log('list')).map(c=>c.id),[calls[2].id])
      await tap('.tab-activate:has-text("Alpha")')
      await visible('.files[open] .entries')
      assert.deepEqual((await log('list')).map(c=>c.id),[calls[2].id,calls[0].id])

      for (const action of ['leave','stop','hide','fail','replace']) {
        await select(['Alpha','Beta'])
        await page.evaluate(action=>{
          if (action==='replace') window.batch.replace=true
          else if (action==='fail') window.batch.fail='alpha.example'
          else window.batch.pause=true
        },action)
        await tap('.batch-start')
        await page.waitForFunction(()=>window.batch.log.some(c=>c.op==='sync'))
        if (action==='replace') await visible('.toast')
        else if (action==='fail') await visible('.session-pane.ended')
        else {
          if (action==='stop') await tap('.batch-stop')
          if (action==='leave') await tap('.tab-home')
          if (action==='hide') await page.evaluate(()=>{
            Object.defineProperty(document,'hidden',{value:true,configurable:true})
            document.dispatchEvent(new Event('visibilitychange'))
            delete document.hidden
            document.dispatchEvent(new Event('visibilitychange'))
          })
          await page.evaluate(()=>{window.batch.pause=false})
          if (action!=='stop') await visible('.tab-marker[data-state=live]')
          else await visible('.host-heading')
        }
        assert.equal((await log('sync')).length,1)
        assert.deepEqual(await log('probe'),[])
      }
    } else {
      await select(['Alpha','Beta'])
      await tap('.batch-start')
      await visible('.auth .saved-hint')
      await back()
      assert.equal((await log('probe')).length,1)
      assert.deepEqual(await log('connectSaved'),[])

      await select(['Alpha','Gamma'])
      await tap('.batch-start')
      await visible('.auth .saved-hint')
      await tap('.auth .interactive')
      await tap('.auth .primary')
      await visible('.challenge[open]')
      assert.equal((await log('probe')).length,1)
      await page.fill('.challenge input','fixture')
      await tap('.challenge .primary')
      await tap('.jump-prompt .primary')
      await visible('.auth .saved-hint')
      await tap('.auth .primary')
      await visible('.auth .fingerprint')
      const jump=(await log('connectSaved'))[0]
      assert.equal(jump.host,'delta.example')
      const probes=await log('probe')
      assert.deepEqual(probes.map(m=>m.host),['alpha.example','delta.example','gamma.example'])
      assert.equal(probes[2].via,jump.id)
      await back()
      assert.equal(await page.locator('.tab-activate').count(),2)
    }
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'batch confirmation, sequential SSH login, SFTP and cancellation passed')
  }
} finally {await browser.close()}
