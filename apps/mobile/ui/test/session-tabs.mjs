// Switch the same live shells between the full tab strip and compact picker.
// All network activity is emulated by the platform bridge below.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function bridge(apple) {
  const fp='SHA256:'+'A'.repeat(43)
  const hosts=Array.from({length:8},(_,i)=>({
    id:String(i+1).repeat(32),host:'node'+i+'.example',port:22,username:'demo',group:'',favorite:false,
    label:'Node '+i+(i===0?' 中文主机'.repeat(15):'')
  }))
  const pins=Object.fromEntries(hosts.map(h=>[h.host+':22',fp]))
  const local={version:1,font:14,language:'system',hosts,pins}
  const f=window.flow={events:[],opens:[],closes:[],input:[]}
  function request(json) {
    const {op,id}=JSON.parse(json)
    const response={ok:true}
    if (op==='load') response.value=JSON.stringify(local)
    if (op==='vaultInfo') response.kind='password'
    if (op==='poll') response.events=f.events.splice(0)
    if (op==='probe') f.events.push({type:'fingerprint',id,fingerprint:fp})
    if (op==='connectSaved') {
      f.opens.push(id)
      f.events.push({type:'ready',id},{type:'output',id,data:btoa('shell-'+f.opens.length+' $ ')})
    }
    if (op==='close') f.closes.push(id)
    if (op==='input') f.input.push(id)
    return JSON.stringify(response)
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,viewport:{width:1363,height:876},hasTouch:true,isMobile:true})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(5000)
    await page.addInitScript(bridge,locale==='en')
    const tap=s=>page.locator(s).tap()
    const wait=s=>page.locator(s).waitFor({state:'visible'})
    const flow=()=>page.evaluate(()=>window.flow)
    const resize=async(width,height)=>{
      await page.setViewportSize({width,height})
      await page.evaluate(()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done))))
      const bad=await page.evaluate(()=>{
        const header=document.querySelector('.term-head')
        const strip=header.querySelector('.tf-tabs-strip')
        const rect=strip.getBoundingClientRect()
        const item=strip.querySelector('.current').getBoundingClientRect()
        const issues=[]
        if (item.left<rect.left-1 || item.right>rect.right+1) issues.push('active tab clipped')
        if (header.scrollWidth>header.clientWidth) issues.push('header overflow')
        for (const b of header.querySelectorAll('button')) {
          if (b.offsetHeight && (b.offsetHeight<44 || b.offsetWidth<44)) issues.push(b.className)
        }
        return issues
      })
      assert.deepEqual(bad,[],locale+' '+width+'x'+height)
    }
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    for (let i=0;i<8;i++) {
      if (i>0) await tap('.tab-new')
      // Two independent shells can use the same saved host.
      await tap('.host-link:has-text("Node '+Math.min(i,6)+'")')
      await wait('.auth .saved-hint')
      await tap('.auth .primary')
      await wait('.term-head .dot.live')
      await wait('.session-pane:visible .xterm-rows:has-text("shell-'+(i+1)+'")')
      assert.equal(await page.locator('.tab-item').count(),i+1)
      assert(!await page.locator('.side').isVisible())
      await resize(1363,876)
    }
    assert.equal(await page.textContent('.tab-item.current bdi'),'2 · Node 6')
    await tap('.expand')
    await wait('.side .selected')
    for (const [width,height] of [[960,480],[840,480],[839,420],[600,260],[410,680],[320,240]]) {
      await resize(width,height)
    }
    await tap('.tab-activate:visible')
    await wait('.tf-session-picker')
    await tap('.tab-destination:has-text("Node 0")')
    await wait('.session-pane:visible .xterm-rows:has-text("shell-1")')
    await resize(320,568)
    await tap('.tab-activate:visible')
    await tap('.tf-session-picker .primary')
    await wait('.host-grid')
    await tap('.nav button:nth-of-type(2)')
    await tap('.main .session-link:has-text("Node 2")')
    await wait('.session-pane:visible .xterm-rows:has-text("shell-3")')
    await resize(1220,800)
    await tap('.expand')
    await tap('.tab-item:has-text("Node 1") .tab-activate')
    await wait('.session-pane:visible .xterm-rows:has-text("shell-2")')
    await page.evaluate(()=>window.flow.events.push({id:window.flow.opens[0],type:'closed',reason:'network'}))
    await wait('.tab-item:has-text("Node 0") .tab-marker[data-state=closed]')
    await tap('.tab-item:has-text("Node 2") .tab-close')
    await tap('.alert .subtle')
    assert.deepEqual((await flow()).closes,[])
    await tap('.tab-item:has-text("Node 2") .tab-close')
    await tap('.alert .danger')
    await page.waitForFunction(()=>document.querySelectorAll('.tab-item').length===7)
    await wait('.session-pane:visible .xterm-rows:has-text("shell-2")')
    const result=await flow()
    assert.equal(result.opens.length,8)
    assert.deepEqual(result.closes,[result.opens[2]])
    assert.deepEqual(result.input,[])
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'session tabs, compact picker, sidebar, disconnect and isolated close passed')
  }
} finally {await browser.close()}
