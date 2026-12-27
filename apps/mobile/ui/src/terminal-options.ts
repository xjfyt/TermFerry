// These options follow the device, regardless of the selected library.
// Only the preset name is persisted. A stored file cannot inject CSS.
const palettes={
  default:{
    background:'#0b1120',foreground:'#e6edf7',cursor:'#6be2c1',cursorAccent:'#0b1120',
    selectionBackground:'#426285',blue:'#7caaff',green:'#6be2ac',red:'#ff8e96',
    yellow:'#f6cf86',magenta:'#cca4ff',cyan:'#6cdfea',
  },
  black:{
    background:'#000000',foreground:'#f3f4f6',cursor:'#ffffff',cursorAccent:'#000000',
    selectionBackground:'#42465c',blue:'#91b7ff',green:'#8fdca1',red:'#ff8989',
    yellow:'#ffd373',magenta:'#e9a2ff',cyan:'#75dcee',
  },
  dusk:{
    background:'#272337',foreground:'#f1eafb',cursor:'#ffbc98',cursorAccent:'#272337',
    selectionBackground:'#554b6e',blue:'#abb9ff',green:'#9ce4cc',red:'#ff999b',
    yellow:'#ffe6a3',magenta:'#efb7ff',cyan:'#8bdeff',
  },
  paper:{
    background:'#f9f8f4',foreground:'#243247',cursor:'#1f659b',cursorAccent:'#ffffff',
    selectionBackground:'#c9deee',black:'#172130',blue:'#235ba7',green:'#167454',red:'#b13845',
    yellow:'#895c16',magenta:'#7d429a',cyan:'#097084',white:'#667085',
    brightBlack:'#596678',brightBlue:'#2156b2',brightGreen:'#12784b',brightRed:'#b52039',
    brightYellow:'#946000',brightMagenta:'#8f41b1',brightCyan:'#007284',brightWhite:'#40495a',
  },
}

export interface TerminalPrefs {
  theme:keyof typeof palettes
  cursor:'block'|'bar'|'underline'
  blink:boolean
  scrollback:1000|3000|5000|10000
  toolbar:'standard'|'shell'|'navigation'|'function'
}

export function parseTerminalPrefs(value:unknown):TerminalPrefs {
  const p=value as Partial<TerminalPrefs>|null
  return {
    theme:p?.theme==='black' || p?.theme==='dusk' || p?.theme==='paper'?p.theme:'default',
    cursor:p?.cursor==='bar' || p?.cursor==='underline'?p.cursor:'block',
    blink:typeof p?.blink==='boolean'?p.blink:true,
    scrollback:p?.scrollback===1000 || p?.scrollback===5000 || p?.scrollback===10000?p.scrollback:3000,
    toolbar:p?.toolbar==='shell' || p?.toolbar==='navigation' || p?.toolbar==='function'?p.toolbar:'standard',
  }
}

export let terminalPrefs=parseTerminalPrefs(null)
const listeners=new Set<()=>void>()

export function setTerminalPrefs(next:TerminalPrefs) {
  terminalPrefs=next
  for (const fn of listeners) fn()
}

export function subscribeTerminalOptions(listener:()=>void) {
  listeners.add(listener)
  return ()=>{listeners.delete(listener)}
}

export function getTerminalOptions(theme=terminalPrefs.theme) {
  return {
    theme:{...palettes[theme]},cursorStyle:terminalPrefs.cursor,
    cursorBlink:terminalPrefs.blink,scrollback:terminalPrefs.scrollback,
  }
}
