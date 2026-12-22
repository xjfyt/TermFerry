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

export type HostKey = { type: 'hostKey', host: string, port: number, fingerprint: string }
export type Login = { type: 'login', host: string, port: number, username: string, passwordNeeded: boolean }
type Control = HostKey | Login | { type: 'ready' } | { type: 'exit' | 'error', reason: string }
export function parseControl(data: unknown): Control {
  if (typeof data !== 'string' || data.length > 1024) throw new Error('Invalid control frame')
  const parsed: unknown = JSON.parse(data)
  if (typeof parsed === 'object' && parsed !== null && 'type' in parsed) {
    if (parsed.type === 'hostKey' && 'host' in parsed && 'port' in parsed && 'fingerprint' in parsed
      && typeof parsed.host === 'string' && /^[a-zA-Z0-9_.:-]{1,253}$/.test(parsed.host)
      && typeof parsed.port === 'number' && Number.isInteger(parsed.port) && parsed.port > 0 && parsed.port <= 65535
      && typeof parsed.fingerprint === 'string' && /^SHA256:[a-zA-Z0-9+/]{43}$/.test(parsed.fingerprint)) {
      return { type: 'hostKey', host: parsed.host, port: parsed.port, fingerprint: parsed.fingerprint }
    }
    if (parsed.type === 'login' && 'host' in parsed && 'port' in parsed && 'username' in parsed && 'passwordNeeded' in parsed
      && typeof parsed.host === 'string' && /^[a-zA-Z0-9_.:-]{1,253}$/.test(parsed.host)
      && typeof parsed.port === 'number' && Number.isInteger(parsed.port) && parsed.port > 0 && parsed.port <= 65535
      && typeof parsed.username === 'string' && !/[\x00-\x1f\x7f]/.test(parsed.username) && parsed.username.length <= 128
      && typeof parsed.passwordNeeded === 'boolean' && (parsed.passwordNeeded || !parsed.username)) {
      return { type: 'login', host: parsed.host, port: parsed.port, username: parsed.username, passwordNeeded: parsed.passwordNeeded }
    }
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

// The response always binds the exact fingerprint shown for the current hop.
export function trustFrame(prompt: HostKey) {
  return JSON.stringify({ type: 'trust', fingerprint: prompt.fingerprint })
}
