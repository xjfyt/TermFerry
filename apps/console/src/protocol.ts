// Size limits mirror the gateway. Terminal traffic is always binary, even for ASCII.
export function dimensions(cols: number, rows: number) {
  return {
    cols: Math.max(2, Math.min(500, Math.trunc(cols) || 2)),
    rows: Math.max(1, Math.min(300, Math.trunc(rows) || 1))
  }
}

export function socketURL(origin: string) {
  const url = new URL('/terminal', origin)
  if (url.protocol === 'https:') url.protocol = 'wss:'
  else if (url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)) url.protocol = 'ws:'
  else throw new Error('Insecure transport')
  return url
}

type Control = { type: 'ready' } | { type: 'exit' | 'error', reason: string }
export function parseControl(data: unknown): Control {
  if (typeof data !== 'string' || data.length > 1024) throw new Error('Invalid control frame')
  const parsed: unknown = JSON.parse(data)
  if (typeof parsed === 'object' && parsed !== null && 'type' in parsed) {
    if (parsed.type === 'ready') return { type: 'ready' }
    if ((parsed.type === 'exit' || parsed.type === 'error')
      && 'reason' in parsed && typeof parsed.reason === 'string') {
      return { type: parsed.type, reason: parsed.reason }
    }
  }
  throw new Error('Invalid control frame')
}

export function* inputChunks(bytes: Uint8Array) {
  for (let i = 0; i < bytes.length; i += 32768) yield bytes.slice(i, i + 32768)
}
