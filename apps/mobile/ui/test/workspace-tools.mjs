// Drive the packaged shell through both host adapters. The simulated native
// browser never makes a network request. Each SSH and forwarding ID is real
// from the shell's point of view, so a late callback can target the wrong tab.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function bridge(apple) {
  const fingerprint='SHA256:'+'A'.repeat(43)
  const hosts=['Atlas','Birch','Cedar'].map((label,i)=>({
    id:String(i+1).repeat(32),label,host:label.toLowerCase()+'.example',
    port:22,username:'demo',group:i?'Studio':'Lab',favorite:false,
    options:i?undefined:{tags:['Ops-Blue'],note:'not-searchable'},
  }))
  const pins=Object.fromEntries(hosts.map(h=>[h.host+':22',fingerprint]))
  const profile={version:1,font:14,language:'system',hosts,pins}
  const f=window.tools={events:[],requests:[],deny:false}
  function request(json) {
    const message=JSON.parse(json)
    const {op,id,rule,token}=message
    const result={ok:true}
    if (op!=='poll') f.requests.push(message)
    if (op==='load') result.value=JSON.stringify(profile)
    if (op==='vaultInfo') result.kind='password'
    if (op==='probe') f.events.push({type:'fingerprint',id,fingerprint})
    if (op==='connectSaved') f.events.push({type:'ready',id})
    if (op==='list') f.events.push({type:'directory',id,token,path:'/demo',entries:[],truncated:false})
    if (op==='unforward') f.events.push({type:'unforwarded',id,rule})
    if (op==='browse' && f.deny) return JSON.stringify({ok:false,error:'browser'})
    if (op==='poll') result.events=f.events.splice(0)
    return JSON.stringify(result)
  }
  if (apple) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,width] of [['zh-CN',1363],['en',320]]) {
    const page=await browser.newPage({locale,viewport:{width,height:720},isMobile:true,hasTouch:true})
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    await page.route(/^https?:/,route=>{
      errors.push('unexpected web request')
      return route.abort()
    })
    page.setDefaultTimeout(5000)
    await page.addInitScript(bridge,locale==='en')
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    const tap=selector=>page.locator(selector).tap()
    const wait=selector=>page.locator(selector).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const requests=op=>page.evaluate(op=>window.tools.requests.filter(m=>m.op===op),op)
    const call=async(op,n)=>{
      await page.waitForFunction(([op,n])=>window.tools.requests.filter(m=>m.op===op).length>=n,[op,n])
      return (await requests(op))[n-1]
    }
    const event=async frame=>{
      await page.evaluate(frame=>window.tools.events.push(frame),frame)
      await page.waitForFunction(()=>!window.tools.events.length)
    }
    const close=({id,rule})=>page.evaluate(data=>window.termferryBrowserClosed(data),{id,rule})
    const panel='.browser-sheet[open]'
    const directory=async(tool,query)=>{
      await tap(tool==='files'?'.tab-sftp':'.nav-'+tool)
      await wait('#app[data-page='+tool+'] .tool-search input')
      await page.fill('.tool-search input',query)
    }
    const checkDirectory=async()=>{
      for (const [w,h] of [[320,240],[600,420],[840,630],[width,720]]) {
        await page.setViewportSize({width:w,height:h})
        const problems=await page.evaluate(()=>{
          const issues=[]
          for (const b of document.querySelectorAll('.nav button,.tool-search input,.tool-grid button')) {
            const box=b.getBoundingClientRect()
            if (box.left< -1 || box.right>innerWidth+1 || box.height<44 || box.width<44)
              issues.push(b.className || b.tagName)
          }
          if (document.querySelector('.tool-list').clientHeight<44) issues.push('list clipped')
          return issues
        })
        assert.deepEqual(problems,[],locale+' '+w+'×'+h)
      }
    }
    const connect=async(name,count)=>{
      assert.equal(await page.locator('.tool-host').count(),1)
      assert((await page.textContent('.tool-host')).includes(name))
      await tap('.tool-host')
      await wait('.auth .saved-hint')
      await tap('.auth .primary')
      await wait('.term-head .tab-marker.live')
      const {id,host}=await call('connectSaved',count)
      assert.equal(host,name.toLowerCase()+'.example')
      return id
    }

    // Newly connected tools must run on the chosen host. SFTP also works
    // directly from an existing terminal without trapping the tab strip.
    await directory('files','')
    for (const query of ['','Studio']) {
      await page.fill('.tool-search input',query)
      await page.press('.tool-search input','Enter')
      assert.deepEqual(await requests('probe'),[])
    }
    await page.fill('.tool-search input','not-searchable')
    assert.equal(await page.locator('.tool-host').count(),0)
    await page.fill('.tool-search input','ops-BLUE')
    assert.match(await page.textContent('.tool-host small'),/Lab · Ops-Blue/)
    await page.fill('.tool-search input','LAB')
    await checkDirectory()
    const atlas=await connect('Atlas',1)
    await wait('dialog.files[open] .entries')
    assert.equal((await call('list',1)).id,atlas)
    await wait('.tab-sftp[aria-current=page]')
    await page.fill('.files input','sample')
    await tap('.tab-picker')
    await wait('.tf-session-picker[open]')
    await back()
    const inlineClose=await page.locator('.tab-close').isVisible()
    if (inlineClose) await tap('.tab-close')
    else {
      await tap('.tab-picker')
      await tap('.tf-session-picker .session-item .solo')
    }
    await wait('dialog.alert[open]')
    await back()
    if (!inlineClose) await back()
    assert.equal(await page.inputValue('.files[open] input'),'sample')
    await tap('.tab-activate')
    await page.locator('dialog.files[open]').waitFor({state:'hidden'})
    await tap('.tab-sftp')
    await wait('dialog.files[open] .entries')
    assert.equal((await call('list',2)).id,atlas)
    await back()
    await tap('.tab-home')
    await directory('forwards','birch.example')
    await checkDirectory()
    const birch=await connect('Birch',2)
    await wait('.tunnels[open]')
    await back()
    await tap('.tab-home')
    await directory('forwards','OPS-blue')
    await tap('.tool-session:has-text("Atlas")')
    await wait('.tunnels[open]')
    assert.equal((await requests('connectSaved')).length,2)
    await back()
    await tap('.tab-home')
    await directory('browser','Cedar')
    await checkDirectory()
    const cedar=await connect('Cedar',3)
    await wait(panel)
    const submit=async value=>{
      await page.fill(panel+' .browser-address',value)
      await tap(panel+' .browser-go')
    }
    const reopen=async()=>{
      await page.waitForFunction(()=>!window.tools.events.length)
      if (await page.locator(panel).isVisible()) await back()
      await tap('.tab-home')
      await directory('browser','Cedar')
      await tap('.tool-session:has-text("Cedar")')
      await wait(panel)
      assert.equal((await requests('connectSaved')).length,3)
    }
    for (const value of ['0','65536','file:///demo','javascript:alert(1)','//bad.example',
      'https://user:password@bad.example/','http://bad.example:0/','https://web.example//bad.example']) {
      await submit(value)
      assert((await page.textContent(panel+' .browser-error')).length>0)
    }
    assert.deepEqual(await requests('forward'),[])
    assert.deepEqual(await requests('browse'),[])

    // Neither a different session with the same rule nor a different rule
    // on this session may complete the request or release the active lease.
    await submit('8080')
    const first=await call('forward',1)
    assert.deepEqual(first,{op:'forward',id:cedar,rule:first.rule,host:'127.0.0.1',port:8080,localPort:0,browserHttps:false})
    assert.match(first.rule,/^[a-f0-9]{32}$/)
    const mapped=(request,port)=>event({type:'forwarded',id:request.id,rule:request.rule,port})
    await mapped({...first,id:birch},31001)
    await mapped({...first,rule:'0'.repeat(32)},31002)
    assert.deepEqual(await requests('browse'),[])
    await mapped(first,31003)
    assert.deepEqual(await call('browse',1),{op:'browse',id:cedar,rule:first.rule,
      port:31003,path:'/',zh:locale==='zh-CN'})
    await close({...first,id:atlas})
    await close({...first,rule:'0'.repeat(32)})
    assert.deepEqual(await requests('unforward'),[])
    await close(first)
    assert.deepEqual(await call('unforward',1),{op:'unforward',id:cedar,rule:first.rule})

    await reopen()
    const path='/view?q=a%20b#result'
    await submit('https://web.example:8443'+path)
    const second=await call('forward',2)
    assert.notEqual(first.rule,second.rule)
    assert.deepEqual(second,{op:'forward',id:cedar,rule:second.rule,host:'web.example',port:8443,localPort:0,browserHttps:true})
    await mapped(second,31004)
    assert.deepEqual(await call('browse',2),{op:'browse',id:cedar,rule:second.rule,
      port:31004,path,zh:locale==='zh-CN'})
    await close(first)
    assert.equal((await requests('unforward')).length,1)
    await close(second)
    assert.equal((await call('unforward',2)).rule,second.rule)

    // Dismissing a pending mapping must never open a late native window.
    await reopen()
    await submit('9090')
    const pending=await call('forward',3)
    await back()
    await mapped(pending,31005)
    assert.equal((await call('unforward',3)).rule,pending.rule)
    assert.equal((await requests('browse')).length,2)

    // The native host can reject a launch even after SSH succeeded.
    await reopen()
    await page.evaluate(()=>{window.tools.deny=true})
    await submit('http://web.example:81/')
    const failed=await call('forward',4)
    await mapped(failed,31006)
    assert.equal((await call('browse',3)).port,31006)
    assert.equal((await call('unforward',4)).rule,failed.rule)

    // Dropping the owning shell must dismiss its native view. Rust releases
    // the listener as part of shell teardown, even if the view closes later.
    await reopen()
    await page.evaluate(()=>{window.tools.deny=false})
    await submit('9000')
    const ended=await call('forward',5)
    await mapped(ended,31007)
    assert.equal((await call('browse',4)).port,31007)
    await event({id:cedar,type:'closed',reason:'network'})
    assert.deepEqual(await call('closeBrowser',1),{op:'closeBrowser',id:cedar,rule:ended.rule})
    await close(ended)
    assert.equal((await requests('unforward')).length,4)
    assert(!JSON.stringify(await requests('save')).includes('web.example'))

    // Removing a pin must prevent implicit reuse of the old live session.
    await tap('.tab-home')
    await tap('.nav button:last-child')
    await tap('.prefs-menu [data-section=trusted]')
    const forget='.pin:has-text("atlas.example") button.red'
    await tap(forget)
    await tap('.alert .danger')
    await page.locator(forget).waitFor({state:'hidden'})
    await directory('files','Atlas')
    await tap('.tool-host')
    await wait('.auth .fingerprint')
    assert.equal((await requests('list')).length,2)
    await back()
    await tap('.tool-session:has-text("Atlas")')
    assert.equal((await call('list',3)).id,atlas)
    assert.deepEqual(await requests('input'),[])
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'tool navigation, SFTP tabs and browser forwarding lifecycle passed')
  }
} finally { await browser.close() }
