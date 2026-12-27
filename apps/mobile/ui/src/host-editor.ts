import { ArrowRight, Check, ChevronRight, FolderOpen, Network, Search, Server, ShieldCheck, SquareTerminal, StickyNote, Trash2 } from 'lucide'
import { badge } from '../../../console/src/artwork'
import { request } from './bridge'
import { forget, sameLogin } from './credentials'
import { editorLogin } from './editor-login'
import { appearance } from './host-appearance'
import { organize } from './host-organize'
import { editorPanel, picker } from './host-panel'
import { type Host, directoryPath, endpoint, hostNoteLength, parseTarget, pinKey, validNote } from './model'
import { account, edit, hostMetadata, inCloud, prefs, trustedKey, type HostEdit } from './store'
import { button, confirmAction, el, field, icon, t, toast } from './ui'

function section(title:string,glyph:Parameters<typeof icon>[0],...items:HTMLElement[]) {
  return el('section','edit-block',el('h3','edit-caption',icon(glyph,16),title),el('div','edit-section',...items))
}

function entry(title:string,input:HTMLInputElement|HTMLSelectElement) {
  input.setAttribute('aria-label',title)
  return el('label','edit-field',el('span','',title),input)
}

function routeField(h:Host) {
  const direct=t('直连','Direct connection')
  const title=t('跳板机','Jump host')
  const choices=prefs.hosts.filter(v=>v.id!==h.id && !v.jumpId && /^[a-f0-9]{32}$/.test(v.id))
  const jump=el('select','jump-host')
  jump.hidden=true
  jump.append(new Option(direct,''))
  for (const row of choices) jump.append(new Option(row.label || row.host,row.id))
  jump.value=h.jumpId ?? ''
  const caption=el('bdi','cut',jump.selectedOptions[0]?.text ?? '')
  const open=button('',null,()=>{
    const {body,close}=picker(title,open)
    const input=field(t('搜索主机、分组、标签','Search hosts, groups, tags'),'',128,'search')
    input.className='jump-search'
    input.setAttribute('aria-label',input.placeholder)
    const list=el('div','organize-list')
    function option(row?:Host) {
      const id=row?.id ?? ''
      const choice=button('',null,()=>{
        if (id!==jump.value) {
          jump.value=id
          caption.textContent=jump.selectedOptions[0].text
          // Changing a route clears any pending login association.
          jump.dispatchEvent(new Event('input',{bubbles:true}))
        }
        close()
      },'jump-option')
      choice.dataset.id=id
      choice.setAttribute('aria-pressed',String(id===jump.value))
      if (row) choice.append(badge(hostMetadata(row).osIcon),el('span','lines',
        el('bdi','cut',row.label || row.host),el('small','cut',(row.username?row.username+'@':'')+endpoint(row))))
      else choice.append(icon(Network),el('bdi','',direct))
      if (id===jump.value) choice.append(icon(Check,18))
      list.append(choice)
    }
    input.oninput=()=>{
      const q=input.value.trim().toLowerCase()
      list.replaceChildren()
      if (!q) option()
      for (const row of choices) {
        if (!q || [row.label,row.group,row.username,endpoint(row),...hostMetadata(row).tags ?? []]
          .join(' ').toLowerCase().includes(q)) option(row)
      }
      if (!list.childElementCount) list.append(el('p','muted',t('未找到可用的直连主机','No available direct hosts')))
      body.scrollTop=0
    }
    body.append(el('div','organize-query',icon(Search,18),input),list)
    input.dispatchEvent(new Event('input'))
  },'pick-jump')
  open.disabled=!choices.length
  open.append(el('span','',title),caption,icon(ChevronRight,18))
  return {jump,route:el('div','edit-route',open,jump)}
}

// Notes are never part of the regular account snapshot. Until a requested
// note is fully loaded, other fields may be edited without overwriting it.
function noteField(h:Host,dialog:HTMLDialogElement) {
  const info=hostMetadata(h)
  const note=el('textarea','edit-note')
  note.placeholder=t('添加备注，请勿填写凭据','Add a note without credentials')
  note.setAttribute('aria-label',t('备注','Notes'))
  note.autocomplete='off'
  note.spellcheck=false
  note.maxLength=hostNoteLength
  note.value=info.note ?? ''
  let before=note.value
  const state=el('small','note-count')
  const count=()=>{state.textContent=note.value.length+' / '+hostNoteLength}
  note.oninput=count
  count()
  const locked=()=>{state.textContent=t('请在桌面端查看和编辑此备注','View and edit this note on desktop')}
  if (inCloud && info.hasNote) {
    const generation=account!.generation
    note.disabled=true
    state.textContent=t('正在读取…','Loading…')
    void request<{note:string;noteLocked?:boolean}>('sync',{action:'hostDetails',generation,hostId:h.id}).then(result=>{
      if (!dialog.open || !inCloud || account?.generation!==generation ||
          dialog.dataset.stale || result.noteLocked || !validNote(result.note)) return locked()
      note.value=result.note
      before=note.value
      note.disabled=false
      count()
    }).catch(()=>{state.textContent=t('暂时无法读取，保存时将保留原备注','Unavailable. Saving will leave the original note unchanged.')})
  }
  return {note,block:el('div','editor-notes',note,state),changed:()=>!note.disabled && note.value!==before}
}

export function editHost(h:Host,existing:boolean,groupId:string|undefined,
  finish:(saved?:Host,open?:boolean)=>void,restore:()=>void) {
  const cloud=inCloud
  const {dialog,body,foot,close,track}=editorPanel(existing?t('编辑主机','Edit host'):t('新建主机','New host'),restore)
  const meta=hostMetadata(h)
  const look=appearance(meta)
  const label=field(t('默认显示地址','Defaults to address'),h.label)
  label.className='edit-name'
  const addr=field('server.example.com',h.host,255)
  addr.className='edit-address'
  addr.inputMode='url'
  const port=field('22',String(h.port),5)
  port.className='edit-port'
  port.inputMode='numeric'
  const user=field(cloud?t('连接时询问','Ask on connection'):'user',h.username,128)
  user.className='edit-user'
  const {jump,route}=routeField(h)
  const dependent=prefs.hosts.find(v=>v.jumpId===h.id)
  const inUse=()=>toast(t('请先为「'+(dependent?.label || dependent?.host)+'」更换跳板机。','Change the jump host on '+(dependent?.label || dependent?.host)+' first.'))
  const login=editorLogin(h,dialog,user,addr,port,jump)
  const organizeHost=organize(h,groupId ?? meta.groupId)
  const backspace=el('select','edit-backspace')
  backspace.append(new Option(t('默认','Default'),''),new Option('DEL  ·  ^?','del'),new Option('BS  ·  ^H','bs'))
  backspace.value=meta.backspace ?? ''
  const path=field(t('用户主目录','Home directory'),meta.sftpPath,4096)
  path.className='edit-path'
  const notes=noteField(h,dialog)
  const trust=el('details','edit-trust')
  const updateTrust=()=>{
    const target=parseTarget(addr.value)
    const value=target && trustedKey(pinKey({...h,host:target.host,port:Number(port.value),jumpId:jump.value || undefined}))
    trust.hidden=!value
    if (!value) {trust.replaceChildren();return}
    trust.replaceChildren(el('summary','',icon(ShieldCheck,16),t('已信任的主机指纹','Trusted host key')),
      el('code','',value))
  }
  for (const control of [addr,port,jump]) control.addEventListener('input',updateTrust)
  updateTrust()
  // Accept the same paste format as Quick Connect. Never parse passwords,
  // shell commands, URL parameters or file paths into the saved target.
  addr.onpaste=e=>{
    const text=e.clipboardData?.getData('text/plain').trim()
    if (!text || addr.selectionStart!==0 || addr.selectionEnd!==addr.value.length) return
    const raw=text.replace(/^ssh:\/\//i,'')
    const parsed=parseTarget(raw)
    if (!parsed) return
    e.preventDefault()
    addr.value=parsed.host
    if (parsed.username) user.value=parsed.username
    if (/^(?:[^@]+@)?(?:\[[^\]]+\]|[^:]+):\d+$/.test(raw)) port.value=String(parsed.port)
    addr.dispatchEvent(new Event('input',{bubbles:true}))
  }
  const form=el('form','edit-form',
    section(t('主机','Host'),Server,
      el('div','edit-title',look.iconButton,entry(t('名称','Name'),label)),
      el('div','edit-endpoint',entry(t('主机地址','Address'),addr),entry(t('端口','Port'),port)),
      organizeHost.groupRow,organizeHost.tagsRow),
    section(t('SSH 登录','SSH login'),ShieldCheck,entry(t('用户名','Username'),user),login.box),
    section(t('连接路径','Connection'),Network,route,trust),
    section(t('终端','Terminal'),SquareTerminal,look.themeRow,entry(t('退格键','Backspace'),backspace)),
    ...cloud?[]:[section('SFTP',FolderOpen,entry(t('起始目录','Start directory'),path))],
    section(t('备注','Notes'),StickyNote,notes.block))
  body.append(form)
  const snapshot=()=>JSON.stringify([label.value,addr.value,port.value,user.value,jump.value,
    login.link?.change(),login.values(),organizeHost.values(),look.values(),backspace.value,path.value])
  const initial=snapshot()
  const original=look.values()
  track(()=>snapshot()!==initial || notes.changed())
  function invalid(input:HTMLElement,message:string) {
    input.focus()
    input.scrollIntoView({block:'nearest'})
    toast(message)
  }
  const busy=()=>!dialog.open || dialog.getAttribute('aria-busy')==='true'
  async function write(run:()=>Promise<boolean>,done:()=>void) {
    if (busy()) return
    dialog.setAttribute('aria-busy','true')
    body.inert=foot.inert=true
    try {
      if (await run() && dialog.open) {close();done()}
    } finally {
      dialog.removeAttribute('aria-busy')
      body.inert=foot.inert=false
    }
  }
  function save(open:boolean) {
    if (busy()) return
    const address=addr.value.trim()
    const dest=parseTarget(address)
    if (!dest || dest.username || (!dest.host.includes(':') && address.includes(':')) ||
      (address.startsWith('[') && !address.endsWith(']')))
      return invalid(addr,t('请单独输入主机名或 IP 地址','Enter just the hostname or IP address'))
    const n=Number(port.value)
    if (!/^\d+$/.test(port.value) || n<1 || n>65535)
      return invalid(port,t('端口范围为 1 至 65535','Port must be between 1 and 65535'))
    if (!cloud && !user.value.trim()) return invalid(user,t('请填写用户名','Enter a username'))
    if (!organizeHost.validate()) return
    if (!cloud && path.value && !directoryPath(path.value))
      return invalid(path,t('请输入绝对路径，例如 /var/log','Use an absolute path such as /var/log'))
    if (notes.changed() && !validNote(notes.note.value))
      return invalid(notes.note,t('备注中含有不支持的字符','Notes contain unsupported characters'))
    const {group,groupId,tags}=organizeHost.values()
    const {osIcon,theme}=look.values()
    const key=backspace.value as 'bs'|'del'|''
    const result:Host={id:h.id,label:label.value.trim(),host:dest.host,port:n,
      username:user.value.trim(),group,favorite:h.favorite}
    if (jump.value) result.jumpId=jump.value
    const patch:HostEdit={hostId:h.id}
    if (cloud) {
      if (groupId!==undefined && groupId!==(meta.groupId ?? '')) patch.groupId=groupId
      if (!meta.tagsLocked && JSON.stringify(tags)!==JSON.stringify(meta.tags ?? [])) patch.tags=tags
      if (notes.changed()) patch.note=notes.note.value
      if (osIcon!==original.osIcon) patch.osIcon=osIcon
      if (theme!==original.theme) patch.theme=theme
      if (key!==(meta.backspace ?? '')) patch.backspace=key
    } else {
      result.options={osIcon,theme,tags,note:notes.changed()?notes.note.value:h.options?.note,
        backspace:key || undefined,sftpPath:path.value,...login.values()}
    }
    const changed=existing && !sameLogin(h,result)
    if (changed && dependent) return inUse()
    const binding=login.link?.change()
    const commit=()=>write(()=>edit(p=>{
      const idx=p.hosts.findIndex(v=>v.id===h.id)
      if (existing && idx<0 || !existing && idx>=0) throw Error('stale')
      if (idx<0) p.hosts.push(result)
      else p.hosts[idx]=result
      if (changed) {
        p.resume=p.resume.filter(id=>id!==h.id)
        for (const pin of Object.keys(p.pins)) if (pin.startsWith('via/'+h.id+'/')) delete p.pins[pin]
      }
    },changed?()=>forget(h):undefined,binding,Object.keys(patch).length>1?patch:undefined),
      ()=>finish(prefs.hosts.find(row=>row.id===result.id),open))
    if (changed || (existing && binding)) confirmAction(t('更改登录信息？','Change login details?'),
      binding?login.link!.confirmation(result,!!changed):cloud?t('会同步到其他设备，并解除原有的身份和启动片段关联。','This change syncs to other devices and detaches any linked identity and startup snippet.'):
      t('更改地址、端口、用户名或跳板机会移除此主机的本机凭据。','Changing the address, port, username or jump host removes the saved login.'),
      t('更改','Change'),commit)
    else void commit()
  }
  form.onsubmit=e=>{e.preventDefault();save(false)}
  if (existing) foot.append(button(t('删除主机','Delete host'),Trash2,()=>{
    if (dependent) return inUse()
    confirmAction(t('删除主机？','Delete host?'),cloud?
      t('也会从其他设备删除此主机，已打开的会话会保留。','This also deletes the host on other devices. Open sessions stay connected.'):
      t('将同时移除本机凭据，保留当前会话和已信任的指纹。','The saved login will be removed. Open sessions and trusted host keys will be kept.'),
      t('删除','Delete'),()=>write(()=>edit(p=>{
        p.hosts=p.hosts.filter(v=>v.id!==h.id)
        p.resume=p.resume.filter(id=>id!==h.id)
        for (const pin of Object.keys(p.pins)) if (pin.startsWith('via/'+h.id+'/')) delete p.pins[pin]
      },()=>forget(h)),()=>finish()))
  },'solo red push'))
  foot.append(button(t('保存','Save'),Check,()=>save(false),'subtle'),
    button(t('保存并连接','Save & connect'),ArrowRight,()=>save(true),'primary'))
}
