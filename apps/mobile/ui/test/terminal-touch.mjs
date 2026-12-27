import assert from 'node:assert/strict'
import { chromium } from 'playwright'

// Run real touch events on the bundled xterm, with no host or system clipboard.
function bridge(asyncBridge) {
  const host={host:'lab.example',username:'demo',port:22,id:'a'.repeat(32),label:'Lab',favorite:false,group:'',
    options:{backspace:asyncBridge?'del':'bs',sftpPath:'/srv/文 档'}}
  const fingerprint='SHA256:'+'A'.repeat(43)
  const events=[]
  window.inputs=[]
  window.listed=[]
  const request=json=>{
    const {op,id,data,path,token}=JSON.parse(json)
    const reply={ok:true}
    if (op==='load') reply.value=JSON.stringify({version:1,hosts:[host],pins:{'lab.example:22':fingerprint},font:14,language:'system'})
    if (op==='probe') events.push({type:'fingerprint',id,fingerprint})
    if (op==='connect') {
      events.push({type:'ready',id})
      window.printLine=text=>events.push({type:'output',id,data:btoa(String.fromCharCode(...new TextEncoder().encode(text)))})
      window.printLine('scrollback\r\n'.repeat(100)+'\x1b[31mred\x1b[1m bold\x1b[0;91m bright\x1b[0m plain\r\n日志 demo output\r\n$ ')
    }
    if (op==='poll') reply.events=events.splice(0)
    if (op==='input') window.inputs.push(atob(data))
    if (op==='list') {
      window.listed.push(path)
      if (path==='/srv/文 档') events.push({type:'fileError',id,token,reason:'missing'})
      else events.push({type:'directory',id,token,path:'/home/demo',entries:[]})
    }
    return JSON.stringify(reply)
  }
  if (asyncBridge) window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
  else window.TermFerry={request}
}

const browser=await chromium.launch()
try {
  for (const locale of ['zh-CN','en']) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width:375,height:812}})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(5000)
    await page.addInitScript(bridge,locale==='en')
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const sent=()=>page.evaluate(()=>window.inputs.splice(0))
    const cdp=await page.context().newCDPSession(page)
    const touch=(type,point)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints:point?[point]:[]})
    const center=async node=>{
      const {x,y,width,height}=await node.boundingBox()
      return {x:x+width/2,y:y+height/2}
    }
    await tap('.host-link')
    await page.fill('.auth input[type=password]','fixture')
    await tap('.auth .primary')
    const line=page.locator('.xterm-rows > div:has-text("demo output")')
    await line.waitFor()
    // Check xterm's painted colors. Homebrew keeps bold ANSI red distinct
    // from the explicitly requested bright red even before any preferences exist.
    const sample=page.locator('.xterm-rows > div:has-text("bright plain") span')
    assert.deepEqual(await sample.evaluateAll(nodes=>nodes.map(n=>getComputedStyle(n).color)),
      ['rgb(187, 0, 0)','rgb(187, 0, 0)','rgb(255, 85, 85)','rgb(0, 255, 0)'])
    const keyboard=page.locator('.tf-term-tools > button')
    const latest=page.locator('.tf-term-latest')
    const arrows=page.locator('.tf-key-arrows button')
    const ctrl=page.locator('.tf-term-keys button:text-is("Ctrl")')
    await tap('.tf-term-view')
    assert.equal(await keyboard.getAttribute('aria-pressed'),'true')
    await page.evaluate(()=>window.dispatchEvent(new Event('termferryImeHidden')))
    assert.equal(await keyboard.getAttribute('aria-pressed'),'false')
    await keyboard.tap()
    const shortcuts=page.locator('.tf-key-jumps button')
    for (const [index,first] of [[0,'/'],[1,'F1'],[1,'Esc']]) {
      await shortcuts.nth(index).tap()
      assert.equal(await page.locator('.tf-key-scroll').evaluate(row=>{
        const {left,top}=row.getBoundingClientRect()
        return document.elementFromPoint(left+20,top+20).textContent
      }),first)
    }
    await ctrl.tap()
    await arrows.first().tap()
    await arrows.first().tap()
    assert.equal(await keyboard.getAttribute('aria-pressed'),'true')
    assert.deepEqual(await sent(),['\x1b[1;5D','\x1b[D'])
    for (const name of ['Shift+Tab','Ins','Del']) await tap('.tf-key-scroll button:text-is("'+name+'")')
    assert.deepEqual(await sent(),['\x1b[Z','\x1b[2~','\x1b[3~'])
    const erase=locale==='en'?'\x7f':'\x08'
    await page.keyboard.press('Backspace')
    await page.keyboard.press('Control+Backspace')
    await page.keyboard.press('Alt+Backspace')
    await page.keyboard.press('Control+h')
    await page.locator('.xterm-helper-textarea').evaluate(node=>node.dispatchEvent(new InputEvent('beforeinput',{
      bubbles:true,cancelable:true,inputType:'deleteContentBackward',
    })))
    await page.getByRole('button',{name:/^(退格|Backspace)$/}).tap()
    assert.deepEqual(await sent(),[erase,erase,'\x1b'+erase,'\x08',erase,erase])
    await page.locator('.tf-key-scroll').evaluate(row=>{row.scrollLeft=0})
    await keyboard.tap()

    // Swiping scrolls locally, never sending cursor input or opening the IME.
    const middle=await center(page.locator('.tf-term-view'))
    await touch('touchStart',middle)
    await touch('touchMove',{x:middle.x,y:middle.y+120})
    await touch('touchEnd')
    await latest.waitFor()
    assert.equal(await keyboard.getAttribute('aria-pressed'),'false')
    await latest.tap()
    await latest.waitFor({state:'hidden'})
    await line.waitFor()
    await touch('touchStart',await center(line))
    const text=page.locator('.tf-term-dialog[open] textarea')
    await text.waitFor()
    await touch('touchEnd')
    assert.equal(await text.evaluate(t=>t.value.slice(t.selectionStart,t.selectionEnd)),'日志 demo output')
    assert(await text.evaluate(t=>t.scrollTop>0))
    await page.locator('.tf-term-actions button').first().tap()
    assert(await text.evaluate(t=>t.selectionStart===0 && t.selectionEnd===t.value.length))
    await page.evaluate(()=>window.termferryBack())
    await text.waitFor({state:'detached'})
    assert.deepEqual(await sent(),[])

    const fingers=distance=>[-1,1].map((dir,id)=>({id,x:middle.x+dir*distance/2,y:middle.y}))
    for (const [from,to,size] of [[100,250,28],[250,70,10],[100,140,14]]) {
      await cdp.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:fingers(from)})
      await cdp.send('Input.dispatchTouchEvent',{type:'touchMove',touchPoints:fingers(to)})
      await touch('touchEnd')
      await page.waitForFunction(size=>getComputedStyle(document.querySelector('.xterm-rows')).fontSize===size+'px',size)
      assert.equal(await page.textContent('.tf-term-zoom'),size+' px')
      assert.equal(await keyboard.getAttribute('aria-pressed'),'false')
    }
    assert.deepEqual(await sent(),[])

    for (const [width,height] of [[1363,876],[840,610],[540,480],[393,852],[320,568],[375,320],[320,240]]) {
      await page.setViewportSize({width,height})
      await page.evaluate(()=>new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(done))))
      assert(await arrows.evaluateAll(keys=>keys.length===4 && keys.every(k=>{
        const b=k.getBoundingClientRect()
        return b.x>=0 && b.right<=innerWidth && b.bottom<=innerHeight && b.width>=44 && b.height>=44
      })))
      assert(await ctrl.evaluate(k=>k.getBoundingClientRect().right<=k.closest('.tf-key-scroll').getBoundingClientRect().right+1))
    }
    await touch('touchStart',await center(arrows.last()))
    await page.waitForFunction(()=>window.inputs.length>=2)
    await touch('touchCancel')
    const repeated=await sent()
    assert(repeated.length>=2 && repeated.every(value=>value==='\x1b[C'))
    await page.locator('.tf-key-scroll .edit button').first().tap()
    await text.fill('test\n')
    assert(await page.locator('.tf-term-dialog p').innerText())
    await page.evaluate(()=>window.termferryBack())
    await text.waitFor({state:'detached'})
    assert.deepEqual(await sent(),[])

    // Changing appearance while the PTY is hidden updates this very session.
    await page.setViewportSize({width:375,height:812})
    await page.evaluate(()=>window.termferryBack())
    await tap('.nav button:last-child')
    await tap('.prefs-menu [data-section=terminal]')
    await tap('[data-theme=paper]')
    await page.locator('select:has(option[value=function])').selectOption('function')
    await tap('.tab-activate')
    await page.locator('.tf-key-scroll[data-first=function]').waitFor()
    assert(await page.locator('.tf-term-view').evaluate(view=>getComputedStyle(view).backgroundColor==='rgb(249, 248, 244)'))
    await page.waitForFunction(()=>document.querySelector('.tf-key-scroll')?.scrollLeft===0)
    await line.waitFor()
    assert.deepEqual(await sent(),[])
    // A missing initial folder offers an explicit return to home, then this
    // session remembers the last good SFTP directory without writing to PTY.
    await tap('.tab-sftp')
    await page.locator('.files .transfer-error').waitFor()
    assert.deepEqual(await page.evaluate(()=>window.listed),['/srv/文 档'])
    await page.locator('.files').getByRole('button',{name:/^(主目录|Home)$/}).tap()
    await page.locator('.files .file-path').waitFor()
    await tap('.files .sheet-head button')
    await tap('.tab-sftp')
    await page.locator('.files .file-path').waitFor()
    assert.deepEqual(await page.evaluate(()=>window.listed),['/srv/文 档','.','/home/demo'])
    assert.deepEqual(await sent(),[])
    assert.deepEqual(errors,[])
    console.log(locale,'terminal keyboard, arrows, touch selection, scrollback and paste cancellation passed')
    await page.close()
  }
} finally { await browser.close() }
