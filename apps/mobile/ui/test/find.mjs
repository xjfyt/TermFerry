import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { terminalAction } from './terminal-action.mjs'

const browser = await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page = await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:320,height:568}})
    const errors = []
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(4000)
    await page.addInitScript(()=>{
      const host = {host:'host.example',username:'demo',port:22,id:'a'.repeat(32),label:'Demo',favorite:false,group:''}
      const fingerprint = 'SHA256:'+'A'.repeat(43)
      const events = []
      window.sent = []
      window.TermFerry = {request(json) {
        const {op,id,data} = JSON.parse(json)
        const reply = {ok:true}
        if (op==='load') reply.value=JSON.stringify({version:1,hosts:[host],pins:{'host.example:22':fingerprint},font:14,language:'system'})
        if (op==='probe') events.push({type:'fingerprint',id,fingerprint})
        if (op==='connect') {
          events.push({type:'ready',id})
          const text = '第一条日志\r\n'+'a'.repeat(100)+'long wrapped '.repeat(6)+'\r\n'+'scroll\r\n'.repeat(90)+'第二条日志\r\n'
          window.emitOutput = value=>events.push({type:'output',id,data:btoa(String.fromCharCode(...new TextEncoder().encode(value)))})
          window.disconnect = ()=>events.push({type:'closed',id,reason:'closed'})
          window.emitOutput(text)
        }
        if (op==='poll') reply.events=events.splice(0)
        if (op==='input') window.sent.push(atob(data))
        return JSON.stringify(reply)
      }}
    })
    const tap = s=>page.locator(s).tap()
    const waitCount = expected=>page.waitForFunction(value=>document.querySelector('.tf-term-find output')?.textContent===value,expected)
    const field = page.locator('.tf-term-find input')
    const matches = page.locator('.xterm-find-result-decoration')
    const keys = page.locator('.tf-term-find button')
    const press = key=>page.keyboard.press(key)
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    await tap('.host-link')
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .primary')
    await terminalAction(page,'.find-output')
    await field.fill('日志')
    await waitCount('1/2')
    await matches.first().waitFor({state:'visible'})
    await keys.nth(1).tap()
    await waitCount('2/2')
    await keys.first().tap()
    await waitCount('1/2')
    await press('Enter')
    await waitCount('2/2')
    await press('Shift+Enter')
    await waitCount('1/2')
    await field.dispatchEvent('keydown',{key:'Enter',isComposing:true})
    await field.dispatchEvent('keydown',{key:'Escape',isComposing:true})
    await waitCount('1/2')
    await page.evaluate(()=>window.emitOutput('第三条日志\r\n'))
    await page.waitForFunction(()=>document.querySelector('.tf-term-find output').textContent.endsWith('/3'))
    await field.fill('')
    await waitCount('')
    await matches.first().waitFor({state:'detached'})
    await field.fill('scroll')
    await waitCount('1/90')
    await field.fill('long wrapped '.repeat(6))
    await waitCount('1/1')
    await field.fill('xyz')
    await waitCount(locale==='en'?'No match':'无匹配')
    assert(await keys.first().isDisabled())
    await matches.first().waitFor({state:'detached'})
    for (const [width,height] of [[320,240],[600,320],[1363,876],[320,568]]) {
      await page.setViewportSize({width,height})
      assert(await field.evaluate(input=>{
        const bar=input.parentElement
        return bar.scrollWidth<=bar.clientWidth && input.clientWidth>=90 &&
          document.querySelector('.tf-term-view').clientHeight>=32
      }))
    }
    await field.fill('日志')
    await waitCount('1/3')
    await press('Escape')
    await field.waitFor({state:'detached'})
    await matches.first().waitFor({state:'detached'})
    await press('Control+Shift+f')
    await field.waitFor({state:'visible'})
    assert.equal(await field.inputValue(),'')
    assert(await page.evaluate(()=>window.termferryBack()))
    await field.waitFor({state:'detached'})
    await tap('.tf-term-tools > button')
    await press('Meta+f')
    await field.waitFor({state:'visible'})
    await keys.last().tap()
    await field.waitFor({state:'detached'})
    assert.deepEqual(await page.evaluate(()=>window.sent),[])
    await tap('.tf-term-tools > button')
    await press('Control+f')
    for (const name of ['F1','Ctrl','F5','F12']) await tap('.tf-term-keys button:text-is("'+name+'")')
    assert.deepEqual(await page.evaluate(()=>window.sent),['\x06','\x1bOP','\x1b[15;5~','\x1b[24~'])
    await terminalAction(page,'.find-output')
    await field.fill('日志')
    await tap('.tab-home')
    await field.waitFor({state:'detached'})
    await tap('.tab-activate')
    await page.setViewportSize({width:480,height:568})
    await terminalAction(page,'.find-output')
    await field.fill('日志')
    await page.evaluate(()=>window.disconnect())
    await field.waitFor({state:'detached'})
    await terminalAction(page,'.find-output')
    await field.fill('第三条日志')
    await waitCount('1/1')
    assert(await page.evaluate(()=>document.querySelector('.tf-term-view').getBoundingClientRect().bottom <=
      document.querySelector('.session-state').getBoundingClientRect().top))
    assert.deepEqual(errors,[])
    console.log(locale,'terminal scrollback search, resizing, shortcuts and F keys passed')
    await page.close()
  }
} finally { await browser.close() }
