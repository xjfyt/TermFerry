// A literal subset shared with the desktop importer. A file is one unit:
// never reinterpret a routed host as a direct connection by dropping a rule.
export type ConfigHost={label:string;host:string;port:number;username:string}
type Failure={error:'large'|'invalid'|'user'|'empty';line:number}
type Parsed={hosts:ConfigHost[]}|Failure
const bytes=new TextEncoder()

function literal(value:string,max:number) {
  return value.length<=max && /^[\p{L}\p{N}._][\p{L}\p{N}._-]*$/u.test(value) &&
    bytes.encode(value).length<=255
}

function address(value:string) {
  if (!value.includes(':')) {
    const host=value.toLowerCase()
    return literal(value,253) && literal(host,253) ? host : ''
  }
  if (!/^[0-9a-f:.]{2,45}$/i.test(value)) return ''
  try { return new URL('http://['+value+']').hostname.slice(1,-1) } catch { return '' }
}

function alias(value:string) {
  return literal(value,96) || (value.includes(':') && !!address(value))
}

export function parseConfig(text:string):Parsed {
  if (text.length>256*1024 || bytes.encode(text).length>256*1024) return {error:'large',line:0}
  const hosts:ConfigHost[]=[]
  const aliases=new Set<string>()
  const fields=new Set<string>()
  let current:ConfigHost|undefined
  let start=0
  const incomplete=():Failure|undefined=>{
    if (current && !current.host) return {error:'invalid',line:start}
    if (current && !current.username) return {error:'user',line:start}
  }
  for (const [index,raw] of text.replace(/^\uFEFF/,'').split(/\r?\n/).entries()) {
    const line=index+1
    if (/[\x00-\x08\x0a-\x1f\x7f-\x9f\u2028-\u202e\u2066-\u2069]/u.test(raw))
      return {error:'invalid',line}
    if (/^[ \t]*(#|$)/.test(raw)) continue
    const pair=/^[ \t]*([a-z]+)(?:[ \t]*=[ \t]*|[ \t]+)([^\s#=]+)(?:[ \t]+#.*)?[ \t]*$/i.exec(raw)
    if (!pair) return {error:'invalid',line}
    const key=pair[1].toLowerCase()
    const value=pair[2]
    if (key==='host') {
      const error=incomplete()
      if (error) return error
      if (hosts.length>=256) return {error:'large',line}
      if (!alias(value) || aliases.has(value.toLowerCase())) return {error:'invalid',line}
      aliases.add(value.toLowerCase())
      fields.clear()
      start=line
      current={label:value,host:address(value),username:'',port:22}
      hosts.push(current)
      continue
    }
    if (!current || fields.has(key)) return {error:'invalid',line}
    fields.add(key)
    if (key==='hostname') {
      current.host=address(value)
      if (!current.host) return {error:'invalid',line}
    } else if (key==='user' && literal(value,128)) current.username=value
    else if (key==='port' && /^\d{1,5}$/.test(value) && +value>=1 && +value<=65535) current.port=+value
    else return {error:'invalid',line}
  }
  if (!current) return {error:'empty',line:0}
  return incomplete() ?? {hosts}
}

export function additions(candidates:ConfigHost[],existing:ConfigHost[]) {
  const account=(h:ConfigHost)=>JSON.stringify([h.host,h.port,h.username])
  const seen=new Set(existing.map(account))
  return candidates.filter(h=>{
    const key=account(h)
    if (seen.has(key)) return false
    seen.add(key)
    return true
  })
}

// Explicitly project fields. Never serialize a profile or its foreign IDs.
export function exportable(hosts:(ConfigHost & {jumpId?:string})[]) {
  const result:ConfigHost[]=[]
  const names=new Set<string>()
  for (const h of hosts) {
    const label=h.label || h.host
    const name=label.toLowerCase()
    if (h.jumpId!==undefined || !alias(label) || !h.host || address(h.host)!==h.host ||
        !literal(h.username,128) || !Number.isInteger(h.port) || h.port<1 || h.port>65535 ||
        names.has(name)) continue
    names.add(name)
    result.push({label,host:h.host,username:h.username,port:h.port})
  }
  return result
}

export function formatConfig(selected:ConfigHost[]) {
  return exportable(selected).map(h=>
    `Host ${h.label}\n    HostName ${h.host}\n    User ${h.username}\n    Port ${h.port}\n`).join('\n')
}
