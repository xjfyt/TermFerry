// Use the same DECCKM cursor mode as xterm's hardware key handler.
export function cursorKey(final: 'A' | 'B' | 'C' | 'D' | 'H' | 'F', application: boolean) {
  return (application ? '\x1bO' : '\x1b[') + final
}

export function modifiedKey(key: string, ctrl: boolean, alt: boolean) {
  if (!ctrl && !alt) return key
  const cursor = /^\x1b(?:\[|O)([ABCDHF])$/.exec(key)
  const tilde = /^\x1b\[([356])~$/.exec(key)
  if (cursor || tilde) {
    const modifier = 1 + (ctrl ? 4 : 0) + (alt ? 2 : 0)
    return cursor ? `\x1b[1;${modifier}${cursor[1]}` : `\x1b[${tilde![1]};${modifier}~`
  }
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
