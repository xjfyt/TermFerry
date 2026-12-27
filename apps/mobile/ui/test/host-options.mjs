// Keep the two libraries on the same host ID. A fallback to local metadata
// would expose the private local note and directory to the account editor.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

function installBridge(cloud) {
  const id='1'.repeat(32)
  const host={id,label:'Origin',host:'origin.example',port:22,username:'demo',group:'',favorite:false}
  const profile={version:1,language:'system',font:14,hosts:[host],resume:[],snippets:[],pins:{}}
  const options={sftpPath:'/local-only',note:'Device-only note',tags:['device-only']}
  const local={...profile,hosts:[{...host,options}],accountView:cloud}
  const account={busy:false,loggedIn:true,approved:true,managed:true,server:'https://sync.example',
    generation:3,name:'Tablet',deviceId:'4'.repeat(32),lastSync:1730000000,data:profile,
    groups:['2','3'].map(i=>({id:i.repeat(32),label:'Shared'})),
    hostMeta:{[id]:{osIcon:'ubuntu',tags:['web'],tagsLocked:true,hasNote:true}}}
  const notes={[id]:'Shared note'}
  const state=window.fixture={local,account,notes,details:[],saves:[],network:[],fail:false,crossed:false}
  const request=json=>{
    const m=JSON.parse(json)
    const reply=fields=>JSON.stringify({ok:true,...fields})
    if (m.op==='load') return reply({value:JSON.stringify(state.local)})
    if (m.op==='save') {
      state.saves.push(m)
      if (state.fail) return reply({ok:false,error:'storage'})
      state.local=JSON.parse(m.value)
    }
    if (m.op==='sync') {
      if (!cloud || /local-only|Device-only|device-only/.test(json)) state.crossed=true
      if (m.action==='hostDetails') {
        state.details.push(m)
        if (m.generation!==account.generation) return reply({ok:false,error:'stale'})
        return state.locked?reply({note:'',noteLocked:true}):reply({note:notes[m.hostId]})
      }
      if (m.action==='save') {
        state.saves.push(m)
        if (state.fail) return reply({ok:false,error:'save'})
        if (m.generation!==account.generation) return reply({ok:false,error:'stale'})
        account.data=m.data
        account.generation++
        if (m.hostEdit) {
          const {hostId,note,osIcon,...patch}=m.hostEdit
          const meta=account.hostMeta[hostId] ??= {}
          Object.assign(meta,patch)
          if (note!==undefined) {notes[hostId]=note;meta.hasNote=!!note}
          if (osIcon!==undefined) {meta.osIcon=osIcon || 'ubuntu';meta.manualIcon=osIcon || undefined}
        }
      }
      return reply(account)
    }
    if (m.op==='probe' || m.op.startsWith('connect')) state.network.push(m.op)
    return reply({identities:[],events:[]})
  }
  if (cloud) window.TermFerry={request}
  else window.webkit={messageHandlers:{termferry:{postMessage:async json=>request(json)}}}
}

const browser=await chromium.launch()
try {
  for (const [locale,cloud] of [['zh-CN',true],['en',false]]) {
    const page=await browser.newPage({isMobile:true,hasTouch:true,locale,
      viewport:cloud?{width:1180,height:760}:{width:375,height:690}})
    page.setDefaultTimeout(5000)
    const errors=[]
    page.on('pageerror',error=>errors.push(error.message))
    await page.addInitScript(installBridge,cloud)
    await page.goto(new URL('../../dist/index.html',import.meta.url).href)
    const read=()=>page.evaluate(()=>window.fixture)
    const tap=selector=>page.locator(selector).tap()
    const edit=label=>page.locator('.host-link').filter({hasText:label}).press('F2')
    const search=text=>page.fill('.host-heading input',text)
    const note=page.locator('textarea.edit-note')
    const back=async()=>assert(await page.evaluate(()=>window.termferryBack()))
    const save=async()=>{
      await tap('.editor .sheet-foot .subtle')
      await page.locator('dialog.editor').waitFor({state:'detached'})
    }
    const waitNote=async expected=>{
      await page.waitForFunction(value=>document.querySelector('textarea.edit-note')?.value===value,expected)
    }

    await page.locator('.host-link').waitFor()
    assert.deepEqual((await read()).details,[])
    await edit('Origin')
    await waitNote(cloud?'Shared note':'Device-only note')
    if (cloud) {
      assert.deepEqual((await read()).details,[{op:'sync',action:'hostDetails',generation:3,hostId:'1'.repeat(32)}])
      assert.equal(await page.locator('input.edit-path:visible').count(),0)
      assert(await page.locator('.pick-tags').isDisabled())
      await note.fill('Revised\nline 2')
      await save()
      const {saves}=await read()
      assert.deepEqual(saves[0].hostEdit,{hostId:'1'.repeat(32),note:'Revised\nline 2'})
      assert(!JSON.stringify(saves[0].data).includes('Revised'))
    } else {
      assert.equal(await page.inputValue('.edit-path'),'/local-only')
      await back()
    }

    await tap('.new-host')
    await page.fill('.edit-name','Edge')
    await page.locator('.edit-address').evaluate(input=>{
      const clipboardData=new DataTransfer()
      clipboardData.setData('text/plain','ssh://demo@edge.example:2222')
      input.dispatchEvent(new ClipboardEvent('paste',{clipboardData,bubbles:true,cancelable:true}))
    })
    assert.equal(await page.inputValue('.edit-address'),'edge.example')
    assert.equal(await page.inputValue('.edit-user'),'demo')
    assert.equal(await page.inputValue('.edit-port'),'2222')
    await tap('.host-icon-picker')
    await tap('.host-icon-choice[data-icon=debian]')
    await tap('.host-theme-picker')
    await tap('.host-theme-choice[data-theme=dracula]')
    await tap('.host-theme-apply')
    await page.selectOption('.edit-backspace','bs')
    await note.fill('Edge notes\nSecond line')
    await tap('.pick-tags')
    await page.fill('.tag-search','ops-blue')
    await tap('.tag-add')
    await tap('.tags-apply')
    let selectedGroup='3'.repeat(32)
    if (cloud) {
      await page.fill('.edit-group','Shared')
      await tap('.editor .sheet-foot .subtle')
      await page.fill('.group-search','Shared')
      assert.equal(await page.locator('.group-option').count(),2)
      await tap('.group-option[data-id="'+selectedGroup+'"]')
      assert.equal((await read()).saves.length,1,'ambiguous group must not save')
    } else {
      await page.fill('.edit-path','../relative')
      await tap('.editor .sheet-foot .subtle')
      await page.locator('.editor .toast').waitFor()
      assert.deepEqual((await read()).saves,[])
      await page.fill('.edit-path','/srv/site')
    }
    await page.evaluate(()=>{window.fixture.fail=true})
    await tap('.editor .sheet-foot .subtle')
    await page.waitForFunction(n=>window.fixture.saves.length===n,cloud?2:1)
    await page.locator('.editor .toast').waitFor()
    assert.equal(await note.inputValue(),'Edge notes\nSecond line')
    await page.evaluate(()=>{window.fixture.fail=false})
    await save()
    const state=await read()
    const expected={osIcon:'debian',theme:'dracula',backspace:'bs',tags:['ops-blue'],note:'Edge notes\nSecond line'}
    const saved=(cloud?state.account.data:state.local).hosts.find(h=>h.label==='Edge')
    if (cloud) {
      assert.equal(saved.group,'Shared')
      assert.deepEqual(state.saves.at(-1).hostEdit,{...expected,groupId:selectedGroup,hostId:saved.id})
      assert(!Object.hasOwn(saved,'options'))
      assert.equal(state.details.length,1)
      assert.deepEqual(state.local.hosts[0].options.tags,['device-only'])
      // A different group can have the very same display name. Saving
      // should follow the host into its exact destination directory.
      await edit('Edge')
      await waitNote(expected.note)
      await tap('.pick-group')
      assert.equal(await page.getAttribute('.group-option[data-id="'+selectedGroup+'"]','aria-pressed'),'true')
      selectedGroup='2'.repeat(32)
      await tap('.group-option[data-id="'+selectedGroup+'"]')
      await save()
      assert.deepEqual((await read()).saves.at(-1).hostEdit,{hostId:saved.id,groupId:selectedGroup})
      assert.deepEqual(await page.locator('.hosts .host-label strong').allTextContents(),['Edge'])
    } else assert.deepEqual(saved.options,{...expected,sftpPath:'/srv/site'})

    await search('ops-blue')
    assert.deepEqual(await page.locator('.host-label strong').allTextContents(),['Edge'])
    await search('')
    await tap('.host-filter')
    await page.locator('.host-option').filter({hasText:'ops-blue'}).tap()
    assert.deepEqual(await page.locator('.hosts .host-label strong').allTextContents(),['Edge'])
    await edit('Edge')
    await waitNote(expected.note)
    assert.equal(await page.inputValue('.edit-backspace'),'bs')
    if (!cloud) assert.equal(await page.inputValue('.edit-path'),'/srv/site')
    await tap('.host-icon-picker')
    assert.equal(await page.getAttribute('.host-icon-choice[data-icon=debian]','aria-pressed'),'true')
    await back()
    await tap('.host-theme-picker')
    assert.equal(await page.getAttribute('.host-theme-choice[data-theme=dracula]','aria-pressed'),'true')
    await tap('.host-theme-choice[data-theme=homebrew]')
    await back()
    await tap('.pick-tags')
    await tap('.tag-remove[data-tag="ops-blue"]')
    await tap('.tags-apply')
    await save()
    const finished=await read()
    if (cloud) {
      const {groupId,...delta}=finished.saves.at(-1).hostEdit
      if (groupId!==undefined) assert.equal(groupId,selectedGroup)
      assert.deepEqual(delta,{hostId:saved.id,tags:[]})
      assert.equal(finished.notes[saved.id],expected.note)
      // An unrepresentable desktop note or tag list must not be replaced
      // with the empty control values when saving an unrelated preference.
      await page.evaluate(()=>{window.fixture.locked=true})
      await search('Origin')
      await edit('Origin')
      await page.waitForFunction(()=>window.fixture.details.length===4)
      assert(await note.isDisabled())
      await page.selectOption('.edit-backspace','del')
      await save()
      const updated=await read()
      assert.deepEqual(updated.saves.at(-1).hostEdit,{hostId:'1'.repeat(32),backspace:'del'})
      assert.equal(updated.notes['1'.repeat(32)],'Revised\nline 2')
    } else {
      const options=finished.local.hosts.find(h=>h.id===saved.id).options
      assert.equal(options.tags,undefined)
      assert.equal(options.theme,'dracula')
      assert.deepEqual(finished.details,[])
    }
    const last=await read()
    assert(!last.crossed)
    assert.deepEqual(last.network,[])
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'host options, group IDs, tags, note privacy, local paths and patch isolation passed')
  }
} finally { await browser.close() }
