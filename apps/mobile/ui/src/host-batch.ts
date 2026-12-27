import { Check, Folder, FolderMinus, FolderPlus } from 'lucide'
import { identifier } from './bridge'
import { forget } from './credentials'
import { endpoint, splitPin, type Host, type Profile } from './model'
import { account, edit, inCloud, prefs } from './store'
import { button, el, field, icon, sheet, t, toast } from './ui'
import './host-batch.css'

const count=(n:number)=>t(n+' 台主机',n+(n===1?' host':' hosts'))
const stale=()=>t('资料已更新，请重新选择主机。','Records changed. Select the hosts again.')
let saving=false

// The directory may refresh while a selection is open. Never resolve a stale
// selection against a different profile, even if a record ID was reused.
function selection(hosts:Host[]) {
  if (!hosts.length || saving || document.querySelector('.host-batch[open]')) return
  const current=new Set(prefs.hosts)
  if (hosts.some(h=>!current.has(h))) {toast(stale());return}
  return [...new Set(hosts)]
}

function groups() {
  const names=new Map<string,number>()
  if (inCloud) for (const {label} of account?.groups ?? []) names.set(label,(names.get(label) ?? 0)+1)
  for (const {group} of prefs.hosts) if (group && !names.has(group)) names.set(group,1)
  return names
}

function editor(kind:string,title:string,action:string,done:()=>void) {
  const original=prefs,cloud=inCloud,generation=cloud?account?.generation:undefined
  const current=()=>prefs===original && cloud===inCloud && (!cloud || generation===account?.generation)
  const {dialog,body,foot,close}=sheet(title,'host-batch batch-'+kind)
  const form=el('form','fields')
  const error=el('p','batch-error')
  error.role='alert'
  const cancel=button(t('取消','Cancel'),null,close,'subtle batch-cancel')
  const apply=button(action,null,()=>form.requestSubmit(),'batch-apply '+(kind==='delete'?'danger':'primary'))
  const dismiss=dialog.querySelector<HTMLButtonElement>('.sheet-head button')!
  dialog.addEventListener('cancel',e=>{if (dialog.getAttribute('aria-busy')==='true') e.preventDefault()})
  body.append(error,form)
  foot.append(cancel,apply)

  function submit(change:(next:Profile)=>void,cleanup?:()=>Promise<boolean>) {
    form.onsubmit=async e=>{
      e.preventDefault()
      if (saving || !dialog.open || apply.disabled) return
      if (!current()) {error.textContent=stale();apply.disabled=true;return}
      saving=true
      apply.disabled=cancel.disabled=dismiss.disabled=body.inert=true
      dialog.setAttribute('aria-busy','true')
      try {
        const ok=await edit(next=>{
          if (!current() || !dialog.open) throw Error('stale')
          change(next)
        },cleanup)
        if (ok) {close();done()}
        else if (!current()) error.textContent=stale()
        else if (cleanup) {
          // The OS credential vault and profile file cannot share a transaction.
          error.textContent=t('未删除主机。部分本机凭据可能已移除，请解锁设备并重试。',
            'No hosts were deleted. Some saved logins may have been removed. Unlock the device and retry.')
        }
        if (!ok && error.textContent) error.scrollIntoView({block:'nearest'})
      } finally {
        saving=false
        dialog.removeAttribute('aria-busy')
        cancel.disabled=dismiss.disabled=body.inert=false
        apply.disabled=!current()
      }
    }
  }
  return {form,apply,error,submit}
}

export function moveHosts(hosts:Host[],done:()=>void) {
  const selected=selection(hosts)
  if (!selected) return
  const total=count(selected.length)
  const {form,apply,error,submit}=editor('move',t('移动 '+total,'Move '+total),t('移动','Move'),done)
  const names=groups()
  const input=field(t('新分组名称','New group name'),'',64)
  input.className='batch-name'
  input.setAttribute('aria-label',input.placeholder)
  input.hidden=true
  const choices=el('div','batch-targets')
  let destination:string|undefined
  function choose(row:HTMLButtonElement,label?:string) {
    destination=label
    for (const target of choices.querySelectorAll('button')) target.setAttribute('aria-pressed',String(row===target))
    input.hidden=label!==undefined
    if (!input.hidden) input.focus()
    update()
  }
  function update() {
    const duplicate=destination===undefined && names.has(input.value.trim())
    error.textContent=duplicate?t('分组已存在，请选择已有分组。','This group exists. Choose it from the list.'):''
    apply.disabled=destination===undefined && (duplicate || !input.value.trim())
  }
  const create=button(t('新建组','New group'),FolderPlus,()=>choose(create),'batch-new')
  create.append(icon(Check,18))
  create.setAttribute('aria-pressed','false')
  input.oninput=update
  choices.append(create,input)
  const members=new Set(selected.map(h=>h.id))
  const currentGroups=new Set(selected.map(h=>h.group))
  for (const label of ['',...[...names.keys()].sort((a,b)=>a.localeCompare(b))]) {
    const ambiguous=(names.get(label) ?? 0)>1
    const row=button('',label?Folder:FolderMinus,()=>choose(row,label),'batch-target')
    row.dataset.group=label
    row.setAttribute('aria-pressed','false')
    row.disabled=ambiguous || (currentGroups.size===1 && currentGroups.has(label))
    row.append(el('bdi','',label || t('移出分组','Remove from group')))
    if (ambiguous) row.append(el('small','',t('同名分组需在桌面选择','Duplicate name · use desktop')))
    row.append(icon(Check,18))
    choices.append(row)
  }
  apply.disabled=true
  form.append(choices)
  submit(next=>{
    const label=destination ?? input.value.trim()
    for (const h of next.hosts) if (members.has(h.id)) h.group=label
  })
}

export function deleteHosts(hosts:Host[],done:()=>void) {
  const selected=selection(hosts)
  if (!selected) return
  const total=count(selected.length)
  const {form,apply,error,submit}=editor('delete',t('删除 '+total+'？','Delete '+total+'?'),t('删除','Delete'),done)
  const ids=new Set(selected.map(h=>h.id))
  form.append(el('p','',inCloud?
    t('这些主机会从账号及其他同步设备中删除。会话、独立身份和直连指纹会保留。',
      'These hosts will be deleted from your account and synced devices. Open sessions, identities and direct host keys will be kept.'):
    t('这些主机和对应的本机登录凭据将被删除。会话、独立密钥和直连指纹会保留。',
      'These hosts and their saved logins will be deleted from this device. Open sessions, separate keys and direct host keys will be kept.')))
  const list=el('ul','batch-hosts')
  for (const h of selected) list.append(el('li','',el('bdi','',h.label || h.host),
    el('bdi','',(h.username?h.username+'@':'')+endpoint(h))))
  form.append(list)
  // Rust checks the pre-edit graph, including hidden desktop routes and
  // forwards. Removing a gateway and its targets together is also blocked.
  const dependent=prefs.hosts.find(h=>h.jumpId && ids.has(h.jumpId))
  if (dependent) {
    const name=dependent.label || dependent.host
    error.textContent=t('请先为「'+name+'」更换跳板机，再删除所选主机。','Change the jump host on '+name+' before deleting this selection.')
    apply.disabled=true
    return
  }
  submit(next=>{
    next.hosts=next.hosts.filter(h=>!ids.has(h.id))
    next.resume=next.resume.filter(id=>!ids.has(id))
    for (const key of Object.keys(next.pins)) {
      const {jumpId}=splitPin(key)
      if (jumpId && ids.has(jumpId)) delete next.pins[key]
    }
  },inCloud?undefined:async()=>{
    for (const h of selected) if (!await forget(h)) return false
    return true
  })
}

export function duplicateHost(host:Host,done:()=>void) {
  if (!selection([host])) return
  const {form,apply,error,submit}=editor('duplicate',t('创建主机副本','Duplicate host'),t('创建副本','Duplicate'),done)
  const name=host.label || host.host
  const suffix=t(' 副本',' copy')
  const input=field(t('副本名称','New host name'),name.slice(0,96-suffix.length).replace(/[\ud800-\udbff]$/,'')+suffix,96)
  input.className='batch-name'
  input.oninput=()=>{apply.disabled=!input.value.trim()}
  const ambiguous=(groups().get(host.group) ?? 0)>1
  form.append(el('bdi','',endpoint(host)),el('label','',input.placeholder,input),el('p','muted',
    t('仅复制基本连接资料和跳板设置，不复制登录凭据、关联身份或启动片段。',
      'Only basic connection details and the jump setting are copied. Saved logins, linked identities and startup snippets are excluded.')))
  if (ambiguous) error.textContent=t('存在同名分组，副本将放在未分组区域。','The original group has a duplicate name. The copy will be ungrouped.')
  submit(next=>next.hosts.push({id:identifier(),host:host.host,port:host.port,username:host.username,
    label:input.value.trim(),group:ambiguous?'':host.group,favorite:false,...(host.jumpId?{jumpId:host.jumpId}:{})}))
}

export function copyHosts(hosts:Host[],done:()=>void) {
  const selected=selection(hosts)
  if (!selected) return
  const n=selected.length
  const original=prefs
  const label=t('复制地址','Copy addresses')
  const {dialog,body,foot,close}=sheet(label,'host-batch batch-copy')
  const text=el('textarea','config-text')
  text.value=selected.map(endpoint).join('\n')
  text.readOnly=true
  text.setAttribute('aria-label',label)
  const message=el('p','muted',t('长按文本可手动复制。','Press and hold the addresses to copy manually.'))
  function copy() {
    if (!dialog.open) return
    if (prefs!==original) {close();return toast(stale())}
    text.focus()
    text.select()
    let copied=false
    try {copied=document.execCommand('copy')} catch { /* Native selection menu remains available. */ }
    if (!copied) return
    close()
    done()
    toast(t('已复制 '+n+' 个地址','Copied '+n+(n===1?' address':' addresses')))
  }
  body.append(text,message)
  foot.append(button(t('取消','Cancel'),null,close,'subtle batch-cancel'),button(t('复制','Copy'),null,copy,'batch-apply primary'))
  copy()
}
