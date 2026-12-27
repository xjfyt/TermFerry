import { request } from './bridge'
import { defaults, profile, type Host, type HostOptions, type Profile } from './model'
import { language, toast, t } from './ui'
import { parseTerminalPrefs, setTerminalPrefs, terminalPrefs, type TerminalPrefs } from './terminal-options'

export interface SyncDevice {
  id:string; name:string; platform:string; version:string; approved:boolean; revoked:boolean
  lastActive:number|null; pairing:string
}
export type Version={kind:string;label:string}|null
export interface ReadOnlyHost {
  label:string;groupId?:string;reason:string;host?:string;port?:number
}
export interface CloudIdentity {
  id:string; label:string; username:string; kind:'password'|'key'|'keyFile'|'interactive'
  available:boolean; reason?:string; hostIds:string[]; fingerprint?:string; publicKey?:string
}
export interface Association {hostId:string; identityId:string|null}
export interface HostEdit {
  hostId:string; groupId?:string; tags?:string[]; note?:string; osIcon?:string; theme?:string
  backspace?:'bs'|'del'|''
}
export interface HostMetadata extends HostOptions {
  groupId?:string; identityId?:string; manualIcon?:string; hasNote?:boolean; tagsLocked?:boolean
}
export interface SyncState {
  review?:{id:string;local:Version;remote:Version}[]
  busy:boolean; loggedIn:boolean; approved:boolean; server:string; name:string; deviceId:string
  managed:boolean; delegated:boolean; pairing?:string; generation:number; fault:string|null
  deviceFault?:string|null
  data?:Profile; skipped?:number; identities?:Record<string,'key'|'password'>
  pending?:number; conflicts?:number; lastSync?:number; devices?:SyncDevice[]
  defaultServer?:string
  hostMeta?:Record<string,Omit<HostMetadata,'note'|'auth'|'keyId'|'sftpPath'>>
  identityList?:CloudIdentity[]
  knownHosts?:{host:string;port:number;fingerprint:string;conflict:boolean}[]
  accountPins?:Record<string,string>
  pinConflicts?:string[]
  groups?:{id:string;label:string}[]
  readOnlyHosts?:ReadOnlyHost[]
  skippedHosts?:number; skippedSnippets?:number
}

export interface HostView {list:boolean;sort:'asc'|'desc'|'recent'}
export let hostView:HostView={list:false,sort:'asc'}

export let local=defaults()
export let prefs=local
export let inCloud=false
export let account:SyncState|undefined
export let syncing=''
export let syncError=''
export let deviceError=''
export let automatic=false
let useAccount=false
let cancel=false
let saving=Promise.resolve()
let revision=0
let timer:number|undefined
let delay=15000
let onAccount=(changed:boolean)=>{}
let canSwitch=()=>true

// Metadata belongs to the current library. Never fall back to local settings
// for an account record, even if both libraries contain the same host ID.
export function hostMetadata(host:Host):HostMetadata {
  if (inCloud) return account?.hostMeta?.[host.id] ?? {}
  const local=host.options
  return local?{...local,manualIcon:local.osIcon,hasNote:!!local.note}:{}
}

// Layout and library selection are device preferences.
// Never merge a downloaded profile into it, even on logout or failed saves.
function serialize(value:Profile, selected:boolean, view=hostView, terminal=terminalPrefs) {
  const layout=view.list || view.sort!=='asc'?{hostView:{list:view.list,sort:view.sort}}:{}
  const options=JSON.stringify(terminal)===JSON.stringify(parseTerminalPrefs(null))?{}:{terminalPrefs:terminal}
  const raw=JSON.stringify({...value,...layout,...options,...(selected?{accountView:true}:{})})
  // Mirror both native file limits before removing any superseded login.
  if (new TextEncoder().encode(raw).length>1024*1024) throw Error('profileSize')
  return raw
}

async function persist(value:Profile, selected:boolean, view=hostView, terminal=terminalPrefs) {
  await request('save',{value:serialize(value,selected,view,terminal)})
}

export function editTerminalPrefs(change:Partial<TerminalPrefs>) {
  let success=false
  saving=saving.then(async()=>{
    const next=parseTerminalPrefs({...terminalPrefs,...change})
    await persist(local,useAccount,hostView,next)
    setTerminalPrefs(next)
    success=true
  }).catch(()=>toast(t('无法保存终端设置','Could not save terminal settings.')))
  return saving.then(()=>success)
}

export function setHostView(value:HostView) {
  let success=false
  saving=saving.then(async()=>{
    const next={list:value.list,sort:value.sort}
    await persist(local,useAccount,next)
    hostView=next
    success=true
  }).catch(()=>toast(t('无法保存主机视图','Could not save the host view.')))
  return saving.then(()=>success)
}

export async function load() {
  const {value}=await request('load')
  if (value!=null) {
    const raw=JSON.parse(value)
    prefs=local=profile(raw)
    setTerminalPrefs(parseTerminalPrefs(raw.terminalPrefs))
    useAccount=raw.accountView===true
    const view=raw.hostView
    if (typeof view?.list==='boolean' && ['asc','desc','recent'].includes(view.sort))
      hostView={list:view.list,sort:view.sort}
  }
  language(prefs.language)
  if (useAccount) await syncAction('status')
}

export function initSync(refresh:(changed:boolean)=>void,idle:()=>boolean) {
  onAccount=refresh
  canSwitch=idle
  const resume=()=>{if (!document.hidden) schedule(500)}
  window.addEventListener('online',resume)
  window.addEventListener('termferryResume',resume)
  document.addEventListener('visibilitychange',resume)
  schedule(900)
}

export function refreshIfStale() {
  if (account?.loggedIn && !syncing && (syncError || !account.lastSync || Date.now()-account.lastSync*1000>=15000))
    schedule(500)
}

function schedule(ms:number) {
  clearTimeout(timer)
  if (!account?.loggedIn || !useAccount) return
  timer=window.setTimeout(()=>{
    // Leave edits, device management and decisions alone. The account
    // summary itself must keep updating, including while an error is visible.
    const modal=document.querySelector('dialog[open]:not([data-auto-sync]),.sync-sheet form')
    if (document.hidden || syncing || modal) return schedule(2000)
    void syncAction('run',{},true)
  },ms)
}

async function select(selected:boolean) {
  if (useAccount===selected) return
  await persist(local,selected)
  useAccount=selected
}

function displayInfo(state?:SyncState) {
  // JSONSerialization on iOS can reorder object keys between bridge calls.
  // Preserve array order, but don't make a form stale on key order alone.
  return JSON.stringify([state?.hostMeta,state?.groups,state?.identities,state?.readOnlyHosts,
    state?.identityList,state?.accountPins,state?.knownHosts,state?.pinConflicts],(_,v)=>
    v && typeof v==='object' && !Array.isArray(v)?
      Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])):v)
}

function apply(state:SyncState) {
  const next=state.approved ? profile(state.data,true) : undefined
  const switched=inCloud!==!!(useAccount && next)
  const current=useAccount && next ? next : local
  const changed=switched || JSON.stringify(current)!==JSON.stringify(prefs) ||
    (inCloud && displayInfo(state)!==displayInfo(account))
  if (changed && syncing) revision++
  if (changed && inCloud && syncing) {
    // A pull may finish after a form opens. Keep the draft available to
    // copy but never apply that stale edit over the other device's work.
    for (const dialog of document.querySelectorAll<HTMLDialogElement>('dialog[open]:not(.sync-sheet)')) {
      if (switched) dialog.close()
      else if (dialog.matches('.editor,.snippet-editor,.auth,.config-sheet,.sync-copy')) dialog.dataset.stale='true'
    }
  }
  account=state
  inCloud=current!==local
  if (changed) prefs=current
  if (switched) language(prefs.language)
  if (changed && (syncing || document.querySelector('dialog.sync-copy[open]'))) onAccount(true)
}

async function call(action:string,fields:object={}) {
  let result=await request<SyncState>('sync',{action,...fields})
  while (result.busy) {
    await new Promise(resolve=>setTimeout(resolve,200))
    result=await request<SyncState>('sync',{action:cancel?'cancel':'status'})
  }
  if (typeof result.approved!=='boolean' || !Number.isSafeInteger(result.generation)) throw Error('storage')
  return result
}

export function stopSync() { cancel=true }

// Serialize publication of a pull with edits. The network itself runs on
// Tokio, independently of the SSH event pump and both platform UI threads.
export function syncAction(action:string,fields:object={},background=false) {
  if (syncing) return Promise.resolve(false)
  const device=['devices','approve','revoke'].includes(action)
  syncing=action
  automatic=background
  cancel=false
  deviceError=''
  if (!device && !background && !['local','cloud'].includes(action)) syncError=''
  let ok=false
  onAccount(false)
  saving=saving.then(async()=>{
    if (action==='local' || action==='cloud') {
      if (!canSwitch() || (action==='cloud' && !account?.approved)) throw Error('sessions')
      await select(action==='cloud')
      apply(account!)
    } else {
      if (action==='login' || action==='recover' || action==='logout' || action==='switchServer') {
        if (!canSwitch()) throw Error('sessions')
        if (action==='login' || action==='recover') await select(true)
      }
      const state=await call(action,fields)
      if (!state.loggedIn && useAccount) {
        // Lock the account view immediately even if writing the view selector fails.
        apply(state)
        await select(false)
      } else {
        if (!inCloud && useAccount && state.approved && !canSwitch()) await select(false)
        apply(state)
      }
      if (device) deviceError=(state.deviceFault===undefined?state.fault:state.deviceFault) ?? ''
      else syncError=state.fault ?? ''
    }
    ok=!(device?deviceError:syncError)
  }).catch(async(error:Error)=>{
    if (device) {deviceError=error.message;return}
    syncError=error.message
    if (syncError==='browser') {
      cancel=true
      try {apply(await call('cancel'))} catch { /* A new status request can finish cancellation. */ }
    }
  }).finally(()=>{
    syncing=''
    automatic=false
    if (action==='run') {
      if (ok) delay=15000
      else if (syncError==='serverBusy') delay=Math.max(30000,Math.min(delay*2,120000))
      else delay=delay===15000?4000:Math.min(delay*2,120000)
    }
    schedule(!ok?delay:!account?.approved?5000:account.pending?700:delay)
    onAccount(false)
  })
  return saving.then(()=>ok)
}

// Apply each edit to the most recently committed version. On disk error,
// neither an unconfirmed fingerprint nor a half-saved host becomes current.
export function edit(change:(next:Profile)=>void, beforeSave?:()=>Promise<boolean>, binding?:Association, hostEdit?:HostEdit) {
  let success=false
  const cloud=inCloud
  const base=revision
  saving=saving.then(async()=>{
    if (cloud!==inCloud || (cloud && (document.querySelector('dialog[open][data-stale]') ||
        revision!==base)))
      throw Error('stale')
    const next=profile(prefs,cloud)
    change(next)
    const checked=profile(next,cloud)
    const value=cloud?undefined:serialize(checked,useAccount)
    if (beforeSave && !await beforeSave()) return
    if (inCloud) {
      // Only send explicitly edited fields. Device login preferences and
      // directory paths must not cross the account boundary.
      let patch:HostEdit|undefined
      if (hostEdit) {
        const {hostId,groupId,tags,note,osIcon,theme,backspace}=hostEdit
        patch={hostId,groupId,tags,note,osIcon,theme,backspace}
      }
      const state=await call('save',{generation:account!.generation,data:checked,binding,hostEdit:patch})
      apply(state)
      schedule(600)
      onAccount(false)
    } else {
      await request('save',{value})
      prefs=local=checked
    }
    success=true
  }).catch((error:Error)=>{
    if (error.message==='stale') toast(t('其他设备已更新资料，请重新打开再编辑。','Records changed. Reopen the form before editing.'))
    else if (error.message==='profileSize') toast(t('本机资料超出 1 MiB，请缩短备注或减少条目。','Local data exceeds 1 MiB. Shorten notes or remove entries.'))
    else if (error.message==='save') toast(t('无法保存。请检查输入，并在桌面端核对跳板、转发或启动片段依赖。','Cannot save. Check your input and any jump, forward or startup snippet dependencies on desktop.'))
    else toast(t('无法保存，请检查输入和设备存储空间','Could not save. Check your entry and device storage.'))
  })
  return saving.then(()=>success)
}

// Keep direct account records separate from device-only pins. In particular,
// saving an unrelated profile edit must not revive a revoked account pin.
export function trustedKey(key:string) {
  if (!inCloud) return prefs.pins[key]
  if (account?.pinConflicts?.includes(key)) return undefined
  return account?.accountPins?.[key] ?? prefs.pins[key]
}

export function changePin(action:'trust'|'forgetPin',host:string,port:number,fingerprint:string) {
  const base=account?.generation
  let ok=false
  saving=saving.then(async()=>{
    if (!inCloud || !account?.approved || account.generation!==base ||
        document.querySelector('dialog[open][data-stale]')) throw Error('stale')
    const state=await call(action,{host,port,fingerprint,generation:base})
    apply(state)
    schedule(600)
    onAccount(false)
    ok=true
  }).catch(()=>toast(t('指纹无法更新，请刷新资料后重新核对。','Could not update host key. Refresh and verify again.')))
  return saving.then(()=>ok)
}

// Recheck after an in-flight pull. A queued connection may already be
// closed by the time the account is available again.
export function connectAccount(fields:object, generation:number, current:()=>boolean) {
  const sent=saving.then(async()=>{
    if (!current() || !inCloud || !account?.approved || account.generation!==generation) throw Error('stale')
    await request('sync',{action:'connect',generation,...fields})
  })
  saving=sent.catch(()=>{})
  return sent
}
