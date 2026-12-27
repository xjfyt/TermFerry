import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:320,height:568}})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(4000)
    await page.addInitScript(()=>{
      const target={host:'host.example',username:'demo',port:22,id:'a'.repeat(32),label:'Unit',favorite:false,group:''}
      const fp='SHA256:'+'B'.repeat(43)
      const before={version:1,hosts:[target],pins:{'host.example:22':fp},font:14,language:'system'}
      const events=[]
      window.sent=[]
      window.TermFerry={request(json){
        const {id,op,data,value}=JSON.parse(json)
        const reply={ok:true}
        if(op==='load') reply.value=localStorage.getItem('profile') || JSON.stringify(before)
        if(op==='save') localStorage.setItem('profile',value)
        if(op==='probe') events.push({type:'fingerprint',id,fingerprint:fp})
        if(op==='connect') events.push({type:'ready',id})
        if(op==='poll') reply.events=events.splice(0)
        if(op==='input') window.sent.push(...Array.from(atob(data),x=>x.charCodeAt(0)))
        return JSON.stringify(reply)
      }}
    })
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const resize=(width,height)=>page.setViewportSize({width,height})
    const cmd='echo "测试 <b> & spaces" '
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    await tap('.nav-snippets')
    await tap('.main .primary')
    await page.fill('.snippet-editor input','Name')
    await page.fill('.snippet-editor textarea','a\nb')
    await tap('.snippet-editor .primary')
    await visible('.snippet-editor .toast')
    await page.fill('.snippet-editor textarea',cmd)
    await resize(840,610)
    await tap('.snippet-editor .primary')
    await tap('.snippet .solo')
    await page.fill('.snippet-editor input','Demo')
    await tap('.snippet-editor .primary')
    await visible('.snippet strong:text-is("Demo")')
    await page.reload()
    await tap('.nav-snippets')
    assert.equal(await page.locator('.snippet code').textContent(),cmd)
    assert.equal(await page.locator('.snippet b').count(),0)
    await page.fill('.main input','other')
    await visible('.snippet-empty')
    await page.fill('.main input','测试')
    await visible('.snippet')
    await tap('.nav button:first-of-type')
    await tap('.host-link')
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .primary')
    await visible('.term-head .tab-marker.live')
    await resize(320,260)
    await tap('.term-head .more-tools')
    await tap('.terminal-menu .insert-snippet')
    await visible('.snippet-picker .snippet')
    await resize(1280,810)
    await back()
    assert.deepEqual(await page.evaluate(()=>window.sent),[])
    await tap('.tf-term-keys button:text-is("Ctrl")')
    await tap('.term-head .insert-snippet')
    await tap('.snippet-picker .snippet-action')
    assert.equal(Buffer.from(await page.evaluate(()=>window.sent)).toString(),cmd)
    await back()
    await tap('.nav-snippets')
    await tap('.snippet-action')
    await tap('.snippet-editor .red')
    await tap('.alert .danger')
    await visible('.snippet-empty')
    assert.deepEqual(errors,[])
    console.log(locale,'snippets v1 upgrade, validation, filtering, rotation, insert and removal passed')
    await page.close()
  }
} finally {await browser.close()}
