import assert from 'node:assert/strict'
import test from 'node:test'
import {
  getTerminalOptions, parseTerminalPrefs, setTerminalPrefs, subscribeTerminalOptions,
} from '../src/terminal-options.ts'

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
