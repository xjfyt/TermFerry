// Exercise the bundled settings screen with private, in-memory test records.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function bridge(apple) {
  const id='1'.repeat(32)
  const fingerprint='SHA256:'+'A'.repeat(43)
  const host={id,label:'Gateway',host:'jump.example',port:22,username:'me',group:'',favorite:false}
  const device={version:1,language:'system',font:14,hosts:[],snippets:[],resume:[],pins:{},accountView:true}
  const data={version:1,language:'system',font:14,hosts:[host],snippets:[],resume:[id],pins:{
    ['via/'+id+'/db.example:22']:fingerprint,
  }}
  const knownHosts=['jump.example','db.example','old.example'].map((host,i)=>({host,port:22,fingerprint,conflict:i===2}))
  const account={
    name:'Test tablet',approved:true,loggedIn:true,busy:false,generation:1,fault:null,managed:false,
    data,server:'https://sync.example/app/',lastSync:1710000000,pending:0,knownHosts,
    pinConflicts:['old.example:22','invalid.example:22'],accountPins:{'jump.example:22':fingerprint,'db.example:22':fingerprint},
  }
  const fixture=window.fixture={device,account,calls:[],locked:false}
  const request=json=>{
    const m=JSON.parse(json)
    fixture.calls.push(m)
    const reply=fields=>JSON.stringify({ok:true,...fields})
    if (m.op==='load') return reply({value:JSON.stringify(fixture.device)})
    if (m.op==='save') {
      if (fixture.locked) return JSON.stringify({ok:false,error:'storage'})
      fixture.device=JSON.parse(m.value)
      return reply({})
    }
    if (m.op==='sync') {
      if (m.action==='save') {
        account.data=m.data
        account.generation++
      }
      if (m.action==='forgetPin') {
        if (m.generation!==account.generation) return JSON.stringify({ok:false,error:'stale'})
        account.knownHosts=account.knownHosts.filter(r=>r.host!==m.host)
        delete account.accountPins[m.host+':'+m.port]
        account.generation++
      }
      return reply(account)
    }
    return JSON.stringify({ok:false,error:'invalid'})
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,apple] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:320,height:568}})
    page.setDefaultTimeout(4500)
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    await page.addInitScript(bridge,apple)
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const state=()=>page.evaluate(()=>window.fixture)
    const section=name=>tap('.prefs-menu [data-section='+name+']')
    async function resize(width,height) {
      await page.setViewportSize({width,height})
      const issues=await page.evaluate(()=>{
        const bad=[]
        for (const el of document.querySelectorAll('.settings button,.settings select,.settings input,.settings .prefs-content,.settings .prefs-menu')) {
          if (!el.offsetHeight) continue
          const box=el.getBoundingClientRect()
          if (box.left<0 || box.right>innerWidth+1) bad.push(el.className+' overflow')
          if (el.tagName==='BUTTON' && (box.width<44 || box.height<44)) bad.push(el.className+' too small')
        }
        return bad
      })
      assert.deepEqual(issues,[],width+'×'+height+' '+locale)
    }

    await tap('.nav button:last-child')
    assert.equal(await page.textContent('.prefs-account bdi'),'https://sync.example/app')
    assert(!(await page.locator('.prefs-content').isVisible()))
    await tap('.prefs-account .sync-open')
    await visible('dialog.sync-sheet')
    await back()
    await section('terminal')
    const desktop=page.locator('.prefs-desktop-theme')
    assert.equal(await desktop.inputValue(),'default')
    assert.match(await desktop.locator('option:checked').textContent(),/Homebrew/)
    assert.equal(await page.locator('.preview').evaluate(p=>getComputedStyle(p).color),'rgb(0, 255, 0)')
    await desktop.selectOption('desk-paper')
    await page.waitForFunction(()=>window.fixture.device.terminalPrefs?.theme==='desk-paper')
    assert.equal(await page.locator('.preview').evaluate(p=>getComputedStyle(p).backgroundColor),'rgb(255, 249, 232)')
    await desktop.selectOption('default')
    await page.waitForFunction(()=>!window.fixture.device.terminalPrefs)
    await tap('[data-theme=paper]')
    assert.equal(await desktop.inputValue(),'')
    await tap('.prefs-switch')
    await tap('.stepper button:last-child')
    for (const value of ['underline','shell','5000']) {
      await page.locator('select:has(option[value="'+value+'"])').selectOption(value)
    }
    await visible('.prefs-cursor.underline')
    const saved=await state()
    assert.equal(saved.account.data.font,15)
    assert.equal(saved.device.font,14)
    assert.deepEqual(saved.device.terminalPrefs,{theme:'paper',cursor:'underline',blink:false,scrollback:5000,toolbar:'shell'})
    assert(!('terminalPrefs' in saved.account.data))
    assert(!JSON.stringify(saved.device).includes('.example'))
    await page.evaluate(()=>{window.fixture.locked=true})
    await tap('[data-theme=black]')
    await visible('.toast')
    await visible('[data-theme=paper][aria-pressed=true]')
    await page.evaluate(()=>{window.fixture.locked=false})
    for (const [w,h] of [[320,240],[390,812],[720,480],[840,420],[1363,876]]) await resize(w,h)
    await section('trusted')
    await visible('.prefs-results .pin:has-text("old.example")')
    await visible('.prefs-results .prefs-row:has-text("invalid.example:22")')
    assert.equal(await page.locator('.pin').count(),4)
    assert.equal(await page.locator('.pin:has-text("old.example") button.red').count(),0)
    const search=page.locator('.prefs-search input')
    await search.fill('db.example')
    assert.equal(await page.locator('.pin').count(),2)
    await resize(320,240)
    assert.equal(await search.inputValue(),'db.example')
    await resize(390,812)
    const remove=page.locator('.pin button.red').first()
    await remove.tap()
    await tap('.alert .subtle')
    assert(!(await state()).calls.some(m=>m.action==='forgetPin'))
    await remove.tap()
    await tap('.alert .danger')
    await page.waitForFunction(()=>document.querySelectorAll('.pin').length===1)
    assert.equal(await search.inputValue(),'db.example')
    const {calls,account}=await state()
    const forgotten=calls.find(m=>m.action==='forgetPin')
    assert.deepEqual(forgotten,{op:'sync',action:'forgetPin',host:'db.example',port:22,
      fingerprint:'SHA256:'+'A'.repeat(43),generation:2})
    assert.equal(Object.keys(account.data.pins).length,1)
    assert(!(await state()).calls.some(m=>m.op==='vaultDelete'))
    await back()
    await section('general')
    await tap('.prefs-layout button:last-child')
    await page.locator('.prefs-row select').last().selectOption('recent')
    await page.locator('.prefs-row select').first().selectOption(locale==='en'?'zh':'en')
    await visible(locale==='en'?'html[lang=zh-CN] .prefs-content':'html[lang=en] .prefs-content')
    await tap('.prefs-clear')
    await tap('.alert .danger')
    await visible('.prefs-clear:disabled')
    assert.deepEqual((await state()).device.hostView,{list:true,sort:'recent'})
    assert.deepEqual((await state()).account.data.resume,[])
    await back()
    await section('about')
    await tap('.prefs-content .pref')
    await visible('.licenses')
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'settings panes, device preferences, host trust, session history and licenses passed')
  }
} finally {await browser.close()}
