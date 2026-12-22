import test from 'node:test'
import assert from 'node:assert/strict'
import { terminalOptions } from '../src/appearance.ts'

test('Homebrew defaults and host profile overrides match the native terminal', () => {
  const standard = terminalOptions({})
  assert.equal(standard.theme.background,'#000000')
  assert.equal(standard.theme.foreground,'#00ff00')
  assert.equal(standard.theme.cursor,'#23ff18')
  assert.equal(standard.fontSize,20)
  assert.match(standard.fontFamily,/Source Code Pro/)
  const custom = terminalOptions({terminal:{font:'Menlo',font_size:16,bright_bold:true},
    colors:{background:42,foreground:1024,cursor:4096,ansi:Array.from({length:16},(_,i)=>i)}})
  assert.equal(custom.fontSize,16)
  assert.equal(custom.theme.background,'#00002a')
  assert.equal(custom.theme.brightWhite,'#00000f')
  assert.equal(custom.drawBoldTextInBrightColors,true)
})
