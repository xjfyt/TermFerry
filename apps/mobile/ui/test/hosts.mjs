// Exercise the installed bundle with a directory large enough to push the
// ungrouped hosts off screen. No SSH or account request leaves this page.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(cloud) {
  const id=i=>i.toString(16).padStart(32,'0')
  const groups=Array.from({length:10},(_,i)=>({
    id:id(100+i),label:cloud && i>=8?'Shared':'Zone '+i,
  }))
  const hostMeta={}
  const hosts=Array.from({length:64},(_,i)=>{
    const group=groups[Math.floor((i-4)/6)]
    const label=['Alpha','Bravo','Charlie','Delta'][i] ?? ('Node '+i+(i===4?' · '+'服务器'.repeat(25):''))
    hostMeta[id(i+1)]={groupId:group?.id,osIcon:i===0?'ubuntu':'debian',tags:i===4?['quartz']:[]}
    return {id:id(i+1),host:'node-'+i+'.example',port:i===0?2222:22,username:'demo',
      label,group:group?.label ?? '',favorite:false}
  })
  const profile={version:1,language:'system',font:14,hosts,resume:[hosts[1].id],snippets:[],pins:{}}
  const state=window.fixture={
    local:cloud?{...profile,hosts:[],resume:[],accountView:true}:profile,
    account:{busy:false,loggedIn:true,approved:true,managed:true,server:'https://sync.example',
      name:'Tablet',deviceId:id(200),generation:1,data:profile,groups,hostMeta,
      identities:{[hosts[0].id]:'key',[hosts[5].id]:'password',[hosts[6].id]:'key',[hosts[7].id]:'password'},
      accountPins:Object.fromEntries([5,6,7].map(i=>['node-'+i+'.example:22','SHA256:'+'A'.repeat(43)])),
      lastSync:1730000000,pending:0,conflicts:0,skipped:0},
    probes:[],events:[],lists:[],connections:0,saves:0,
  }
  const request=json=>{
    const m=JSON.parse(json)
    const reply=fields=>JSON.stringify({ok:true,...fields})
    if (m.op==='save' || (m.op==='sync' && m.action==='save')) state.saves++
    if (m.op==='load') return reply({value:JSON.stringify(state.local)})
    if (m.op==='save') state.local=JSON.parse(m.value)
    if (m.op==='sync') {
      const a=state.account
      if (m.action==='connect') {
        state.connections++
        state.events.push({id:m.id,type:'ready'})
        return reply()
      }
      if (m.action==='save') {
        if (m.generation!==a.generation) return reply({ok:false,error:'stale'})
        a.data=m.data
        a.generation++
      }
      if (m.action==='run' && state.addGroup) {
        a.groups.push({id:id(150),label:'Empty'})
        a.generation++
        state.addGroup=false
      }
      return reply(a)
    }
    if (m.op==='probe') {
      state.probes.push([m.host,m.port])
      state.events.push({id:m.id,type:'fingerprint',fingerprint:'SHA256:'+'A'.repeat(43)})
    }
    if (m.op==='list') {
      state.lists.push(m.id)
      state.events.push({type:'directory',id:m.id,token:m.token,path:'/demo',entries:[],truncated:false})
    }
    if (m.op==='poll') return reply({events:state.paused?[]:state.events.splice(0)})
    return reply({})
  }
  if (cloud) window.TermFerry={request}
  else window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
}

const browser=await chromium.launch()
try {
  for (const [locale,cloud] of [['zh-CN',true],['en',false]]) {
    const t=(zh,en)=>locale==='zh-CN'?zh:en
    const page=await browser.newPage({viewport:{width:1363,height:876},isMobile:true,hasTouch:true,locale})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',err=>errors.push(err.message))
    await page.addInitScript(installBridge,cloud)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const tap=s=>page.locator(s).tap()
    const visible=s=>page.locator(s).waitFor({state:'visible'})
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const hosts=page.locator('.host-card .host-link')
    const groups=page.locator('.group-card .group-link')
    const alpha=page.locator('.host-card').filter({hasText:'Alpha'})
    const search=text=>page.fill('.quick input',text)
    const choose=async(button,label)=>{
      await tap(button)
      await page.locator('dialog.host-options .host-option').filter({hasText:label}).tap()
      await page.locator('dialog.host-options').waitFor({state:'hidden'})
    }
    const resize=async(width,height)=>{
      await page.setViewportSize({width,height})
      await page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve))))
      const issues=await page.evaluate(()=>{
        const bad=[]
        for (const el of document.querySelectorAll('.group-card,.host-card,.main button,.quick input')) {
          const r=el.getBoundingClientRect()
          if (!r.height) continue
          if (r.left< -1 || r.right>innerWidth+1) bad.push(el.className+' overflows')
          if (el.tagName==='BUTTON' && (r.width<43.5 || r.height<43.5)) bad.push(el.className+' too small')
        }
        return bad
      })
      assert.deepEqual(issues,[],locale+' '+width+'×'+height)
    }
    await visible('.host-grid .host-link:has-text("Alpha")')
    assert.equal(await hosts.count(),4)
    assert.equal(await groups.count(),10)
    assert.match(await groups.filter({hasText:'Zone 0'}).innerText(),/6/)
    assert.match(await hosts.first().innerText(),/Alpha/)
    assert.match(await alpha.innerText(),/2222/)
    const icons=page.locator('.host-card .host-link .badge .glyph')
    assert.equal(await icons.count(),4)
    const masks=await icons.evaluateAll(glyphs=>glyphs.map(glyph=>getComputedStyle(glyph).maskImage))
    assert.equal(await page.locator('.star,.edit-host,.card-tools').count(),0)
    assert.equal(await page.locator('.host-filter').isVisible(),cloud)
    assert(masks.every(mask=>mask.startsWith('url(') && !mask.includes('undefined')))
    assert.equal(new Set(masks).size,cloud?2:1)
    const columns=()=>hosts.evaluateAll(links=>new Set(links.map(el=>el.getBoundingClientRect().left)).size)
    assert.equal(await columns(),4)
    await tap('.host-layout')
    await visible('.listing.list')
    assert.equal(await columns(),1)
    assert.match(await alpha.innerText(),/node-0\.example/)
    if (cloud) assert.equal(await alpha.locator('.host-status').innerText(),'同步私钥')
    await resize(320,568)
    assert.equal(await alpha.locator('button').count(),1)
    assert.equal(await page.locator('.nav-brand,.nav .mark').count(),0)
    const tile=alpha.locator('.host-link .badge')
    const cardRect=await alpha.boundingBox()
    const linkRect=await alpha.locator('.host-link').boundingBox()
    assert.deepEqual(linkRect,cardRect,'The icon and name share the entire card')
    await tile.tap()
    await visible('.selection-edit')
    assert.equal(await page.locator('dialog[open]').count(),0)
    assert.equal(await alpha.locator('.host-link').getAttribute('aria-pressed'),'true')
    await tap('.selection-edit')
    assert.equal(await page.locator('.editor input').first().inputValue(),'Alpha')
    await back()
    assert.deepEqual(await page.evaluate(()=>window.fixture.probes),[])
    await tile.tap()
    await page.locator('.host-link').filter({hasText:'Bravo'}).tap()
    assert.equal(await page.locator('.picked').count(),2)
    for (const [w,h] of [[320,240],[360,300],[390,330],[431,290],[600,310],[780,260],[840,410],[1024,680],[320,568]]) {
      await resize(w,h)
      await alpha.scrollIntoViewIfNeeded()
      const action=await page.locator('.selection-connect').boundingBox()
      assert(action && action.y>=0 && action.y+action.height<=h,'Sticky controls after resize')
      assert.equal(await page.locator('.picked').count(),2)
      assert(!await page.isVisible('.selection-edit'))
    }
    await page.keyboard.press('Escape')
    assert(!await page.isVisible('.host-selection'))
    assert(await alpha.locator('.compact-address').isVisible())
    assert.equal(await alpha.locator('.compact-address').textContent(),'demo@node-0.example:2222')
    await resize(1363,876)
    await choose('.host-sort',t('名称降序','Name · Z to A'))
    assert.match(await hosts.first().innerText(),/Delta/)
    await choose('.host-sort',t('最近连接','Recently connected'))
    assert.match(await hosts.first().innerText(),/Bravo/)
    const saved=await page.evaluate(()=>window.fixture.local)
    assert.deepEqual(saved.hostView,{list:true,sort:'recent'})
    if (cloud) assert.deepEqual(saved.hosts,[])
    await tap('.host-layout')
    for (const [w,h,n] of [[1363,876,4],[1024,768,3],[840,480,2],[664,610,2],[600,260,2],[412,672,1],[320,568,1],[320,240,1]]) {
      await resize(w,h)
      assert.equal(await columns(),n,locale+' grid width '+w)
    }
    assert.equal(await columns(),1)
    await groups.filter({hasText:'Zone 0'}).tap()
    await visible('.host-home')
    assert.equal(await hosts.count(),6)
    await resize(320,240)
    await search('node-13.example')
    assert.equal(await hosts.count(),1)
    assert.match(await hosts.first().innerText(),/Node 13/)
    assert.match(await hosts.first().innerText(),/Zone 1/)
    assert.equal(await page.locator('.host-home').count(),0)
    await resize(1363,876)
    assert.equal(await page.inputValue('.quick input'),'node-13.example')
    await search('')
    assert.equal(await hosts.count(),6)
    await tap('.host-home')
    if (cloud) {
      // Identically named desktop groups must retain separate memberships.
      const twins=groups.filter({hasText:'Shared'})
      assert.equal(await twins.count(),2)
      await twins.first().tap()
      assert.equal(await hosts.count(),6)
      const first=await hosts.allTextContents()
      await tap('.host-home')
      await twins.last().tap()
      assert.equal(await hosts.count(),6)
      assert((await hosts.allTextContents()).every(name=>!first.includes(name)))
      await tap('.host-home')
      await tap('.host-filter')
      assert.equal(await page.locator('.host-options .host-option').filter({hasText:t('收藏','Favorites')}).count(),0)
      await page.locator('.host-options .host-option').filter({hasText:'quartz'}).tap()
      assert.equal(await hosts.count(),1)
      assert.match(await hosts.first().innerText(),/Node 4/)
      await choose('.host-filter',t('全部主机','All hosts'))

      // A sync can change only group metadata, with no host edits.
      await tap('.host-heading .sync-open')
      await page.evaluate(()=>{window.fixture.addGroup=true})
      await tap('.sync-run')
      await visible('.sync-numbers')
      await back()
      await search('Empty')
      await page.keyboard.press('Enter')
      await visible('.host-home')
      await visible('.welcome .primary')
      assert.equal(await hosts.count(),0)
      assert.deepEqual(await page.evaluate(()=>window.fixture.probes),[])
      await tap('.host-home')
    } else {
      await tap('.new-group')
      await page.fill('.host-group input[type=text]','New lab')
      await page.locator('.group-choices label').filter({hasText:'Delta'}).locator('input').check()
      await tap('.host-group .primary')
      await visible('.host-home')
      assert.equal(await hosts.count(),1)
      assert.match(await hosts.first().innerText(),/Delta/)
      await tap('.host-home')
      assert.equal(await groups.count(),11)
      assert.equal(await hosts.count(),3)
    }
    await search('node-0.example')
    await page.keyboard.press('ArrowDown')
    await visible('.host-card.selected')
    await page.keyboard.press('F2')
    assert.equal(await page.locator('.editor input').first().inputValue(),'Alpha')
    await back()
    await search('')
    await alpha.dispatchEvent('contextmenu')
    await visible('.host-options .host-option:has-text("SFTP")')
    await back()
    const prompt=t('选择登录方式','Choose sign-in method')
    await alpha.locator('.host-link').press('Shift+F10')
    await visible('.host-options[open] .host-option:has-text("'+prompt+'")')
    await back()
    // A touch hold may also generate a platform contextmenu and trailing tap.
    // The same card stays in place. No login or popup should follow release.
    const touch=await page.context().newCDPSession(page)
    for (const target of [alpha.locator('.host-link'),tile]) {
      const bounds=await target.boundingBox()
      const point={x:bounds.x+bounds.width/2,y:bounds.y+bounds.height/2}
      await touch.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[point]})
      await visible('.host-selection .selection-edit')
      await touch.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]})
      assert.equal(await page.locator('dialog[open]').count(),0)
      assert.equal(await page.locator('.picked').count(),1)
      assert.deepEqual(await page.evaluate(()=>window.fixture.probes),[])
      await back()
    }
    await touch.detach()
    await tile.tap()
    await tap('.selection-edit')
    assert.equal(await page.locator('.editor input').first().inputValue(),'Alpha')
    await back()
    assert.deepEqual(await page.evaluate(()=>window.fixture.probes),[])
    await alpha.locator('.host-link').tap()
    await visible('.auth .fingerprint')
    await back()
    await search('guest@quick.example:2200')
    await tap('.quick button')
    await visible('.auth .fingerprint')
    assert.deepEqual(await page.evaluate(()=>window.fixture.probes),[['node-0.example',2222],['quick.example',2200]])
    if (cloud) {
      await back()
      await search('')
      // A desktop route can be displayed even when it cannot be represented
      // by a mobile SSH connection. Never resolve its name on the local network.
      const activity=()=>page.evaluate(()=>[window.fixture.probes,window.fixture.saves])
      const before=await activity()
      await tap('.host-heading .sync-open')
      await page.evaluate(()=>{
        const a=window.fixture.account
        a.readOnlyHosts=[{label:'Legacy',groupId:a.groups[0].id,reason:'multiHop',host:'legacy.example',port:22}]
        a.skipped=a.skippedHosts=1
        a.generation++
      })
      await tap('.sync-run')
      await visible('.sync-numbers')
      assert.equal(await page.locator('.sync-numbers strong').first().innerText(),'65')
      await tap('.sync-readonly')
      await visible('dialog.host-unavailable[open]')
      assert.match(await page.locator('dialog.host-unavailable[open]').innerText(),/需要多层跳板/)
      await back()
      await back()
      const zone=groups.filter({hasText:'Zone 0'})
      assert.match(await zone.innerText(),/7 台主机/)
      await zone.tap()
      const legacy=page.locator('.host-card.host-readonly').filter({hasText:'Legacy'})
      await legacy.waitFor()
      assert.equal(await legacy.locator('.edit-host,.star,.host-actions').count(),0)
      const unavailable=async()=>{
        await visible('dialog.host-unavailable[open]')
        assert.equal(await page.locator('dialog.auth[open],dialog.editor[open]').count(),0)
        await back()
        assert.deepEqual(await activity(),before)
      }
      await legacy.locator('.host-link').tap()
      await unavailable()
      await tap('.host-home')
      await search('Legacy')
      await legacy.waitFor()
      await page.keyboard.press('Enter')
      await unavailable()
      await page.locator('.quick input').press('ArrowDown')
      await visible('.host-readonly.selected')
      await page.keyboard.press('F2')
      await unavailable()
      await search('guest@legacy.example')
      await tap('.quick button')
      await unavailable()

      // Returning to a connected group member must reuse the live terminal.
      await search('node-5.example')
      await resize(420,720)
      const finger=await page.context().newCDPSession(page)
      const edge=await hosts.first().locator('.badge').boundingBox()
      const press=(type,...touchPoints)=>finger.send('Input.dispatchTouchEvent',{type,touchPoints})
      await press('touchStart',{x:edge.x+1,y:edge.y+edge.height/2})
      await page.waitForTimeout(120)
      await press('touchEnd')
      await visible('.host-card.picked')
      // Replacing an unrelated row must not implicitly leave selection.
      await page.evaluate(()=>{
        const a=window.fixture.account
        a.data.hosts[1].label='Bravo revised'
        a.generation++
        window.dispatchEvent(new Event('termferryResume'))
      })
      await page.waitForTimeout(800)
      assert.equal(await page.locator('.host-card.picked').count(),1)
      await tap('.selection-move')
      await visible('.batch-move')
      await back()
      await page.evaluate(()=>{
        const a=window.fixture.account
        a.data.hosts[5].label='Node 5 revised'
        a.generation++
        window.dispatchEvent(new Event('termferryResume'))
      })
      await visible('.host-link:has-text("Node 5 revised")')
      assert.equal(await page.locator('.host-card.picked').count(),0)
      await hosts.first().tap()
      await visible('.host-card.picked')
      await back()
      const rect=await hosts.first().boundingBox()
      const point={x:rect.x+120,y:rect.y+rect.height/2}
      await press('touchStart',point)
      await press('touchMove',{...point,x:point.x+12})
      await page.waitForTimeout(550)
      await press('touchEnd')
      await finger.detach()
      assert.equal(await page.evaluate(()=>window.fixture.connections),0)
      assert.deepEqual(await activity(),before)
      await resize(1363,876)
      const glyph=await icons.first().evaluate(el=>getComputedStyle(el).maskImage)
      await hosts.first().tap()
      await visible('.term-head .tab-marker.live')
      const tabIcon=page.locator('.tab-item.current .tab-marker .glyph').first()
      assert.equal(await tabIcon.evaluate(el=>getComputedStyle(el).maskImage),glyph)
      await back()
      assert.equal(await page.inputValue('.quick input'),'node-5.example')
      await tap('.nav button:first-of-type')
      await zone.locator('.dot.live').waitFor()
      await zone.tap()
      const linked=page.locator('.host-card:has(.dot.live) .host-link')
      await linked.dispatchEvent('contextmenu')
      await tap('.host-options[open] .host-option:has-text("返回已连接的会话")')
      await visible('.term-head .tab-marker.live')
      assert.equal(await page.evaluate(()=>window.fixture.connections),1)

      // A different host can finish opening in the background.
      // Its SFTP request must wait for that tab and run just once.
      await tap('.tab-home')
      await page.evaluate(()=>{window.fixture.paused=true})
      const node=i=>page.locator('.host-card').filter({hasText:'Node '+i})
      await node(6).locator('.host-link').dispatchEvent('contextmenu')
      await tap('.host-options[open] .host-option:has-text("SFTP")')
      await page.waitForFunction(()=>window.fixture.connections===2)
      const owner=await page.evaluate(()=>window.fixture.events.find(e=>e.type==='ready').id)
      const tabs=page.locator('.tab-activate')
      assert.equal(await tabs.count(),2)
      await tabs.first().tap()
      await page.evaluate(()=>{window.fixture.paused=false})
      await visible('.tab-item:not(.current) .tab-marker[data-state=live]')
      assert.equal(await page.locator('.files[open]').count(),0)
      assert.deepEqual(await page.evaluate(()=>window.fixture.lists),[])
      await tabs.last().tap()
      await visible('.files[open]')
      await back()
      await tabs.first().tap()
      await tabs.last().tap()
      assert.equal(await page.locator('.files[open]').count(),0)
      assert.deepEqual(await page.evaluate(()=>window.fixture.lists),[owner])

      // Opening tools from the tile reuses a live terminal for that host.
      const calls=await activity()
      for (const [name,dialog] of [['SFTP','.files'],['端口转发','.tunnels'],['浏览器','.browser-sheet']]) {
        await tap('.tab-home')
        await node(6).locator('.badge').tap()
        if (name==='SFTP') await tap('.selection-files')
        else {
          await tap('.selection-more')
          await tap(name==='浏览器'?'.selection-browser':'.selection-forwards')
        }
        await visible(dialog+'[open]')
        await back()
        assert.equal(await page.evaluate(()=>window.fixture.connections),2)
        assert.deepEqual(await activity(),calls)
      }

      // Picking another tool explicitly replaces a background request.
      await tap('.tab-home')
      await page.evaluate(()=>{window.fixture.paused=true})
      await node(7).locator('.badge').tap()
      await tap('.selection-more')
      await tap('.selection-browser')
      await page.waitForFunction(()=>window.fixture.connections===3)
      await tap('.tab-home')
      await page.evaluate(()=>{window.fixture.paused=false})
      await page.waitForFunction(()=>document.querySelectorAll('.tab-marker[data-state=live]').length===3)
      await tap('.tab-sftp')
      await tap('.tool-session:has-text("Node 7")')
      await visible('.files[open] .entries')
      assert.equal(await page.locator('.browser-sheet[open]').count(),0)
      await back()
    }
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'desktop host grid, list, groups, search, sorting, filters and phone layout passed')
  }
} finally {await browser.close()}
