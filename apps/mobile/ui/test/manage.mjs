// Only the fake bridge handles changes. This test never writes to a real host.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const browser=await chromium.launch()
try {
  for (const [locale,width,height] of [['zh-CN',320,568],['en',1200,800]]) {
    const page=await browser.newPage({viewport:{width,height},locale,isMobile:true,hasTouch:true})
    const errors=[]
    page.on('pageerror',error=>errors.push(String(error)))
    page.setDefaultTimeout(5000)
    await page.addInitScript(()=>{
      const mock=window.mock={events:[],changes:[],lists:0}
      window.TermFerry={request(json) {
        const msg=JSON.parse(json)
        const {op,id,token}=msg
        const emit=(type,data={})=>mock.events.push({type,id,token,...data})
        if (op==='poll') return JSON.stringify({ok:true,events:mock.events.splice(0)})
        if (op==='probe') emit('fingerprint',{fingerprint:'SHA256:'+'A'.repeat(43)})
        if (op==='connect') emit('ready')
        if (op==='list') {
          mock.lists++
          mock.lastPath=msg.path
          emit('directory',{path:'/work',truncated:true,entries:[
            {kind:'file',name:'<b>  two spaces.txt',size:1048576},
            {kind:'dir',name:'测试'.repeat(40),size:0},
            {kind:'other',name:'link',size:0}]})
        }
        if (op==='manage') mock.changes.push(msg)
        return JSON.stringify({ok:true})
      }}
    })
    const tap=s=>page.locator(s).tap()
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const entry=kind=>page.locator('.entry-row').filter({hasText:kind==='dir'?'测试':'two spaces'}).locator('.manage-entry')
    const respond=(job,type,reason)=>page.evaluate(e=>window.mock.events.push(e),{id:job.id,token:job.token,type,reason})
    const change=async(expected)=>{
      await page.waitForFunction(()=>window.mock.changes.length)
      const {op,id,token,...actual}=await page.evaluate(()=>window.mock.changes.shift())
      assert.equal(op,'manage')
      assert.match(token,/^[0-9a-f]{32}$/)
      assert.deepEqual(actual,expected)
      return {id,token}
    }
    const path='/work/<b>  two spaces.txt'
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    await page.fill('.quick input','demo@host.example')
    await tap('.quick button')
    await page.getByRole('button',{name:/^(仅本次|Trust once)$/}).tap()
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .sheet-foot .primary')
    await visible('.term-head .tab-marker.live')
    await page.locator('.tab-sftp').tap()
    await visible('.files .new-folder')
    assert.equal(await page.locator('.manage-entry').count(),2)
    assert(await page.locator('.entry-row').filter({hasText:'link'}).locator('.entry').isDisabled())
    assert.equal(await page.locator('.entry b').count(),0)
    await tap('.files .new-folder')
    for (const name of ['../test','.', '  ', 'a\\b','\u202Eabc','字'.repeat(86),'link']) {
      await page.fill('.entry-name',name)
      await tap('.file-editor .primary')
      await visible('.file-editor .transfer-error')
    }
    assert.deepEqual(await page.evaluate(()=>window.mock.changes),[])
    await page.fill('.entry-name','新目录')
    await page.setViewportSize({width:320,height:260})
    await tap('.file-editor .primary')
    const mkdir=await change({action:'mkdir',kind:'dir',path:'/work/新目录'})
    await respond(mkdir,'managed')
    await visible('.new-folder')
    assert.equal(await page.evaluate(()=>window.mock.lists),2)
    await entry('dir').tap()
    assert.equal(await page.locator('.target-path').textContent(),'/work/'+'测试'.repeat(40))
    await tap('.remove-entry')
    await back()
    assert.deepEqual(await page.evaluate(()=>window.mock.changes),[])
    await page.setViewportSize({width,height})
    await entry('file').tap()
    await tap('.rename-entry')
    assert.equal(await page.locator('.entry-name').inputValue(),path.slice(6))
    await page.fill('.entry-name','new.txt')
    await tap('.file-editor .primary')
    const rename=await change({action:'rename',kind:'file',path,name:'new.txt'})
    await respond(rename,'fileError','exists')
    await visible('.files .transfer-error')
    await tap('.files .back-files')
    await entry('file').tap()
    await tap('.remove-entry')
    assert.equal(await page.locator('.target-path').textContent(),path)
    assert.equal(await page.locator('.target-path b').count(),0)
    await tap('.file-editor .danger')
    const remove=await change({action:'remove',kind:'file',path})
    // Closing a busy drawer does not undo a request that reached the server.
    // A late reply may not change the new drawer or trigger another write.
    await back()
    await page.locator('.tab-sftp').tap()
    await visible('.new-folder')
    await respond(remove,'fileError','timeout')
    await page.waitForFunction(()=>!window.mock.events.length)
    await visible('.new-folder')
    assert.deepEqual(await page.evaluate(()=>window.mock.changes),[])
    await tap('.file-path')
    assert.equal(await page.inputValue('.file-location input'),'/work')
    for (const value of ['.', 'local', '/a/../b', '//', '/a//b','/a\\b','/\u202etest','/'+'路'.repeat(1366)]) {
      await page.fill('.file-location input',value)
      await tap('.file-location .primary')
      await visible('.file-location .transfer-error')
    }
    assert.equal(await page.evaluate(()=>window.mock.lastPath),'/work')
    await page.fill('.file-location input','/测试/one  two/')
    await page.press('.file-location input','Enter')
    await visible('.new-folder')
    assert.equal(await page.evaluate(()=>window.mock.lastPath),'/测试/one  two')
    await entry('dir').tap()
    await tap('.remove-entry')
    await page.evaluate(id=>window.mock.events.push({type:'closed',id,reason:'closed'}),remove.id)
    await page.waitForFunction(()=>!document.querySelector('dialog[open]'))
    assert.deepEqual(await page.evaluate(()=>window.mock.changes),[])
    assert.deepEqual(errors,[])
    console.log(locale,'folder creation, rename conflict, delete confirmation and late replies passed')
    await page.close()
  }
} finally {await browser.close()}
