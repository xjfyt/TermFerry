// Exercise the actual editor with device-local, synthetic profiles. Keep
// keyboard resizing and in-flight native writes independent of wall time.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(apple) {
  const hosts=['Alpha','Beta'].map((label,i)=>({
    id:String(i+1).repeat(32),label,host:label.toLowerCase()+'.example',port:22,
    username:'demo',group:'',favorite:false,...(i?{options:{tags:['sample']}}:{}),
  }))
  const state=window.fixture={
    profile:{version:1,language:'system',font:14,hosts,resume:[],snippets:[],pins:{}},
    fail:false,writes:0,network:[],
  }
  const request=json=>{
    const {op,value}=JSON.parse(json)
    const reply=fields=>JSON.stringify({ok:true,...fields})
    if (op==='load') return reply({value:JSON.stringify(state.profile)})
    if (op==='save') {
      state.writes++
      if (state.fail) return reply({ok:false,error:'storage'})
      state.profile=JSON.parse(value)
    }
    if (op==='poll') return reply({events:[]})
    if (op==='probe' || op.startsWith('connect')) state.network.push(op)
    return reply({identities:[]})
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>{
    if (state.hold && JSON.parse(json).op==='save')
      await new Promise(resolve=>{window.finishSave=resolve})
    return request(json)
  }}}}
  else window.TermFerry={request}
}

function geometry() {
  const q=selector=>document.querySelector(selector)
  const box=node=>node.getBoundingClientRect()
  const editor=q('dialog.editor[open]')
  const panel=box(editor)
  const bad=[]
  if (editor.matches(':modal')) bad.push('modal')
  if (Math.abs(panel.right-innerWidth)>1 || Math.abs(panel.bottom-innerHeight)>1)
    bad.push('detached from edge')
  if (innerWidth>=760) {
    const main=box(q('.main'))
    if (panel.width<280 || main.width<240 || main.right>panel.left+1 || !box(q('.host-card')).height)
      bad.push('host directory obscured')
    for (const node of document.querySelectorAll('.host-tools button,.quick input,.host-card')) {
      const bounds=box(node)
      if (bounds.height && (bounds.left<main.left-1 || bounds.right>panel.left+1))
        bad.push(node.className+' outside directory')
    }
  } else if (Math.abs(panel.left)>1 || Math.abs(panel.top)>1) bad.push('not full screen')
  const head=box(editor.querySelector('.sheet-head'))
  const body=box(editor.querySelector('.sheet-body'))
  const foot=box(editor.querySelector('.sheet-foot'))
  if (head.top<panel.top-1 || head.bottom>body.top+1 || body.height<44 ||
      body.bottom>foot.top+1 || foot.bottom>innerHeight+1) bad.push('editor controls obscured')
  for (const node of editor.querySelectorAll('input,textarea,select,button')) {
    const r=box(node)
    if (r.height && (r.left<panel.left-1 || r.right>panel.right+1)) bad.push(node.className+' outside editor')
  }
  return bad
}

const browser=await chromium.launch()
try {
  for (const [locale,apple] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({locale,hasTouch:true,isMobile:true,viewport:{width:1180,height:760},
      reducedMotion:apple?'reduce':'no-preference'})
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    page.setDefaultTimeout(4000)
    await page.addInitScript(installBridge,apple)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=selector=>page.locator(selector).tap()
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const read=()=>page.evaluate(()=>window.fixture)
    const panel=page.locator('dialog.editor[open]')
    const name=panel.locator('.edit-name')
    const save=()=>tap('.editor .sheet-foot .subtle')
    const closed=async()=>{
      await panel.waitFor({state:'hidden'})
      assert.equal(await page.locator('dialog[open]').count(),0)
    }
    const resize=async(width,height)=>{
      await page.setViewportSize({width,height})
      await panel.evaluate(async node=>{
        await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))
        await Promise.allSettled(node.querySelector('.sheet-body').getAnimations().map(a=>a.finished))
      })
      assert.deepEqual(await page.evaluate(geometry),[],locale+' '+width+'×'+height)
    }
    await tap('.new-host')
    await resize(1180,760)
    if (apple) assert.equal(await panel.locator('.sheet-body').evaluate(n=>getComputedStyle(n).animationName),'none')
    await name.fill('Unsaved')
    await tap('.editor-close')
    await tap('.editor-discard[open] .subtle')
    assert.equal(await name.inputValue(),'Unsaved')
    await page.keyboard.press('Escape')
    await tap('.editor-discard[open] .danger')
    await closed()
    assert.equal((await read()).writes,0)

    await page.locator('.host-link').filter({hasText:'Alpha'}).locator('.badge').tap()
    await tap('.selection-edit')
    assert.equal(await name.inputValue(),'Alpha')
    const field=await name.elementHandle()
    await name.fill('Edited')
    await tap('.editor .pick-group')
    await page.fill('.editor .group-search','Uncommitted')
    await back()
    assert.equal(await page.locator('.editor-picker,.editor-discard[open]').count(),0)
    assert.equal(await panel.locator('.edit-group').inputValue(),'')
    assert.equal(await name.inputValue(),'Edited')
    for (const [width,height] of [[1363,876],[909,1363],[840,610],[839,610],[768,1024],[760,480],
      [759,480],[390,844],[390,310],[320,240],[600,260],[840,340],[1180,760]]) {
      await resize(width,height)
      assert(await field.evaluate(el=>el.isConnected && el.value==='Edited'),'lost draft during resize')
    }
    await back()
    await page.locator('.editor-discard[open]').waitFor()
    await back()
    assert.equal(await name.inputValue(),'Edited')
    await page.evaluate(()=>{window.fixture.fail=true})
    await save()
    await page.locator('.editor .toast').waitFor()
    assert.equal(await name.inputValue(),'Edited')
    assert.equal((await read()).profile.hosts[0].label,'Alpha')
    await page.evaluate(hold=>Object.assign(window.fixture,{fail:false,hold}),apple)
    await save()
    if (apple) {
      await page.waitForFunction(()=>!!window.finishSave)
      await back()
      assert(await panel.isVisible())
      assert.equal(await page.locator('.editor-discard[open]').count(),0)
      await page.evaluate(()=>window.finishSave())
    }
    await closed()
    const saved=await read()
    assert.equal(saved.writes,2)
    assert.equal(saved.profile.hosts[0].label,'Edited')
    // Even the old quick-connect affordance must only switch editors while
    // a panel is present. Neither choosing another host nor searching logs in.
    await page.locator('.host-link').filter({hasText:'Edited'}).press('F2')
    await name.fill('Uncommitted')
    const beta=page.locator('.host-link').filter({hasText:'Beta'})
    await beta.tap()
    await tap('.editor-discard[open] .subtle')
    assert.equal(await name.inputValue(),'Uncommitted')
    await beta.tap()
    await tap('.editor-discard[open] .danger')
    assert.equal(await name.inputValue(),'Beta')
    const search=page.locator('.host-heading .quick input')
    await search.fill('alpha.example')
    await search.press('Enter')
    assert.equal(await name.inputValue(),'Edited')
    await search.fill('')
    await resize(320,240)
    await back()
    await closed()
    // Switching tabs in wide mode must explicitly settle the old draft.
    await page.setViewportSize({width:1180,height:760})
    await tap('.new-host')
    await name.fill('Not saved')
    await tap('.nav button:last-child')
    await tap('.editor-discard[open] .subtle')
    assert.equal(await name.inputValue(),'Not saved')
    await tap('.nav button:last-child')
    await tap('.editor-discard[open] .danger')
    await closed()
    await page.locator('#app[data-page=settings]').waitFor()
    assert.equal((await read()).writes,2)
    assert.deepEqual((await read()).network,[])
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'host editor docking, resize, draft protection, failed write and retry passed')
  }
} finally { await browser.close() }
