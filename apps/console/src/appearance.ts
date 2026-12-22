import type { Target } from './api'
const ansiKeys = ['black','red','green','yellow','blue','magenta','cyan','white',
  'brightBlack','brightRed','brightGreen','brightYellow','brightBlue','brightMagenta','brightCyan','brightWhite']
const hex = (rgb: number) => '#' + rgb.toString(16).padStart(6, '0')

export function terminalOptions(target: Pick<Target, 'terminal'|'colors'>) {
  const font = target.terminal?.font.trim()
  const fallback = '"Source Code Pro", ui-monospace, monospace'
  const family = font && font !== 'Source Code Pro' && /^[\p{L}\p{N} ._-]{1,80}$/u.test(font)
    ? '"' + font + '", ' + fallback : fallback
  const palette = target.colors
  const ansi = palette?.ansi?.length === 16 ? palette.ansi : [
    0,0xbb0000,0x00bb00,0xbbbb00,0x0000bb,0xbb00bb,0x00bbbb,0xbbbbbb,
    0x555555,0xff5555,0x55ff55,0xffff55,0x5555ff,0xff55ff,0x55ffff,0xffffff
  ]
  const background = hex(palette?.background ?? 0)
  const cursor = hex(palette?.cursor ?? 0x23ff18)
  return {
    fontFamily: family, fontSize: Math.min(36,Math.max(9,target.terminal?.font_size ?? 20)),
    lineHeight: 1, drawBoldTextInBrightColors: target.terminal?.bright_bold ?? false,
    cursorBlink: false, scrollback: 40000, disableStdin: true,
    theme: {
      background, cursor, cursorAccent: background, foreground: hex(palette?.foreground ?? 0x00ff00),
      selectionBackground: '#84b7ff55',
      ...Object.fromEntries(ansiKeys.map((name,i) => [name,hex(ansi[i])]))
    }
  }
}
