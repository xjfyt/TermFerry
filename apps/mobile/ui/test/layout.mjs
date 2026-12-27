// The fake bridge is injected by the test runner, never bundled into a client.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const sizes = [[320,240],[320,568],[375,812],[479,700],[480,700],[599,700],[600,800],[839,610],
  [840,610],[909,1363],[1363,876],[840,420],[600,260]]
const browser = await chromium.launch()
const failures = []
try {
  for (const locale of ['zh-CN','en']) {
    const page = await browser.newPage({viewport:{width:320,height:240}, isMobile:true,hasTouch:true,locale})
    page.on('pageerror',err=>failures.push(String(err)))
    page.setDefaultTimeout(4000)
    await page.addInitScript(()=>{
      const state=window.fixture={events:[],saved:null,input:[],sizes:[],connections:0,key:'A'}
      window.TermFerry={request(json) {
        const msg=JSON.parse(json)
        const {op,id,token}=msg
        const reply=(fields={})=>JSON.stringify({ok:true,...fields})
        const event=(type,data={})=>state.events.push({id,type,token,...data})
        if (op==='load') return reply({value:state.saved})
        if (op==='save') state.saved=msg.value
        if (op==='poll') return reply({events:state.events.splice(0)})
        if (op==='probe') event('fingerprint',{fingerprint:'SHA256:'+state.key.repeat(43)})
        if (op==='connect') {
          state.connections++
          state.initial=[msg.cols,msg.rows]
          event('ready')
          event('output',{data:btoa('demo $ ')})
        }
        if (op==='list') event('directory',{path:'/demo',entries:[
          {name:'<example>.txt',size:3,kind:'file'}
        ],truncated:false})
        if (op==='preview') event('preview',{path:msg.path,text:'<script>example</script>',truncated:false})
        if (op==='input') state.input.push(atob(msg.data))
        if (op==='resize') state.sizes.push([msg.cols,msg.rows])
        return reply()
      }}
    })
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=selector=>page.locator(selector).tap()
    const visible=selector=>page.locator(selector).waitFor({state:'visible'})
    const back=async()=>assert.equal(await page.evaluate(()=>window.termferryBack()),true)
    async function check(stage) {
      for (const [width,height] of sizes) {
        await page.setViewportSize({width,height})
        await page.evaluate(()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done))))
        const issues=await page.evaluate(()=>{
          const q=s=>document.querySelector(s)
          const r=n=>n.getBoundingClientRect()
          const top=q('dialog[open]') || q('#app')
          const bad=[]
          for (const n of top.querySelectorAll('button,input,select,.tf-term-view,.sheet-body,.sheet-foot,.host-card,.term-head')) {
            if (!n.offsetHeight || n.closest('.tf-term-keys,.filters,.xterm')) continue
            if (r(n).left < -1 || r(n).right>innerWidth+1) bad.push(n.className+' overflows')
            if (n.tagName==='BUTTON' && (r(n).width<43.5 || r(n).height<43.5)) bad.push(n.className+' too small')
          }
          const fp=q('.auth .fingerprint')
          if (fp && r(fp).bottom>r(q('.sheet-foot')).top+1) bad.push('fingerprint obscured')
          const quick=q('.host-heading .quick')
          if (quick && top.id==='app' && r(quick).bottom>r(q('.main')).bottom+1) bad.push('quick connect obscured')
          const screen=q('.xterm-screen')
          if (screen && screen.offsetHeight && top.id==='app') {
            if (!q('.term-head .tab-sftp')?.offsetHeight) bad.push('SFTP unavailable')
            if (!!q('.term-head .find-output')?.offsetHeight!==(innerWidth>=480)) bad.push('find visibility')
            if (!!q('.term-head .more-tools')?.offsetHeight!==(innerWidth<960)) bad.push('tools visibility')
            const view=r(screen.closest('.tf-term-view'))
            if (r(screen).bottom>view.bottom+1 || r(screen).right>view.right+1) bad.push('grid overflow')
          }
          return bad
        })
        assert.deepEqual(issues,[],[locale,stage,width,height].join(' '))
      }
    }
    await visible('.welcome')
    await check('first launch')
    await tap('.welcome .primary')
    const values=['中文主机'.repeat(15),'host.example','2222','demo','example-group-'.repeat(4)]
    const fields=['name','address','port','user','group'].map(key=>page.locator('.editor .edit-'+key))
    for (const [i,v] of values.entries()) await fields[i].fill(v)
    // Inspect the settled layout, not the clipped edge of the entry slide.
    await page.locator('.editor>.sheet-body').evaluate(body=>Promise.allSettled(body.getAnimations().map(a=>a.finished)))
    await check('draft')
    assert.deepEqual(await Promise.all(fields.map(field=>field.inputValue())),values)
    await tap('.editor .sheet-foot .subtle')
    assert.equal(await page.locator('.host-card .star,.host-card .edit-host').count(),0)
    await visible('.host-card .host-link .badge')
    await check('directory')
    await tap('.host-link')
    await visible('.fingerprint')
    await check('verify')
    await tap('.auth .primary')
    await page.locator('.auth input[type=password]').fill('temporary-only')
    await check('login')
    await tap('.auth .primary')
    await visible('.term-head .tab-marker.live')
    await check('terminal')
    await tap('.tf-term-tools > button')
    await tap('.tf-term-keys button:text-is("Ctrl")')
    await page.keyboard.press('c')
    await page.evaluate(()=>{
      const clipboardData=new DataTransfer()
      clipboardData.setData('text/plain','echo test\n')
      document.querySelector('.xterm-helper-textarea').dispatchEvent(
        new ClipboardEvent('paste',{bubbles:true,cancelable:true,clipboardData}))
    })
    await visible('.tf-term-dialog')
    await back()
    await tap('.term-head .tab-sftp')
    await visible('.entry')
    await check('files')
    await tap('.entry')
    await visible('.file-preview')
    assert.equal(await page.locator('.file-preview').innerText(),'<script>example</script>')
    await back()
    const result=await page.evaluate(()=>window.fixture)
    assert.deepEqual(result.input,['\x03'])
    assert.equal(result.connections,1)
    assert(!result.saved.includes('temporary-only'))
    assert(result.sizes.length>3)
    await back()
    await visible('.host-link')
    await page.evaluate(()=>{window.fixture.key='B'})
    await tap('.host-link')
    await visible('.auth .red')
    assert.equal(await page.locator('.auth input').count(),0)
    await back()
    await tap('.nav button:last-child')
    await check('settings')
    console.log(locale,sizes.length,'window sizes passed')
    await page.close()
  }
  assert.deepEqual(failures,[])
} finally { await browser.close() }
