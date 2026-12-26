import { request } from './bridge'
import { defaults, profile, type Profile } from './model'
import { language, toast, t } from './ui'

export interface SyncDevice {
  id:string; name:string; platform:string; version:string; approved:boolean; revoked:boolean
  lastActive:number|null; pairing:string
}
export type Version={kind:string;label:string}|null
export interface SyncState {
  review?:{id:string;local:Version;remote:Version}[]
  busy:boolean; loggedIn:boolean; approved:boolean; server:string; name:string; deviceId:string
  managed:boolean; delegated:boolean; pairing?:string; generation:number; fault:string|null
  data?:Profile; skipped?:number; identities?:Record<string,'key'|'password'>
  pending?:number; conflicts?:number; lastSync?:number; devices?:SyncDevice[]
}

export let local=defaults()
export let prefs=local
export let inCloud=false
export let account:SyncState|undefined
export let syncing=''
export let syncError=''
let useAccount=false
let cancel=false
let saving=Promise.resolve()
let revision=0
let timer:number|undefined
let delay=15000
let onAccount=(changed:boolean)=>{}
let canSwitch=()=>true

// The standalone file contains its own records and a view selector only.
// Never merge a downloaded profile into it, even on logout or failed saves.
async function persist(value:Profile, selected:boolean) {
  await request('save',{value:JSON.stringify({...value,...(selected?{accountView:true}:{})})})
}

export async function load() {
  const {value}=await request('load')
  if (value!=null) {
    const raw=JSON.parse(value)
    prefs=local=profile(raw)
    useAccount=raw.accountView===true
  }
  language(prefs.language)
  if (useAccount) await syncAction('status')
}

export function initSync(refresh:(changed:boolean)=>void,idle:()=>boolean) {
  onAccount=refresh
  canSwitch=idle
  const resume=()=>{if (!document.hidden) schedule(500)}
  window.addEventListener('online',resume)
  document.addEventListener('visibilitychange',resume)
  schedule(900)
}

function schedule(ms:number) {
  clearTimeout(timer)
  if (!account?.loggedIn || !useAccount) return
  timer=window.setTimeout(()=>{
    const pending=account?.loggedIn && !account.approved
    const modal=document.querySelector(pending?'dialog[open]:not(.sync-sheet),.sync-sheet form':'dialog[open]')
    if (document.hidden || syncing || modal) return schedule(2000)
    void syncAction('run')
  },ms)
}

async function select(selected:boolean) {
  if (useAccount===selected) return
  await persist(local,selected)
  useAccount=selected
}

function apply(state:SyncState) {
  const next=state.approved ? profile(state.data) : undefined
  const switched=inCloud!==!!(useAccount && next)
  const current=useAccount && next ? next : local
  const changed=switched || JSON.stringify(current)!==JSON.stringify(prefs)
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
  prefs=current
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
export function syncAction(action:string,fields:object={}) {
  if (syncing) return Promise.resolve(false)
  syncing=action
  cancel=false
  syncError=''
  let ok=false
  onAccount(false)
  saving=saving.then(async()=>{
    if (action==='local' || action==='cloud') {
      if (!canSwitch() || (action==='cloud' && !account?.approved)) throw Error('sessions')
      await select(action==='cloud')
      apply(account!)
    } else {
      if (action==='login' || action==='recover' || action==='logout') {
        if (!canSwitch()) throw Error('sessions')
        if (action!=='logout') await select(true)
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
      syncError=state.fault ?? ''
    }
    ok=!syncError
  }).catch(async(error:Error)=>{
    syncError=error.message
    if (syncError==='browser') {
      cancel=true
      try {apply(await call('cancel'))} catch { /* A new status request can finish cancellation. */ }
    }
  }).finally(()=>{
    syncing=''
    if (action==='run') delay=ok?15000:Math.min(delay*2,120000)
    schedule(!ok?delay:!account?.approved?5000:account.pending?700:delay)
    onAccount(false)
  })
  return saving.then(()=>ok)
}

// Apply each edit to the most recently committed version. On disk error,
// neither an unconfirmed fingerprint nor a half-saved host becomes current.
export function edit(change:(next:Profile)=>void, beforeSave?:()=>Promise<boolean>) {
  let success=false
  const cloud=inCloud
  const base=revision
  saving=saving.then(async()=>{
    if (cloud!==inCloud || (cloud && (document.querySelector('dialog[open][data-stale]') ||
        revision!==base)))
      throw Error('stale')
    const next=profile(prefs)
    change(next)
    const checked=profile(next)
    if (beforeSave && !await beforeSave()) return
    if (inCloud) {
      const state=await call('save',{generation:account!.generation,data:checked})
      apply(state)
      schedule(600)
      onAccount(false)
    } else {
      await persist(checked,useAccount)
      prefs=local=checked
    }
    success=true
  }).catch((error:Error)=>{
    if (error.message==='stale') toast(t('其他设备已更新资料，请重新打开再编辑。','Records changed. Reopen the form before editing.'))
    else if (error.message==='save') toast(t('无法保存。请检查输入，并在桌面端核对跳板、转发或启动片段依赖。','Cannot save. Check your input and any jump, forward or startup snippet dependencies on desktop.'))
    else toast(t('无法保存，请检查输入和设备存储空间','Could not save. Check your entry and device storage.'))
  })
  return saving.then(()=>success)
}
