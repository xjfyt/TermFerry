// Use the same DECCKM cursor mode as xterm's hardware key handler.
export function cursorKey(final: 'A' | 'B' | 'C' | 'D' | 'H' | 'F', application: boolean) {
  return (application ? '\x1bO' : '\x1b[') + final
}

export const functionKeys = [
  '\x1bOP', '\x1bOQ', '\x1bOR', '\x1bOS',
  '\x1b[15~', '\x1b[17~', '\x1b[18~', '\x1b[19~',
  '\x1b[20~', '\x1b[21~', '\x1b[23~', '\x1b[24~'
]

const cursor = /^\x1b(?:\[|O)([ABCDHF])$/
const fn = /^\x1bO([PQRS])$/
const tilde = /^\x1b\[([2356]|15|1[789]|2[0134])~$/

export function isShortcutKey(key: string) {
  return key.length === 1 || !key.startsWith('\x1b') || key === '\x1b[Z' || cursor.test(key) || fn.test(key) || tilde.test(key)
}

export function modifiedKey(key: string, ctrl: boolean, alt: boolean) {
  if (!ctrl && !alt) return key
  const direction = cursor.exec(key) || fn.exec(key)
  const other = tilde.exec(key)
  const modifier = 1 + (ctrl ? 4 : 0) + (alt ? 2 : 0)
  if (direction) return `\x1b[1;${modifier}${direction[1]}`
  if (other) return `\x1b[${other[1]};${modifier}~`
  // Never reinterpret a composition, paste or terminal protocol response as a shortcut.
  if (!/^[\x00-\x7f]$/.test(key)) return key
  if (ctrl) {
    if (/^[a-zA-Z@-\x5f]$/.test(key)) key = String.fromCharCode(key.charCodeAt(0) & 31)
    else if (key === ' ' || key === '2') key = '\x00'
    else if (key === '?') key = '\x7f'
  }
  return alt ? '\x1b' + key : key
}

export function needsPasteConfirmation(text: string) {
  return /[\x00-\x1f\x7f-\x9f\u2028\u2029]/.test(text)
}
