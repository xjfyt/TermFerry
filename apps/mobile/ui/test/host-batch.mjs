// All writes, clipboard actions and sync events stay inside the test page.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function install(cloud) {
  const id=n=>n.toString(16).padStart(32,'0')
  const hosts=['Alpha','Beta','Gateway','Target','Worker'].map((label,i)=>({
    id:id(i+1),label,host:i===1?'2001:db8::1':label.toLowerCase()+'.example',
    username:'demo',port:i?22:2200,group:i===4?'Lab':'',favorite:i===0,
  }))
  hosts[3].jumpId=hosts[2].id
  const fp='SHA256:'+'A'.repeat(43)
  const pins={'alpha.example:2200':fp,['via/'+id(1)+'/old.example:22']:fp,['via/'+id(3)+'/target.example:22']:fp}
  const profile={hosts,pins,resume:[id(1),id(2),id(3)],version:1,font:14,language:'system',snippets:[]}
  const account={approved:true,loggedIn:true,busy:false,generation:1,server:'https://sync.example',
    data:profile,groups:['Lab','Shared','Shared'].map((label,i)=>({id:id(20+i),label})),
    identities:{[id(1)]:'key'},readOnlyHosts:[{label:'Legacy',reason:'multiHop',host:'legacy.example',port:22}]}
  const f=window.batch={data:profile,copies:[],vault:[],writes:[],unexpected:[]}
  document.execCommand=cmd=>{
    if (cmd!=='copy') return false
    f.copies.push(document.activeElement.value)
    return !f.denyCopy
  }
  function handle(json) {
    const m=JSON.parse(json)
    const reply=body=>JSON.stringify({ok:true,...body})
    if (m.op==='load') return reply({value:JSON.stringify(cloud?
      {...profile,hosts:[],pins:{},resume:[],accountView:true}:profile)})
    if (m.op==='poll') return reply({events:[]})
    if (m.op==='vaultDelete') {
      f.vault.push(m.slot)
      return f.blockSlot===m.slot?reply({ok:false,error:'storage'}):reply()
    }
    if (m.op==='save' && !cloud) {
      f.data=JSON.parse(m.value)
      f.writes.push('local')
      return reply()
    }
    if (m.op==='sync' && cloud) {
      if (m.action==='save') {
        f.writes.push(m.generation)
        if (m.generation!==account.generation) return reply({ok:false,error:'stale'})
        account.data=f.data=m.data
        account.generation++
      } else if (m.action==='run' || m.action==='status') {
        if (f.hold) {
          f.pulling=true
          return reply({busy:true})
        }
        if (f.pulling) {
          f.data.hosts[0].label='Changed'
          account.generation++
          f.pulling=false
        }
      } else f.unexpected.push(m.action)
      return reply(account)
    }
    f.unexpected.push(m.op)
    return reply({ok:false,error:'unexpected'})
  }
  if (cloud) window.TermFerry={request:handle}
  else window.webkit={messageHandlers:{termferry:{postMessage:async text=>{
    if (f.pause && JSON.parse(text).op==='vaultDelete')
      await new Promise(resolve=>{window.resumeSave=resolve})
    return handle(text)
  }}}}
}

const browser=await chromium.launch()
try {
  for (const [cloud,locale,width,height] of [[false,'en',320,568],[true,'zh-CN',1180,800]]) {
    const page=await browser.newPage({locale,viewport:{width,height},isMobile:true,hasTouch:true})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    await page.addInitScript(install,cloud)
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const state=()=>page.evaluate(()=>window.batch)
    const host=name=>'.host-link:has(strong:text-is("'+name+'"))'
    const pick=async(first,...more)=>{
      await tap(host(first)+' .badge')
      for (const name of more) await tap(host(name))
    }
    const menu=async item=>{await tap('.selection-more');await tap('.selection-'+item)}
    const finish=async()=>{
      await tap('.host-batch[open] .batch-apply')
      await page.locator('.host-selection').waitFor({state:'hidden'})
      await page.locator('.host-batch[open]').waitFor({state:'hidden'})
    }
    const target=group=>'.batch-target[data-group="'+group+'"]'
    const initial=(await state()).data
    const [alpha,beta,gateway]=initial.hosts

    // Root selection includes collapsed groups and excludes read-only hosts.
    await pick('Alpha')
    await tap('.group-link:has-text("Lab")')
    await tap('.selection-delete')
    assert.equal(await page.locator('.batch-hosts li').count(),2)
    assert.match(await page.innerText('.batch-hosts'),/Worker/)
    await tap('.batch-cancel')
    await tap('.selection-all')
    await tap('.selection-delete')
    assert.equal(await page.locator('.batch-hosts li').count(),initial.hosts.length)
    assert(await page.isDisabled('.batch-delete .batch-apply'))
    assert.match(await page.innerText('.batch-error'),/Target/)
    await tap('.batch-cancel')
    await tap('.selection-cancel')
    assert.deepEqual((await state()).vault,[])
    assert.deepEqual((await state()).writes,[])

    // Jump hosts are not silently converted to direct SSH configuration.
    await pick('Alpha','Beta','Target')
    await menu('export')
    const config=await page.inputValue('.selection-config textarea')
    assert.match(config,/Host Alpha\n +HostName alpha\.example\n +User demo\n +Port 2200/)
    assert.match(config,/Host Beta\n +HostName 2001:db8::1/)
    assert.doesNotMatch(config,/Target|target\.example|SHA256|IdentityFile/)
    assert.deepEqual((await state()).copies,[])
    await page.evaluate(()=>window.termferryBack())
    await tap(host('Target'))
    await page.evaluate(()=>{window.batch.denyCopy=true})
    await menu('copy')
    const addresses='alpha.example:2200\n[2001:db8::1]:22'
    assert.equal(await page.inputValue('.batch-copy textarea'),addresses)
    await page.evaluate(()=>{window.batch.denyCopy=false})
    await finish()
    assert.deepEqual((await state()).copies,[addresses,addresses])

    await pick('Alpha','Beta')
    await tap('.selection-move')
    if (cloud) assert(await page.isDisabled(target('Shared')))
    assert(await page.isDisabled(target('')))
    await tap(target('Lab'))
    await finish()
    const moved=(await state()).data
    assert.deepEqual(moved.hosts,initial.hosts.map((h,i)=>i<2?{...h,group:'Lab'}:h))
    assert.deepEqual(moved.pins,initial.pins)
    assert.deepEqual(moved.resume,initial.resume)
    await tap('.group-link:has-text("Lab")')
    await pick('Alpha','Beta')
    await tap('.selection-move')
    await tap('.batch-new')
    await page.fill('.batch-name','Lab')
    assert(await page.isDisabled('.batch-apply'))
    await page.fill('.batch-name','Build')
    await finish()
    await tap('.host-home')
    await tap('.group-link:has-text("Build")')
    await pick('Alpha')
    await tap('.selection-all')
    await tap('.selection-move')
    await tap(target(''))
    await finish()
    if (await page.isVisible('.host-home')) await tap('.host-home')
    assert.deepEqual((await state()).data,initial)
    assert.deepEqual((await state()).vault,[])
    assert.equal((await state()).writes.length,3)

    await pick('Alpha')
    await menu('duplicate')
    await page.fill('.batch-name','AlphaCopy')
    await finish()
    const copy=(await state()).data.hosts.at(-1)
    assert.notEqual(copy.id,alpha.id)
    assert.deepEqual(copy,{...alpha,id:copy.id,label:'AlphaCopy',favorite:false})
    assert.deepEqual((await state()).vault,[])
    if (cloud) {
      // A pull started before the form opened must invalidate the selection.
      await page.evaluate(()=>{window.batch.hold=true;window.dispatchEvent(new Event('termferryResume'))})
      await page.waitForFunction(()=>window.batch.pulling)
      await pick('Alpha','Beta')
      await tap('.selection-move')
      await tap(target('Lab'))
      await page.evaluate(()=>{window.batch.hold=false})
      await page.locator(host('Changed')).waitFor()
      await tap('.batch-apply')
      assert(await page.isDisabled('.batch-apply'))
      assert.equal((await state()).writes.length,4)
      await tap('.batch-cancel')
      assert(await page.isDisabled('.selection-delete'))
      await tap('.selection-cancel')
    }
    await pick(cloud?'Changed':'Alpha','Beta')
    await tap('.selection-delete')
    assert.equal(await page.locator('.batch-hosts li').count(),2)
    assert.equal((await state()).writes.length,4)
    if (!cloud) {
      await page.evaluate(id=>{window.batch.blockSlot=id;window.batch.pause=true},beta.id)
      await tap('.batch-apply')
      await page.waitForFunction(()=>!!window.resumeSave)
      assert(await page.isDisabled('.batch-delete .sheet-head button'))
      await page.evaluate(()=>window.termferryBack())
      await page.keyboard.press('Escape')
      assert(await page.isVisible('.batch-delete[open]'))
      await page.evaluate(()=>{window.batch.pause=false;window.resumeSave()})
      await page.locator('.batch-error').waitFor()
      assert.equal((await state()).writes.length,4)
      assert.equal((await state()).data.hosts.length,6)
      await page.evaluate(()=>{window.batch.blockSlot=undefined})
    }
    await finish()
    const final=await state()
    assert.equal(final.data.hosts.length,4)
    assert(!final.data.hosts.some(h=>[alpha.id,beta.id].includes(h.id)))
    assert.deepEqual(final.data.resume,[gateway.id])
    assert.deepEqual(Object.keys(final.data.pins).sort(),['alpha.example:2200','via/'+gateway.id+'/target.example:22'])
    assert.deepEqual(final.vault,cloud?[]:[alpha.id,beta.id,alpha.id,beta.id])
    assert.deepEqual(final.writes,cloud?[1,2,3,4,6]:Array(5).fill('local'))
    assert.deepEqual(final.unexpected,[])
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'host selection, group changes, export, copy, duplication and guarded deletion passed')
  }
} finally {await browser.close()}
