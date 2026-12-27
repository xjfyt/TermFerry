import assert from 'node:assert/strict'
import test from 'node:test'
import {
  bindTerminalTheme, desktopChoices, desktopTheme, getTerminalOptions, hostThemeChoices, parseTerminalPrefs,
  setTerminalPrefs, subscribeTerminalOptions,
} from '../src/terminal-options.ts'
import desktop from '../src/terminal-palettes.json' with {type:'json'}

test('fresh install and upgrades use the desktop Homebrew palette unless explicitly customized',()=>{
  for (const saved of [undefined,null,{}, {cursor:'bar'}, {theme:'default'}, {theme:'desk-unknown'}]) {
    const {theme,drawBoldTextInBrightColors}=getTerminalOptions(parseTerminalPrefs(saved).theme)
    assert.equal(theme.background,'#000000')
    assert.equal(theme.foreground,'#00ff00')
    assert.equal(theme.cursor,'#23ff18')
    assert.equal(theme.cursorAccent,theme.background)
    assert.equal(theme.selectionForeground,'#ffffff')
    assert.equal(theme.selectionBackground,'#355e97')
    assert.equal(drawBoldTextInBrightColors,false)
  }
  for (const theme of ['black','dusk','paper','ocean']) {
    assert.equal(parseTerminalPrefs({theme}).theme,theme)
    assert.equal(getTerminalOptions(theme).drawBoldTextInBrightColors,true)
  }
  assert.equal(getTerminalOptions('ocean').theme.background,'#0b1120')
  assert.equal(getTerminalOptions('paper').theme.background,'#f9f8f4')
})

test('desktop names and all 16 xterm colors match the Rust presets, including overlapping mobile names',()=>{
  const keys=['black','red','green','yellow','blue','magenta','cyan','white',
    'brightBlack','brightRed','brightGreen','brightYellow','brightBlue','brightMagenta','brightCyan','brightWhite']
  assert.deepEqual(desktopChoices[0],['default','Homebrew'])
  assert.deepEqual(hostThemeChoices[0],['homebrew','Homebrew'])
  assert.deepEqual(hostThemeChoices.map(([id,label])=>[desktopTheme(id),label]),desktopChoices)
  assert.equal(desktopChoices.length,Object.keys(desktop.themes).length)
  for (const [id,spec] of Object.entries(desktop.themes)) {
    const key=desktopTheme(id)
    assert.equal(key,id==='homebrew'?'default':'desk-'+id)
    assert.equal(parseTerminalPrefs({theme:key}).theme,key)
    const {theme}=getTerminalOptions(key)
    for (const name of ['background','foreground','cursor']) assert.equal(theme[name],spec[name])
    assert.deepEqual(keys.map(name=>theme[name]),desktop.ansi[spec.ansi])
  }
  for (const name of [undefined,'','__proto__','constructor','desk-paper','unknown',{},['light']]) {
    assert.equal(desktopTheme(name),undefined)
    assert.equal(parseTerminalPrefs({theme:typeof name==='string'?'desk-'+name:name}).theme,'default')
  }
})

test('chrome follows local palette changes while a host override remains fixed',()=>{
  const target=()=>({style:{setProperty(name,value){this[name]=value}}})
  const global=target(), host=target()
  const stop=bindTerminalTheme(global)
  const fixed=bindTerminalTheme(host,desktopTheme('homebrew'))
  assert.equal(global.style['--term-bg'],'#000000')
  assert.equal(global.style['--term-surface'],'#0a0a0a')
  assert.equal(global.style['--term-muted'],'#a3a3a3')
  assert.equal(global.style['--term-selected'],'#003300')
  setTerminalPrefs(parseTerminalPrefs({theme:'desk-paper',cursor:'bar'}))
  assert.equal(global.style['--term-bg'],'#fff9e8')
  assert.equal(host.style['--term-bg'],'#000000')
  assert.equal(getTerminalOptions(desktopTheme('homebrew')).cursorStyle,'bar')
  stop()
  fixed()
  setTerminalPrefs(parseTerminalPrefs(null))
  assert.equal(global.style['--term-bg'],'#fff9e8')
})

test('only supported terminal preferences survive a local load',()=>{
  const defaults={theme:'default',cursor:'block',blink:true,scrollback:3000,toolbar:'standard'}
  assert.deepEqual(parseTerminalPrefs(null),defaults)
  assert.deepEqual(parseTerminalPrefs({
    theme:'constructor',cursor:'none',scrollback:1e7,blink:0,unknown:'extra',
  }),defaults)
  assert.deepEqual(parseTerminalPrefs({blink:false,cursor:'bar',scrollback:5000}),{
    theme:'default',cursor:'bar',scrollback:5000,blink:false,toolbar:'standard',
  })
})

test('live terminals can update and unsubscribe without sharing mutable palettes',()=>{
  const before=getTerminalOptions()
  const received=[]
  const stop=subscribeTerminalOptions(()=>received.push(getTerminalOptions()))
  setTerminalPrefs({theme:'paper',cursor:'underline',blink:false,scrollback:1000,toolbar:'shell'})
  stop()
  assert.equal(received[0].cursorStyle,'underline')
  assert.equal(received[0].cursorBlink,false)
  assert.equal(received[0].scrollback,1000)
  assert.notEqual(before.theme.background,received[0].theme.background)
  received[0].theme.background='changed'
  assert.notEqual(getTerminalOptions().theme.background,'changed')
  setTerminalPrefs(parseTerminalPrefs(null))
  assert.equal(received.length,1)
  assert.deepEqual(getTerminalOptions(),before)
})
