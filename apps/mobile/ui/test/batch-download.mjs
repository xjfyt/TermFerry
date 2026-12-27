// Fake both bridge transports, including a slow native release. No network,
// system file pickers or actual user files are used by these checks.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { terminalAction } from './terminal-action.mjs'

function install(asynchronous) {
  const state=window.fixture={events:[],calls:[],errors:[],slot:null}
  const entries=[
    {kind:'dir',name:'folder',size:0},
    {kind:'other',name:'link',size:2},
    {kind:'file',name:'large',size:128*1024*1024+1},
    {kind:'file',name:'../invalid',size:5},
    ...['1-readme.txt','2-data.bin','3-<b>  .txt','4-中文.txt','5-long'.repeat(25)+'.bin','1-readme.txt']
      .map(name=>({kind:'file',name,size:1024}))
  ]
  function request(raw) {
    const msg=JSON.parse(raw)
    const {op,id,token}=msg
    const emit=(type,fields={})=>state.events.push({type,id,token,...fields})
    const reply=(data={})=>JSON.stringify({ok:true,...data})
    if (op==='poll') return reply({events:state.events.splice(0)})
    if (op==='probe') emit('fingerprint',{fingerprint:'SHA256:'+'A'.repeat(43)})
    if (op==='connect') emit('ready')
    if (op==='list') emit('directory',{path:'/demo',truncated:true,entries})
    if (['download','exportDownload','cancel','discardFile','upload','manage','pickUpload'].includes(op)) {
      state.calls.push(msg)
      if ('local' in msg || 'data' in msg) state.errors.push('Device path or payload in the UI')
      if (op==='download') {
        if (state.slot) state.errors.push('Overlapping native slots')
        state.slot=token
      } else if (state.slot!==token) state.errors.push('Token mismatch')
      // A successful transfer can race a cancellation. Never export it.
      if (op==='cancel') emit('transferred',{bytes:1024,total:1024})
      if (op==='discardFile') {
        if (state.delay) {
          state.delay=false
          return new Promise(resolve=>{state.release=()=>{state.slot=null;resolve(reply())}})
        }
        state.slot=null
        if (state.failCleanup) return reply({ok:false,error:'storage'})
      }
    }
    return reply({value:null,kind:null})
  }
  if (asynchronous) window.webkit={messageHandlers:{termferry:{postMessage:async text=>request(text)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const [locale,asynchronous] of [['zh-CN',false],['en',true]]) {
    const page=await browser.newPage({viewport:{width:375,height:780},isMobile:true,hasTouch:true,locale})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',error=>errors.push(String(error)))
    await page.addInitScript(install,asynchronous)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=selector=>page.locator(selector).tap()
    const visible=selector=>page.locator(selector).waitFor({state:'visible'})
    const picker=(job,error)=>page.evaluate(result=>window.termferryFileResult(result),{token:job.token,ok:!error,error})
    const frame=(job,type,fields={})=>page.evaluate(event=>window.fixture.events.push(event),
      {id:job.id,token:job.token,type,bytes:1024,total:1024,...fields})
    const calls=async(op,job)=>{
      await page.waitForFunction(()=>window.fixture.calls.length>0)
      const msg=await page.evaluate(()=>window.fixture.calls.shift())
      assert.equal(msg.op,op)
      assert.match(msg.token,/^[0-9a-f]{32}$/)
      if (job) assert.equal(msg.token,job.token)
      return msg
    }
    const quiet=async()=>{
      assert.deepEqual(await page.evaluate(()=>window.fixture.calls),[])
      assert.deepEqual(await page.evaluate(()=>window.fixture.errors),[])
    }
    const save=async(job,error)=>{
      await frame(job,'transferred')
      const msg=await calls('exportDownload',job)
      assert.equal(msg.name,job.path.slice('/demo/'.length))
      await picker(job,error)
      await calls('discardFile',job)
    }
    const summary=async(saved,failed,skipped)=>{
      await visible('.batch-summary')
      for (const [kind,count] of Object.entries({saved,failed,skipped}))
        assert.equal(await page.locator('.batch-item.'+kind).count(),count)
      assert.equal(await page.locator('.batch-item b').count(),0)
      await quiet()
    }
    const startAll=async()=>{
      await tap('.back-files')
      await tap('.batch-open')
      await tap('.batch-visible')
      await tap('.batch-start')
      return calls('download')
    }
    await page.fill('.quick input','demo@host.example')
    await tap('.quick button')
    await page.getByRole('button',{name:/^(仅本次|Trust once)$/}).tap()
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .sheet-foot .primary')
    await visible('.term-head .dot.live')
    await terminalAction(page,'.open-files')
    await tap('.batch-open')
    await tap('.batch-visible')
    await tap('.batch-back')
    await quiet()
    await tap('.batch-open')
    assert(await page.locator('.batch-start').isDisabled())
    assert.equal(await page.locator('.batch-entry').count(),5)
    await page.fill('.files .quick input','.txt')
    await tap('.batch-visible')
    await tap('.batch-visible')
    assert(await page.locator('.batch-start').isDisabled())
    await tap('.batch-visible')
    await page.fill('.files .quick input','.bin')
    await page.locator('.batch-entry').first().tap()
    await page.locator('.batch-entry').last().tap()
    await page.setViewportSize({width:320,height:240})
    await page.fill('.files .quick input','')
    assert.equal(await page.locator('.batch-entry[aria-checked=true]').count(),5)
    assert(await page.locator('.files').evaluate(node=>node.scrollWidth<=node.clientWidth))
    await tap('.batch-start')
    const first=await calls('download')
    assert.equal(first.path,'/demo/1-readme.txt')
    await frame(first,'progress',{bytes:512})
    await page.waitForFunction(()=>document.querySelector('.files progress')?.position===0.5)
    await page.setViewportSize({width:1280,height:800})
    assert.match(await page.locator('.transfer-status strong').textContent(),/1 \/ 5/)
    if (asynchronous) await page.evaluate(()=>{window.fixture.delay=true})
    await save(first)
    if (asynchronous) {
      await quiet()
      await page.evaluate(()=>window.fixture.release())
    }
    const failed=await calls('download')
    assert.notEqual(failed.token,first.token)
    assert.equal(failed.path,'/demo/3-<b>  .txt')
    await frame(failed,'fileError',{reason:'denied'})
    await calls('discardFile',failed)
    const cancelled=await calls('download')
    assert.equal(cancelled.path,'/demo/4-中文.txt')
    await save(cancelled,'cancelled')
    const skipped=await calls('download')
    assert.equal(skipped.path,'/demo/2-data.bin')
    await tap('.cancel-transfer')
    await calls('cancel',skipped)
    await calls('discardFile',skipped)
    const last=await calls('download')
    await frame(skipped,'transferred')
    await picker(first)
    await page.setViewportSize({width:320,height:260})
    await save(last)
    await summary(2,1,2)
    await tap('.retry-failed')
    const retry=await calls('download')
    assert.equal(retry.path,failed.path)
    assert.notEqual(retry.token,failed.token)
    await save(retry)
    await summary(1,0,0)

    await page.setViewportSize({width:375,height:780})
    const stopped=await startAll()
    await tap('.batch-stop')
    await calls('cancel',stopped)
    await calls('discardFile',stopped)
    await summary(0,0,5)
    const exporting=await startAll()
    await frame(exporting,'transferred')
    await calls('exportDownload',exporting)
    await tap('.batch-stop')
    await picker(exporting)
    await calls('discardFile',exporting)
    await summary(1,0,4)
    const cleanup=await startAll()
    await page.evaluate(()=>{window.fixture.failCleanup=true})
    await save(cleanup)
    await summary(1,0,4)
    await visible('.transfer-error')
    await page.evaluate(()=>{window.fixture.failCleanup=false})
    const stale=await startAll()
    await page.evaluate(()=>window.termferryBack())
    await calls('cancel',stale)
    await calls('discardFile',stale)
    await terminalAction(page,'.open-files')
    await visible('.batch-open')
    await frame(stale,'transferred')
    await picker(stale)
    await page.waitForFunction(()=>!window.fixture.events.length)
    await quiet()
    assert.deepEqual(errors,[])
    console.log(locale,'batch selection, sequential saves, cancellation, cleanup and retry passed')
    await page.close()
  }
} finally {await browser.close()}
