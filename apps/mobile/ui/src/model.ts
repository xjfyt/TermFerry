export interface Endpoint { host: string; port: number }
export interface Host extends Endpoint {
  id: string
  label: string
  username: string
  group: string
  favorite: boolean
  jumpId?: string
}
export interface Snippet {
  id: string
  name: string
  command: string
}
export interface Profile {
  version: 1
  hosts: Host[]
  resume: string[]
  snippets: Snippet[]
  pins: Record<string, string>
  font: number
  language: 'en' | 'zh' | 'system'
}

export function defaults(): Profile {
  return { version: 1, hosts: [], resume: [], snippets: [], pins: {}, font: 14, language: 'system' }
}

export function endpoint({host, port}: Endpoint) {
  return (host.includes(':') ? '[' + host + ']' : host) + ':' + port
}

// Private DNS names can identify different servers behind different gateways.
// Never share their trust records with direct connections or other jump hosts.
export function pinKey(host:Host) {
  return (host.jumpId ? 'via/'+host.jumpId+'/' : '')+endpoint(host)
}

export function splitPin(key:string) {
  const parts=/^via\/([a-f0-9]{32})\/(.+)$/.exec(key)
  return {jumpId:parts?.[1],addr:parts?.[2] ?? key}
}

const clean = (value: unknown, max: number): value is string =>
  typeof value === 'string' && value.length <= max && !/[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/u.test(value)

// A command may be inserted into any active PTY, including one in raw mode.
// Forbid hidden directions, separators and controls even on restored profiles.
export function validCommand(value: unknown): value is string {
  return clean(value,4096) && !!value.trim() && !/[\x80-\x9f\u2028\u2029\u200e\u200f\u061c]/u.test(value)
}

export function parseTarget(text: string): (Endpoint & {username: string}) | null {
  const parts = text.trim().split('@')
  const username = parts.length === 2 ? parts.shift()! : ''
  const addr = parts[0]
  if (parts.length !== 1 || (text.includes('@') && !username) ||
    !clean(username, 128) || /[\s:/]/.test(username) || !clean(addr, 270)) return null
  const bracket = /^\[([^\]]+)\](?::(\d+))?$/.exec(addr)
  let host = addr
  let port = 22
  if (bracket || addr.split(':').length > 2) {
    host = bracket?.[1] ?? addr
    if (bracket?.[2]) port = Number(bracket[2])
    if (!/^[a-fA-F0-9:.]+$/.test(host)) return null
    try { host = new URL('http://[' + host + ']').hostname.slice(1,-1) } catch { return null }
  } else {
    const plain = /^([\p{L}\p{M}\p{N}._-]+)(?::(\d+))?$/u.exec(addr)
    if (!plain) return null
    host = plain[1].toLowerCase()
    if (plain[2]) port = Number(plain[2])
  }
  if (!host || host.length > 253 || port < 1 || port > 65535) return null
  return { host, port, username }
}

export function matchHost(h: Host, query: string) {
  return [h.label,h.group,h.username,endpoint(h)].join(' ').toLowerCase().includes(query.trim().toLowerCase())
}

// Only this allowlist crosses the native persistence boundary. Never serialize
// a session object, auth form or an unchecked spread from a previous version.
export function profile(data: unknown, account=false): Profile {
  const p = data as Profile
  if (!p || p.version !== 1 || !Array.isArray(p.hosts) || !p.pins || Array.isArray(p.pins) ||
    typeof p.pins !== 'object' || !Number.isInteger(p.font) || p.font < 10 || p.font > 28 ||
    !['en','zh','system'].includes(p.language)) throw Error('profile')
  const ids = new Set<string>()
  const hosts:Host[] = p.hosts.map(({id, host, port, username, label, group, favorite, jumpId}) => {
    if (!clean(id,64) || !id || ids.has(id) || !clean(host,253) || !Number.isInteger(port) ||
      !clean(username,128) || (!username.trim() && !(account && username==='')) || !clean(label,96) || !clean(group,64) ||
      typeof favorite !== 'boolean') throw Error('host')
    const parsed = parseTarget(endpoint({host,port}))
    if (!parsed || host !== parsed.host || port !== parsed.port) throw Error('endpoint')
    if (jumpId!==undefined && (typeof jumpId!=='string' || !/^[a-f0-9]{32}$/.test(jumpId))) throw Error('jump')
    ids.add(id)
    return {id,host,port,username,label,group,favorite,...(jumpId?{jumpId}:{})}
  })
  const direct=new Set(hosts.filter(h=>!h.jumpId).map(h=>h.id))
  if (hosts.some(h=>h.jumpId && !direct.has(h.jumpId))) throw Error('jump')
  const resume=p.resume===undefined ? [] : p.resume
  if (!Array.isArray(resume) || resume.length>8 || resume.some(id=>!ids.has(id)) ||
      new Set(resume).size!==resume.length) throw Error('resume')
  const pins: Record<string,string> = {}
  for (const [key,fp] of Object.entries(p.pins)) {
    const {jumpId,addr}=splitPin(key)
    const parsed = parseTarget(addr)
    if ((jumpId && !direct.has(jumpId)) || !parsed || endpoint(parsed) !== addr || typeof fp !== 'string' || !/^SHA256:[\w+/]{43}$/.test(fp))
      throw Error('fingerprint')
    pins[key] = fp
  }
  const entries=p.snippets===undefined ? [] : p.snippets // Older v1 profiles.
  if (!Array.isArray(entries)) throw Error('snippets')
  const seen=new Set<string>()
  const snippets=entries.map(({id,name,command})=>{
    if (!clean(id,64) || !id || seen.has(id) || !clean(name,96) || !name.trim() ||
      !validCommand(command)) throw Error('snippet')
    seen.add(id)
    return {id,name,command}
  })
  return {version:1, hosts, resume:[...resume], snippets, pins, font:p.font, language:p.language}
}
