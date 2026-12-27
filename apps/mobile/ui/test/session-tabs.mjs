// The same live shells must be reachable from every page, at every width.
// All network activity is emulated by the platform bridge below.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function bridge(apple) {
  const fp='SHA256:'+'A'.repeat(43)
  // A separate group provides enough results to scroll even on a tablet.
  const hosts=Array.from({length:55},(_,i)=>({
    id:(i+1).toString(16).padStart(32,'0'),host:'node'+i+'.example',port:22,
    username:'demo',group:i<7?'':'Lab',favorite:false,
    label:i<7?'Node '+i+(i===0?' 中文主机'.repeat(15):''):'Archive '+i
  }))
  const pins=Object.fromEntries(hosts.map(h=>[h.host+':22',fp]))
  const local={version:1,font:14,language:'system',hosts,pins}
  const f=window.flow={events:[],opens:[],closes:[],input:[]}
  function request(json) {
    const {op,id,data,token}=JSON.parse(json)
    const response={ok:true}
    if (op==='load') response.value=JSON.stringify(local)
    if (op==='vaultInfo') response.kind='password'
    if (op==='identityList') response.identities=[]
    if (op==='poll') response.events=f.events.splice(0)
    if (op==='probe') f.events.push({type:'fingerprint',id,fingerprint:fp})
    if (op==='connectSaved') {
      f.opens.push(id)
      f.events.push({type:'ready',id},{type:'output',id,data:btoa('shell-'+f.opens.length+' $ ')})
    }
    if (op==='close') f.closes.push(id)
    if (op==='list') f.events.push({type:'directory',token,id,path:'/demo',entries:[],truncated:false})
    if (op==='input') f.input.push([id,atob(data)])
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
    const shell=n=>wait('.session-pane:visible .xterm-rows:has-text("shell-'+n+'")')
    const tabs=page.locator('#app > .term-head .tf-tabs-strip .tab-item')
    const focusShell=()=>page.locator('.session-pane:visible .xterm-helper-textarea').focus()
    const shortcut=key=>page.keyboard.press('Control+Shift+'+key)
    const checkTabs=async(count,active,files=false)=>{
      const {width,height}=page.viewportSize()
      await wait('#app > .term-head')
      await page.evaluate(()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done))))
      assert.equal(await tabs.count(),count)
      assert.equal(await page.textContent('.tab-picker .tab-count'),String(count))
      assert.equal(await page.locator('.tab-home[aria-current=page]').count(),Number(!active && !files))
      assert.equal(await page.locator('.tab-sftp[aria-current=page]').count(),Number(files))
      assert.equal(await page.locator('.tab-item.current').count(),active?1:0)
      assert.equal(await page.locator('.session-pane:visible').count(),active?1:0)
      const bad=await page.evaluate(()=>{
        const header=document.querySelector('.term-head')
        const strip=header.querySelector('.tf-tabs-strip')
        const rect=strip.getBoundingClientRect()
        const item=strip.querySelector('.current')?.getBoundingClientRect()
        const issues=[]
        if (item && (item.left<rect.left-1 || item.right>rect.right+1)) issues.push('active tab clipped')
        if (header.scrollWidth>header.clientWidth) issues.push('header overflow')
        for (const selector of ['.tab-home','.tab-sftp','.tab-new','.tab-picker']) {
          const r=header.querySelector(selector)?.getBoundingClientRect()
          if (!r?.height || r.left< -1 || r.right>innerWidth+1) issues.push(selector+' unavailable')
        }
        for (const tab of strip.querySelectorAll('.tab-item')) {
          const btn=tab.querySelector('.tab-activate')
          if (!btn?.offsetWidth) issues.push('hidden tab')
          if (btn?.querySelector('.dot')) issues.push('unexpected status dot')
          if (!btn?.querySelector('.tab-marker .glyph')?.offsetWidth) issues.push('missing server artwork')
          if (btn?.querySelector('bdi')?.offsetWidth<24) issues.push('no room for the host name')
        }
        if (innerWidth<=410 && strip.childElementCount===8 &&
          (strip.scrollWidth<=strip.clientWidth || !['auto','scroll'].includes(getComputedStyle(strip).overflowX)))
          issues.push('strip cannot scroll')
        for (const b of header.querySelectorAll('button')) {
          if (b.offsetHeight && (b.offsetHeight<44 || b.offsetWidth<44)) issues.push(b.className)
        }
        return issues
      })
      assert.deepEqual(bad,[],locale+' '+width+'x'+height)
    }
    const resize=async(width,height)=>{
      await page.setViewportSize({width,height})
      await checkTabs(8,true)
    }
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    await wait('.host-grid.hosts')
    const home=locale==='zh-CN'?'连接管理':'Connections'
    const artwork=selector=>page.locator(selector).first().evaluate(n=>getComputedStyle(n).maskImage)
    const server=await artwork('.host-card .badge .glyph')
    assert.equal(await page.textContent('.tab-home'),home)
    assert.equal(await page.getAttribute('.tab-home','aria-label'),home)
    assert.equal(await page.textContent('.tab-sftp'),'SFTP')
    const icons=[server,await artwork('.tab-home .glyph'),await artwork('.tab-sftp .glyph')]
    assert(icons.every(icon=>icon.startsWith('url(') && !icon.includes('undefined')))
    assert.equal(new Set(icons).size,3)
    await checkTabs(0,false)
    await page.setViewportSize({width:320,height:568})
    await checkTabs(0,false)
    await tap('.tab-sftp')
    await wait('#app[data-page=files]')
    await checkTabs(0,false,true)
    await tap('.tab-home')
    await wait('.host-grid.hosts')
    await page.setViewportSize({width:1363,height:876})
    for (let i=0;i<8;i++) {
      if (i>0) {
        await tap('.tab-new')
        await wait('.host-grid.hosts')
        await checkTabs(i,false)
      }
      // Two independent shells can use the same saved host.
      await tap('.host-link:has-text("Node '+Math.min(i,6)+'")')
      await wait('.auth .saved-hint')
      await tap('.auth .primary')
      await wait('.term-head .tab-marker.live')
      await shell(i+1)
      await checkTabs(i+1,true)
      assert.equal(await artwork('.tab-item.current .glyph'),server)
    }
    const same=tabs.filter({hasText:'Node 6'})
    assert.deepEqual(await same.locator('bdi').allTextContents(),['Node 6','Node 6'])
    assert.equal(await page.textContent('.tab-item.current bdi'),'Node 6')
    await same.first().locator('.tab-activate').tap()
    await shell(7)
    await same.last().locator('.tab-activate').tap()
    await shell(8)

    // Hardware shortcuts are handled before xterm sees the keydown.
    await focusShell()
    await shortcut('1')
    await wait('.host-grid.hosts')
    for (let i=2;i<=9;i++) {
      await shortcut(i)
      await shell(i-1)
      await focusShell()
    }
    await shortcut('j')
    await tap('.tf-session-picker .primary')
    await wait('.host-grid.hosts')
    await tap('.tab-item:has-text("Node 1") .tab-activate')
    await shell(2)
    await focusShell()
    await shortcut('t')
    await wait('.host-grid.hosts')
    await tap('.tab-item:has-text("Node 1") .tab-activate')
    await shell(2)
    await focusShell()
    await shortcut('w')
    await wait('.alert')
    await shortcut('1')
    await shell(2)
    await tap('.alert .subtle')
    await shell(2)
    assert.deepEqual((await flow()).input,[])
    await focusShell()
    await page.keyboard.press('Control+c')
    await page.keyboard.press('Control+w')
    const {opens}=await flow()
    const expectedInput=[[opens[1],'\x03'],[opens[1],'\x17']]
    assert.deepEqual((await flow()).input,expectedInput)

    // Hosts stays in its folder, with the search and scroll offset intact.
    await tap('.tab-home')
    await tap('.group-link:has-text("Lab")')
    await wait('.host-path')
    const query=page.locator('.host-heading .quick input')
    const list=page.locator('.listing')
    await query.fill('Archive')
    const offset=await list.evaluate(el=>{el.scrollTop=220;return el.scrollTop})
    assert(offset>0)
    await tap('.tab-item:has-text("Node 1") .tab-activate')
    await shell(2)
    await tap('.tab-home')
    await checkTabs(8,false)
    assert.equal(await query.inputValue(),'Archive')
    assert.equal(await list.evaluate(el=>el.scrollTop),offset)
    await query.fill('')
    await wait('.host-path:has-text("Lab")')
    await tap('.nav button:last-child')
    await wait('.settings')
    await checkTabs(8,false)
    await same.last().locator('.tab-activate').tap()
    await shell(8)

    for (const [width,height] of [[960,480],[840,480],[839,420],[600,260],[480,360],[428,400],[410,680],[352,600],[320,240]]) {
      await resize(width,height)
    }
    // From SFTP, tapping the same terminal goes back to that shell directly.
    await tap('.tab-sftp')
    await wait('#app[data-file-panel] dialog.files[open]')
    await wait('.tab-sftp[aria-current=page]')
    assert.equal(await page.locator('.tab-item.current').count(),0)
    await same.last().locator('.tab-activate').tap()
    await wait('.tab-item.current')
    await shell(8)
    assert.equal(await page.locator('dialog.files[open],.tf-session-picker[open]').count(),0)
    await checkTabs(8,true)
    await tap('.tab-picker')
    await wait('.tf-session-picker')
    assert.equal(await page.locator('.tf-session-picker .tab-destination').count(),8)
    assert.equal(await artwork('.tab-destination .glyph'),server)
    const titles=page.locator('.tab-destination .lines bdi:first-child').filter({hasText:'Node 6'})
    assert.deepEqual(await titles.allTextContents(),['Node 6','Node 6'])
    await tap('.tab-destination:has-text("Node 0")')
    await shell(1)
    await resize(320,568)
    // Exercise a real horizontal gesture before Playwright can auto-scroll a tab.
    const strip=page.locator('.tf-tabs-strip')
    const {x,y,width,height}=await strip.boundingBox()
    const cdp=await page.context().newCDPSession(page)
    const touch=(type,dx)=>cdp.send('Input.dispatchTouchEvent',
      {type,touchPoints:dx?[{x:x+dx,y:y+height/2}]:[]})
    // Give the compositor distinct move frames, even on the smallest strip.
    await touch('touchStart',width-5)
    for (const dx of [width*.7,width*.4,5]) {
      await page.evaluate(()=>new Promise(done=>requestAnimationFrame(done)))
      await touch('touchMove',dx)
    }
    await touch('touchEnd')
    await page.waitForFunction(()=>document.querySelector('.tf-tabs-strip').scrollLeft>0)
    await cdp.detach()
    await shell(1)
    await tap('.tab-home')
    await wait('.host-grid.hosts')
    await checkTabs(8,false)
    await tap('.nav .nav-keys')
    await wait('.identity-title')
    await checkTabs(8,false)
    await tap('.tab-item:has-text("Node 2") .tab-activate')
    await shell(3)
    await checkTabs(8,true)
    await resize(1220,800)
    await tap('.tab-item:has-text("Node 1") .tab-activate')
    await shell(2)
    await page.evaluate(()=>window.flow.events.push({id:window.flow.opens[0],type:'closed',reason:'network'}))
    await wait('.tab-item:has-text("Node 0") .tab-marker[data-state=closed]')
    assert((await page.getAttribute('.tab-item:has-text("Node 0") .tab-activate','aria-label'))
      .includes(locale==='zh-CN'?'已断开':'Disconnected'))
    await tap('.tab-item:has-text("Node 2") .tab-close')
    await tap('.alert .subtle')
    assert.deepEqual((await flow()).closes,[])
    await tap('.tab-item:has-text("Node 2") .tab-close')
    await tap('.alert .danger')
    await page.waitForFunction(()=>document.querySelectorAll('.tab-item').length===7)
    await shell(2)
    const result=await flow()
    assert.equal(result.opens.length,8)
    assert.deepEqual(result.closes,[result.opens[2]])
    // Removing the disconnected tab does not issue a second close.
    await tap('.tab-item:has-text("Node 0") .tab-close')
    await checkTabs(6,true)
    await tap('.tab-home')
    await same.first().locator('.tab-close').tap()
    await tap('.alert .danger')
    await checkTabs(5,false)
    await wait('.host-grid.hosts')
    await tap('.tab-item:has-text("Node 6") .tab-activate')
    await shell(8)
    for (let count=5;count>0;count--) {
      await tap('.tab-item.current .tab-close')
      await tap('.alert .danger')
      if (count>1) await checkTabs(count-1,true)
    }
    await wait('#app[data-page=hosts] .host-grid.hosts')
    await checkTabs(0,false)
    assert.equal(await page.locator('.session-pane').count(),0)
    const final=await flow()
    assert.deepEqual(final.opens,result.opens)
    assert.deepEqual(final.closes.sort(),result.opens.slice(1).sort())
    assert.deepEqual(final.input,expectedInput)
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'global tabs, host position, picker, resize, disconnect and close passed')
  }
} finally {await browser.close()}
