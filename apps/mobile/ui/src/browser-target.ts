// Match desktop's fixed-forward mode. A bare port is on the SSH server,
// not on this device. The native viewer constructs its own loopback origin.
export function browserTarget(text:string) {
  const raw=text.trim()
  if (!raw || raw.length>8192 || /[\\\x00-\x1f\x7f]/.test(raw) || raw.startsWith('/')) return
  const numbers=/^\d+$/.test(raw)
  const explicit=/^https?:\/\//i.test(raw)
  const authority=raw.replace(/^https?:\/\//i,'').split(/[/?#]/,1)[0]
  if (!authority || authority.includes('@') || authority.endsWith(':')) return
  if (!explicit && /^[a-z][a-z0-9.+-]*:/i.test(raw) && !/:\d+$/.test(authority)) return
  try {
    const value=numbers?'http://127.0.0.1:'+raw:explicit?raw:'http://'+raw
    const url=new URL(value)
    const host=url.hostname.replace(/^\[|\]$/g,'')
    if (!host || host.length>253 || url.username || url.password || url.port==='0') return
    const internet=host.includes('.') && !/^[\d.]+$/.test(host) &&
      !/\.(local|lan|internal|localhost|home\.arpa)\.?$/.test(host)
    const https=explicit?url.protocol==='https:':!numbers && (url.port==='443' || (internet && !/:\d+$/.test(authority)))
    const port=Number(url.port || (https?443:80))
    const path=url.pathname+url.search+url.hash
    if (path.length>8192 || path.startsWith('//')) return
    return {host,port,path,https}
  } catch { return }
}
