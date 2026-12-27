// Generated from termferry-model by mobile/core/tests/terminal_palettes.rs.
import desktop from './terminal-palettes.json' with { type:'json' }

// These options follow the device, regardless of the selected library.
// Only the preset name is persisted. A stored file cannot inject CSS.
const mobile={
  ocean:{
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

type DesktopID=keyof typeof desktop.themes
export type DesktopTheme='default'|`desk-${DesktopID}`
const standard=desktop.themes[desktop.defaultTheme as DesktopID]

export function desktopTheme(id?:string):DesktopTheme|undefined {
  if (id==='Homebrew') id='homebrew' // Also accepted by terminal_colors.
  if (typeof id!=='string' || !Object.prototype.hasOwnProperty.call(desktop.themes,id)) return undefined
  return id===desktop.defaultTheme?'default':`desk-${id as DesktopID}`
}

// Reserve 'default' for the desktop default, including upgrade from a profile
// with only cursor or toolbar preferences. Keep mobile Paper, Dusk and Ocean
// independent of the identically named desktop presets.
export const desktopChoices:[DesktopTheme,string][]=[['default',standard.label]]
for (const [id,theme] of Object.entries(desktop.themes).sort((a,b)=>a[1].label.localeCompare(b[1].label))) {
  const key=desktopTheme(id)
  if (key && key!=='default') desktopChoices.push([key,theme.label])
}

// Host records use the original Rust preset ID instead of the device's
// preference key. An empty ID means inherit, distinct from explicit Homebrew.
export const hostThemeChoices:[string,string][]=desktopChoices.map(([key,label])=>
  [key==='default'?desktop.defaultTheme:key.slice(5),label])

function desktopPalette(name:DesktopTheme) {
  const {background,foreground,cursor,ansi}=name==='default'?standard:desktop.themes[name.slice(5) as DesktopID]
  const [black,red,green,yellow,blue,magenta,cyan,white,
    brightBlack,brightRed,brightGreen,brightYellow,brightBlue,brightMagenta,brightCyan,brightWhite]=desktop.ansi[ansi]
  return {
    background,foreground,cursor,cursorAccent:background,
    selectionBackground:desktop.selectionBackground,selectionForeground:desktop.selectionForeground,
    black,red,green,yellow,blue,magenta,cyan,white,
    brightBlack,brightRed,brightGreen,brightYellow,brightBlue,brightMagenta,brightCyan,brightWhite,
  }
}

function mobileTheme(name:string):name is keyof typeof mobile {
  return Object.prototype.hasOwnProperty.call(mobile,name)
}

export interface TerminalPrefs {
  theme:keyof typeof mobile|DesktopTheme
  cursor:'block'|'bar'|'underline'
  blink:boolean
  scrollback:1000|3000|5000|10000
  toolbar:'standard'|'shell'|'navigation'|'function'
}

export function parseTerminalPrefs(value:unknown):TerminalPrefs {
  const p=value as Partial<TerminalPrefs>|null
  return {
    theme:typeof p?.theme==='string' && (mobileTheme(p.theme) || desktopChoices.some(([key])=>key===p.theme))
      ?p.theme:'default',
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

export function lightTerminal(background:string) {
  const bg=parseInt(background.slice(1),16)
  return (bg>>16)*299+((bg>>8)&255)*587+(bg&255)*114>137000
}

// Match Tone::terminal in apps/desktop/src/chrome.rs, including integer rounding.
// One subscription covers the global preference. Hosts with explicit themes
// inherit their own colors from their panel and never need a listener.
export function bindTerminalTheme(root:HTMLElement,theme?:DesktopTheme) {
  function apply() {
    const {background,foreground,cursor}=getTerminalOptions(theme).theme
    const bg=parseInt(background.slice(1),16)
    const fg=parseInt(foreground.slice(1),16)
    const light=lightTerminal(background)
    const ink=light?0:0xffffff
    const tint=(percent:number,to=ink)=>'#'+[16,8,0].map(shift=>{
      const channel=((bg>>shift)&255)*(100-percent)+((to>>shift)&255)*percent
      return Math.floor(channel/100).toString(16).padStart(2,'0')
    }).join('')
    const colors={
      bg:background,fg:foreground,cursor,surface:tint(4),muted:tint(64),
      selected:tint(20,fg),hover:tint(11),key:tint(86),line:tint(19),
      warning:light?'#8e3700':'#f6cf86',
    }
    for (const [name,value] of Object.entries(colors)) root.style.setProperty('--term-'+name,value)
  }
  apply()
  return theme?()=>{}:subscribeTerminalOptions(apply)
}

export function getTerminalOptions(theme=terminalPrefs.theme) {
  const legacy=mobileTheme(theme)
  return {
    theme:legacy?{...mobile[theme]}:desktopPalette(theme),
    drawBoldTextInBrightColors:legacy || desktop.brightBold,
    cursorStyle:terminalPrefs.cursor,
    cursorBlink:terminalPrefs.blink,scrollback:terminalPrefs.scrollback,
  }
}
