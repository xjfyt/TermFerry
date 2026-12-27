import type { Host, Profile, Snippet } from './model'

export interface Plan {
  hosts:{source:Host; copy:Host; requires?:string}[]
  snippets:{source:Snippet; copy:Snippet}[]
  duplicates:number
}

// Resolve gateways before destinations. Only an exact direct route can
// satisfy a gateway dependency. Never fall back to a direct connection.
export function copyPlan(local:Profile,account:Profile,id:()=>string):Plan {
  const hosts:Plan['hosts']=[]
  const snippets:Plan['snippets']=[]
  const routes=new Map<string,string>()
  const key=(h:Host)=>JSON.stringify([h.host,h.port,h.username,h.jumpId])
  const endpoints=new Map(account.hosts.map(h=>[key(h),h.id]))
  const commands=new Set(account.snippets.map(s=>s.command))
  const added=new Set<string>()
  for (const routed of [false,true]) for (const h of local.hosts) {
    if (!!h.jumpId!==routed) continue
    const jumpId=h.jumpId && routes.get(h.jumpId)
    if (h.jumpId && !jumpId) throw Error('jump')
    // Only the connection itself was selected for transfer. Local notes,
    // key IDs and file paths must never be part of the account copy.
    const {label,host,port,username,group}=h
    const candidate={id:h.id,label,host,port,username,group,favorite:false,...(jumpId?{jumpId}:{})}
    const route=key(candidate)
    let accountId=endpoints.get(route)
    if (!accountId) {
      accountId=id()
      added.add(accountId)
      endpoints.set(route,accountId)
      const requires=jumpId && added.has(jumpId)?jumpId:undefined
      hosts.push({source:h,copy:{...candidate,id:accountId},requires})
    }
    routes.set(h.id,accountId)
  }
  for (const s of local.snippets) {
    if (commands.has(s.command)) continue
    commands.add(s.command)
    snippets.push({source:s,copy:{...s,id:id()}})
  }
  return {hosts,snippets,duplicates:local.hosts.length+local.snippets.length-hosts.length-snippets.length}
}
