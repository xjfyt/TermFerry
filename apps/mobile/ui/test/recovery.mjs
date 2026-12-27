// The bootstrap reads only host IDs. A reload must not send a network request.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const browser=await chromium.launch()
try {
  for (const locale of ['en','zh-CN']) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:320,height:560}})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(4500)
    await page.addInitScript(()=>{
      const a={id:'a'.repeat(32),label:'Bastion',host:'jump.example',username:'demo',port:22,group:'',favorite:false}
      const b={...a,id:'b'.repeat(32),host:'target.example',label:'Target'}
      const fp='SHA256:'+'B'.repeat(43)
      const saved={version:1,hosts:[a,b],pins:{'jump.example:22':fp,'target.example:22':fp},font:14,language:'system'}
      const events=[]
      window.network=[]
      window.TermFerry={request(json){
        const {op,id,value}=JSON.parse(json)
        const response={ok:true}
        if (op==='load') response.value=localStorage.getItem('profile') || JSON.stringify(saved)
        if (op==='save') localStorage.setItem('profile',value)
        if (op==='probe' || op.startsWith('connect') || op==='input') window.network.push(op)
        if (op==='probe') events.push({id,type:'fingerprint',fingerprint:fp})
        if (op==='connect') events.push({id,type:'ready'})
        if (op==='poll') response.events=events.splice(0)
        return JSON.stringify(response)
      }}
    })
    const tap=s=>page.locator(s).tap()
    const wait=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const profile=()=>page.evaluate(()=>JSON.parse(localStorage.getItem('profile')))
    const network=()=>page.evaluate(()=>window.network)
    const editHost=name=>page.locator('.host-link:has(strong:text-is("'+name+'"))').press('F2')
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    await tap('.host-link:has-text("Target")')
    await page.fill('.auth input[type=password]','ephemeral')
    await tap('.auth .primary')
    await wait('.term-head .tab-marker.live')
    assert.deepEqual((await profile()).resume,['b'.repeat(32)])
    await page.reload()
    await wait('.host-card:has-text("Target")')
    assert.deepEqual(await network(),[])
    assert.equal(await page.textContent('.tab-picker .recover-count'),'1')
    assert.equal(await page.locator('.tab-item').count(),0)
    await tap('.tab-picker')
    await wait('.tf-session-picker .resume-link')
    await tap('.dismiss-resume')
    await page.locator('.resume-link').waitFor({state:'detached'})
    assert.deepEqual((await profile()).resume,[])
    assert.equal(await page.locator('.tab-picker .recover-count').count(),0)
    assert.equal(await page.textContent('.tab-picker .tab-count'),'0')
    assert.deepEqual(await network(),[])
    await back()
    await editHost('Target')
    await page.selectOption('.editor .jump-host','a'.repeat(32))
    await page.setViewportSize({width:840,height:480})
    await tap('.editor .sheet-foot .subtle')
    await tap('.alert .danger')
    await wait('.route-hint')
    assert.equal((await profile()).hosts[1].jumpId,'a'.repeat(32))
    await page.fill('.quick input','demo@target.example')
    await tap('.quick .solo')
    await wait('.quick-route .session-link')
    assert.deepEqual(await network(),[])
    await back()
    await page.fill('.quick input','')
    await editHost('Bastion')
    await tap('.editor .sheet-foot .red')
    await wait('.editor .toast')
    assert.equal((await profile()).hosts.length,2)
    await back()
    await editHost('Target')
    await page.selectOption('.editor .jump-host','')
    await tap('.editor .sheet-foot .subtle')
    await tap('.alert .danger')
    await page.locator('.editor').waitFor({state:'hidden'})
    assert.equal((await profile()).hosts[1].jumpId,undefined)
    await tap('.host-link:has-text("Target")')
    await page.fill('.auth input[type=password]','ephemeral')
    await tap('.auth .primary')
    await wait('.term-head .tab-marker.live')
    await tap('.term-head .red')
    await tap('.alert .danger')
    await wait('.host-card:has-text("Target")')
    await page.waitForFunction(()=>JSON.parse(localStorage.getItem('profile')).resume.length===0)
    assert(!JSON.stringify(await profile()).includes('ephemeral'))
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'cold start, dismiss, jump binding, dependency protection and explicit close passed')
  }
} finally {await browser.close()}
