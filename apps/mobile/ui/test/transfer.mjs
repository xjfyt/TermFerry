// The picker and PTY are both simulated. No device, network or local user files are touched.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { terminalAction } from './terminal-action.mjs'

function installBridge() {
  const fixture=window.fixture={events:[],calls:[],exports:[],uploads:[]}
  window.TermFerry={request(json) {
    const msg=JSON.parse(json)
    const {op,id,token}=msg
    const emit=(type,fields={})=>fixture.events.push({type,id,token,...fields})
    if (op==='poll') return JSON.stringify({ok:true,events:fixture.events.splice(0)})
    if (op==='probe') emit('fingerprint',{fingerprint:'SHA256:'+'A'.repeat(43)})
    if (op==='connect') emit('ready')
    if (op==='list') emit('directory',{path:'/demo',truncated:false,
      entries:[{kind:'file',name:'测试.bin',size:1024}]})
    if (op==='exportDownload') fixture.exports.push(token)
    if (op==='upload') fixture.uploads.push(token)
    if (['pickUpload','upload','download','exportDownload','discardFile','cancel'].includes(op)) {
      if ('local' in msg || 'data' in msg) throw Error('UI must not send a device path or file data')
      fixture.calls.push(msg)
    }
    if (op==='cancel') {
      if (fixture.busy) {
        fixture.busy=false
        return JSON.stringify({ok:false,error:'busy'})
      }
      emit('fileError',{reason:'cancelled'})
    }
    return JSON.stringify({ok:true,value:null,kind:null})
  }}
}

const browser=await chromium.launch()
try {
  for (const [locale,width,height] of [['zh-CN',320,568],['en',1280,800]]) {
    const page=await browser.newPage({viewport:{width,height},isMobile:true,hasTouch:true,locale})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',error=>errors.push(String(error)))
    await page.addInitScript(installBridge)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=selector=>page.locator(selector).tap()
    const visible=selector=>page.locator(selector).waitFor({state:'visible'})
    const picker=result=>page.evaluate(result=>window.termferryFileResult(result),result)
    const frame=(job,type,data={})=>page.evaluate(event=>{window.fixture.events.push(event)},
      {id:job.id,token:job.token,type,...data})
    const call=async(op,token)=>{
      await page.waitForFunction(()=>window.fixture.calls.length>0)
      const msg=await page.evaluate(()=>window.fixture.calls.shift())
      assert.equal(msg.op,op)
      assert.match(msg.token,/^[0-9a-f]{32}$/)
      if (token) assert.equal(msg.token,token)
      return msg
    }
    const progress=async job=>{
      await frame(job,'progress',{bytes:512,total:1024})
      await page.waitForFunction(()=>document.querySelector('.files progress')?.position===0.5)
    }
    const chosen=async()=>{
      await tap('.files .upload')
      const {token}=await call('pickUpload')
      await picker({token,ok:true,name:'本地.bin',size:1024})
      await visible('.upload-name')
      assert.equal(await page.locator('.upload-name').inputValue(),'本地.bin')
      return token
    }

    await page.locator('.quick input').fill('demo@host.example')
    await tap('.quick button')
    await page.getByRole('button',{name:/^(仅本次|Trust once)$/}).tap()
    await page.locator('.auth input[type=password]').fill('fixture-only')
    await tap('.auth .sheet-foot .primary')
    await visible('.term-head .dot.live')
    await terminalAction(page,'.open-files')

    // Picking alone must not start a write. Keep the edited filename while resizing.
    const first=await chosen()
    assert.deepEqual(await page.evaluate(()=>window.fixture.uploads),[])
    await page.locator('.upload-name').fill('../invalid')
    await tap('.confirm-upload')
    await visible('.transfer-error')
    await page.locator('.upload-name').fill('测试.bin')
    if (await page.locator('.confirm-upload').isEnabled()) await tap('.confirm-upload')
    await visible('.upload-name')
    assert.deepEqual(await page.evaluate(()=>window.fixture.uploads),[])
    await page.locator('.upload-name').fill('副本.bin')
    await page.setViewportSize({width:320,height:260})
    await tap('.confirm-upload')
    const upload=await call('upload',first)
    assert.equal(upload.path,'/demo/副本.bin')
    await progress(upload)
    await page.setViewportSize({width,height})
    await frame(upload,'transferred',{bytes:1024,total:1024})
    await call('discardFile',first)
    await visible('.files .download')

    // Cancellation must prevent a late completion from opening the save dialog.
    await tap('.files .download')
    const cancelled=await call('download')
    await progress(cancelled)
    await tap('.cancel-transfer')
    await call('cancel',cancelled.token)
    await call('discardFile',cancelled.token)
    await tap('.files .download')
    const download=await call('download')
    assert.notEqual(download.token,cancelled.token)
    assert.equal(download.path,'/demo/测试.bin')
    await frame(cancelled,'transferred',{bytes:1024,total:1024})
    await progress(download)
    await frame(download,'transferred',{bytes:1024,total:1024})
    const save=await call('exportDownload',download.token)
    assert.equal(save.name,'测试.bin')
    await picker({token:download.token,ok:true})
    await call('discardFile',download.token)
    assert.deepEqual(await page.evaluate(()=>window.fixture.exports),[download.token])

    // This name was absent from the listing but appeared before the server commit.
    const conflict=await chosen()
    await tap('.confirm-upload')
    const duplicate=await call('upload',conflict)
    await frame(duplicate,'fileError',{reason:'exists'})
    await visible('.transfer-error')
    await call('discardFile',conflict)
    assert.deepEqual(await page.evaluate(()=>window.fixture.uploads),[first,conflict])
    await tap('.back-files')

    await tap('.files .upload')
    const large=await call('pickUpload')
    await picker({token:large.token,ok:true,name:'oversize.bin',size:128*1024*1024+1})
    await visible('.transfer-error')
    assert.match(await page.locator('.transfer-error').textContent(),/128 MiB/)
    await call('discardFile',large.token)
    await tap('.back-files')

    // Closing the drawer during a copy cancels it and isolates any delayed frames.
    await tap('.files .download')
    const pending=await call('download')
    await progress(pending)
    await page.evaluate(()=>{window.fixture.busy=true})
    await page.evaluate(()=>window.termferryBack())
    await call('cancel',pending.token)
    await call('cancel',pending.token)
    await call('discardFile',pending.token)
    await terminalAction(page,'.open-files')
    await frame(pending,'transferred',{bytes:1024,total:1024})

    // A late picker completion must never reach a newly opened browser.
    await tap('.files .upload')
    const stale=await call('pickUpload')
    await page.evaluate(()=>window.termferryBack())
    await call('discardFile',stale.token)
    await terminalAction(page,'.open-files')
    await tap('.files .upload')
    const fresh=await call('pickUpload')
    await picker({token:stale.token,ok:true,name:'stale.bin',size:5})
    await picker({token:fresh.token,ok:true,name:'fresh.bin',size:5})
    await visible('.upload-name')
    assert.equal(await page.locator('.upload-name').inputValue(),'fresh.bin')
    await page.evaluate(()=>window.termferryBack())
    await call('discardFile',fresh.token)
    assert.deepEqual(await page.evaluate(()=>window.fixture.exports),[download.token])
    await visible('.term-head .dot.live')
    assert.deepEqual(errors,[])
    console.log(locale,'mobile file transfer checks passed')
    await page.close()
  }
} finally { await browser.close() }
