import {
  ArrowRight, ArrowUpRight, X, KeyRound,
  Server, Plus, Settings, ShieldCheck, SquareTerminal, Trash2,
  Braces, CircleAlert,
} from 'lucide'
import { forget, removeLoginAction, sameLogin, storedKind } from './credentials'
import { identityPage, refreshIdentities } from './identities'
import { SettingsPage } from './settings'
import { refreshSessionTabs } from './session-tabs'
import { bindingForm } from './cloud-login'
import { HostDirectory } from './hosts'
import { describePin } from './routes'
import { snippetPage } from './snippets'
import { identifier } from './bridge'
import { type Host, endpoint, parseTarget, pinKey } from './model'
import { account, inCloud, initSync, prefs, edit, load } from './store'
import { showReadOnly, syncChanged } from './sync'
import { active, choose, connect, initSessions, sessions, workspace } from './sessions'
import { button, confirmAction, el, field, icon, language, sheet, t, toast } from './ui'
import logo from '../../../../assets/TermFerry.png'
import './style.css'

type Page='hosts'|'sessions'|'terminal'|'snippets'|'keys'|'settings'
let page:Page='hosts'
const library=new HostDirectory(hostEditor,quickConnect)
const preferences=new SettingsPage(refresh,()=>go('keys'))
const root=document.getElementById('app')!
const nav=el('nav','nav')
const main=el('main','main')
const side=el('aside','side')
const dock=el('div','dock expanded',side,workspace)
root.append(nav,main,dock)
initSessions(refresh,go)

function go(next:Page) {
  if (next!=='terminal') choose()
  if (page!==next && (page==='sessions' || page==='terminal')) {
    main.replaceChildren()
    side.replaceChildren()
  }
  page=next
  root.dataset.page=page
  dock.hidden=page!=='terminal'
  main.hidden=page==='terminal'
  if (page==='hosts') library.mount(main)
  if (page==='snippets') snippetPage(main)
  if (page==='keys') identityPage(main)
  if (page==='settings') preferences.mount(main)
  main.scrollTop=0
  refresh()
}

function refresh() {
  const brand=el('img','mark')
  brand.src=logo
  brand.alt=''
  const tabs=[
    button(t('主机','Hosts'),Server,()=>{library.reset();go('hosts')}),
    button(t('会话','Sessions'),SquareTerminal,()=>go('sessions')),
    button(t('片段','Snippets'),Braces,()=>go('snippets'),'nav-snippets'),
    button(t('密钥','Keys'),KeyRound,()=>go('keys'),'nav-keys'),
    button(t('设置','Settings'),Settings,()=>go('settings')),
  ]
  if (sessions.length) tabs[1].append(el('small','count',String(sessions.length)))
  else if (prefs.resume.length) {
    const count=el('small','count recover-count',String(prefs.resume.length))
    count.title=t('上次打开','Previously open')
    tabs[1].append(count)
  }
  tabs[page==='hosts'?0:page==='snippets'?2:page==='keys'?3:page==='settings'?4:1].setAttribute('aria-current','page')
  nav.replaceChildren(el('div','nav-brand',brand,el('strong','','TermFerry')),...tabs)
  if (page==='hosts') library.render()
  if (page==='sessions' || page==='terminal') sessionList()
  refreshSessionTabs()
}

function sessionList() {
  const panel=page==='terminal'?side:main
  const list=el('div','session-list')
  const heading=el('header','title',el('h1','',t('会话','Sessions')),
    button(t('新建会话','New session'),Plus,()=>go('hosts'),'solo subtle'))
  for (const s of sessions) {
    const action=button('',null,()=>choose(s),'session-link')
    const state=s.questions.waiting?t('等待认证','Awaiting sign-in'):s.state==='live'?t('已连接','Connected'):s.state==='opening'?t('正在连接','Connecting'):t('已断开','Disconnected')
    action.append(el('span','dot '+s.state),el('span','lines',el('strong','cut',s.title),
      el('small','cut',s.destination),el('small','session-status',state)))
    if (s.tunnels.count) action.querySelector('.session-status')!.append(t(' · 转发 ',' · Forwards ')+s.tunnels.count)
    const item=el('div','session-item',action,button(t('关闭','Close')+' '+s.title,X,()=>s.close(),'solo'))
    if (s===active) item.classList.add('selected')
    list.append(item)
  }
  const resume=prefs.resume.filter(id=>!sessions.some(s=>s.current() && s.host.id===id))
  if (resume.length) {
    list.append(el('h2','resume-title',t('上次打开','Previously open')))
    for (const id of resume) {
      const h=prefs.hosts.find(h=>h.id===id)
      if (!h) continue
      const retry=button('',null,()=>connect(h),'session-link resume-link')
      retry.append(icon(SquareTerminal),el('span','lines',el('strong','cut',h.label || h.host),
        el('small','cut',(h.username?h.username+'@':'')+endpoint(h)),el('small','session-status',t('重新登录','Sign in again'))))
      list.append(el('div','session-item',retry,button(t('从列表移除','Dismiss')+' '+(h.label || h.host),X,async()=>{
        if (await edit(p=>{p.resume=p.resume.filter(v=>v!==id)})) refresh()
      },'solo dismiss-resume')))
    }
  }
  if (!sessions.length && !resume.length) list.append(el('div','empty',el('span','empty-symbol',icon(SquareTerminal,34)),
    el('h2','',t('还没有会话','No open sessions')),
    button(t('选择主机','Choose a host'),ArrowUpRight,()=>go('hosts'),'primary')))
  panel.replaceChildren(heading,list)
}

function blank():Host {
  return {id:identifier(),label:'',host:'',username:'',port:22,group:'',favorite:false}
}

function quickConnect(target:NonNullable<ReturnType<typeof parseTarget>>) {
  // A typed address might be private to a configured jump host. Never probe
  // its DNS name on the local network before the user chooses a route.
  const blocked=inCloud && account?.readOnlyHosts?.find(h=>h.host===target.host && h.port===target.port)
  if (blocked) return showReadOnly(blocked)
  const matches=prefs.hosts.filter(h=>endpoint(h)===endpoint(target) &&
    (!target.username || !h.username || h.username===target.username) && h.jumpId)
  if (!matches.length) return connect({...blank(),...target})
  const {body,foot,close}=sheet(t('选择连接路径','Choose a route'),'quick-route')
  body.append(el('p','muted',t('此地址已配置跳板机。选择已保存的路径，或明确使用本机网络直连。',
    'This address has a jump host. Choose a saved route or explicitly connect directly from this device.')))
  for (const h of matches) {
    const open=button('',null,()=>{close();connect(h)},'session-link subtle')
    open.append(el('span','lines',el('strong','cut',h.label || h.host),el('small','route-hint',
      (h.username?h.username+'@':'')+describePin(pinKey(h)))))
    body.append(open)
  }
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),
    button(t('本次直连','Direct once'),ArrowRight,()=>{close();connect({...blank(),...target})}))
}

function hostEditor(existing?:Host,initialGroup='') {
  const h=existing ?? {...blank(),...parseTarget(library.query),group:initialGroup}
  const {body,foot,close,dialog}=sheet(existing?t('编辑主机','Edit host'):t('添加主机','Add host'),'editor')
  const label=field(t('可选，默认显示主机地址','Optional, defaults to address'),h.label)
  const addr=field('server.example.com',h.host,255)
  addr.inputMode='url'
  const port=field('22',String(h.port),5)
  port.inputMode='numeric'
  const user=field(inCloud?t('留空则连接时询问','Leave blank to ask on connection'):'user',h.username,128)
  const group=field(t('可选','Optional'),h.group,64)
  const jump=el('select','jump-host')
  jump.append(new Option(t('直连','Direct connection'),''))
  for (const other of prefs.hosts) {
    if (other.id!==h.id && !other.jumpId && /^[a-f0-9]{32}$/.test(other.id))
      jump.append(new Option((other.label?other.label+' · ':'')+(other.username?other.username+'@':'')+endpoint(other),other.id))
  }
  jump.value=h.jumpId ?? ''
  const route=el('label','',t('跳板机','Jump host'),jump)
  route.hidden=jump.options.length===1
  const dependent=prefs.hosts.find(v=>v.jumpId===h.id)
  const inUse=()=>toast(t('请先为「'+(dependent?.label || dependent?.host)+'」更换跳板机。','Change the jump host on '+(dependent?.label || dependent?.host)+' first.'))
  const choices=el('datalist')
  choices.id='groups'
  for (const name of library.groupNames()) choices.append(new Option(name,name))
  group.setAttribute('list',choices.id)
  const help=el('p','muted',t('连接时再输入密码或私钥。','Enter your password or private key when connecting.'))
  const login=el('div','fields',help)
  const link=inCloud?bindingForm(h,login,user,addr,port,jump):undefined
  if (existing && !inCloud) void storedKind(h.id).then(kind=>{
    if (kind && dialog.open) login.replaceChildren(
      el('div','saved-hint',icon(ShieldCheck),kind==='key'?t('本机已保存私钥','Key saved on device'):t('本机已保存密码','Password saved on device')),
      removeLoginAction(h,()=>login.replaceChildren(help)))
  }).catch(()=>{
    help.textContent=t('本机凭据暂不可用。','Saved login unavailable.')
    if (dialog.open) login.append(removeLoginAction(h,()=>{
      help.textContent=t('已移除本机凭据。','Saved login removed.')
      login.replaceChildren(help)
    }))
  })
  const form=el('form','fields',
    el('label','',t('名称','Name'),label),
    el('div','address',el('label','',t('主机地址','Address'),addr),el('label','',t('端口','Port'),port)),
    el('label','',t('用户名','Username'),user),el('label','',t('分组','Group'),group),choices,
    route,login)
  body.append(form)
  let saving=false
  function save(open:boolean) {
    if (!dialog.open || saving) return
    const address=addr.value.trim()
    const dest=parseTarget(address)
    if (!dest || dest.username || (!dest.host.includes(':') && address.includes(':')) ||
      (address.startsWith('[') && !address.endsWith(']'))) {
      addr.focus()
      return toast(t('请单独输入主机名或 IP 地址','Enter just the hostname or IP address'))
    }
    const n=Number(port.value)
    if (!/^\d+$/.test(port.value) || n<1 || n>65535) {
      port.focus()
      return toast(t('端口范围为 1 至 65535','Port must be between 1 and 65535'))
    }
    if (!inCloud && !user.value.trim()) {
      user.focus()
      return toast(t('请填写用户名','Enter a username'))
    }
    const result:Host={id:h.id,label:label.value.trim(),host:dest.host,port:n,
      username:user.value.trim(),group:group.value.trim(),favorite:h.favorite}
    if (jump.value) result.jumpId=jump.value
    const changed=existing && !sameLogin(h,result)
    if (changed && dependent) return inUse()
    const binding=link?.change()
    async function commit() {
      if (!dialog.open || saving) return
      saving=true
      const ok=await edit(p=>{
        const idx=p.hosts.findIndex(v=>v.id===h.id)
        if (idx<0) p.hosts.push(result)
        else p.hosts[idx]=result
        if (changed) {
          p.resume=p.resume.filter(id=>id!==h.id)
          for (const key of Object.keys(p.pins)) if (key.startsWith('via/'+h.id+'/')) delete p.pins[key]
        }
      },changed?()=>forget(h):undefined,binding)
      saving=false
      if (!ok) return
      const shouldOpen=open && dialog.open
      close()
      const actual=prefs.hosts.find(row=>row.id===result.id) ?? result
      library.reset(actual)
      go('hosts')
      if (shouldOpen) connect(actual)
    }
    if (changed || (existing && binding)) confirmAction(t('更改登录信息？','Change login details?'),
      binding?link!.confirmation(result,!!changed):inCloud?t('会同步到其他设备，并解除原有的身份和启动片段关联。','This change syncs to other devices and detaches any linked identity and startup snippet.'):
      t('更改地址、端口、用户名或跳板机会移除此主机的本机凭据。','Changing the address, port, username or jump host removes the saved login.'),
      t('更改','Change'),commit)
    else void commit()
  }
  form.onsubmit=e=>{e.preventDefault();void save(false)}
  if (existing) foot.append(button(t('删除主机','Delete host'),Trash2,()=>{
    if (dependent) return inUse()
    confirmAction(t('删除主机？','Delete host?'),inCloud?
      t('也会从其他设备删除此主机，已打开的会话会保留。','This also deletes the host on other devices. Open sessions stay connected.'):
      t('将同时移除本机凭据，保留当前会话和已信任的指纹。','The saved login will be removed. Open sessions and trusted host keys will be kept.'),
      t('删除','Delete'),async()=>{
        if (!await edit(p=>{
          p.hosts=p.hosts.filter(v=>v.id!==h.id)
          p.resume=p.resume.filter(id=>id!==h.id)
          for (const key of Object.keys(p.pins)) if (key.startsWith('via/'+h.id+'/')) delete p.pins[key]
        },()=>forget(h))) return
        close();go('hosts')
      })
  },'solo red push'))
  foot.append(button(t('保存','Save'),null,()=>void save(false),'subtle'),
    button(t('保存并连接','Save & connect'),null,()=>void save(true),'primary'))
}

function back() {
  const dialogs=document.querySelectorAll<HTMLDialogElement>('dialog[open]')
  if (dialogs.length) { dialogs[dialogs.length-1].close();return true }
  if (page==='settings' && preferences.back()) return true
  if (page==='terminal' && active?.term.closeSearch()) return true
  if (page==='terminal') {go('sessions');return true}
  if (page!=='hosts') {go('hosts');return true}
  return library.back()
}

window.termferryBack=back
window.addEventListener('keydown',e=>{
  if (e.isComposing || document.querySelector('dialog[open]')) return
  if (page==='terminal') return // let the remote shell own Esc and Ctrl shortcuts
  if (e.key==='Escape' && back()) e.preventDefault()
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase()==='k') {
    e.preventDefault()
    go('hosts')
    library.focus()
  }
})

language('system')
load().then(()=>{
  let cloud=inCloud
  initSync(changed=>{
    if (changed) {
      const switched=cloud!==inCloud
      cloud=inCloud
      if (switched) library.reset()
      if (page==='hosts' && !switched) refresh()
      else if (page==='terminal' || page==='sessions') refresh()
      else if (page==='keys' && !switched) refreshIdentities()
      else go(page)
    }
    syncChanged()
    if (page==='settings') preferences.statusChanged()
  },()=>!sessions.length && !document.querySelector('dialog[open]:not(.sync-sheet)'))
  go('hosts')
}).catch(()=>{
  root.replaceChildren(el('div','empty',icon(CircleAlert,36),el('h2','',t('无法读取本机资料','Local data unavailable')),
    el('p','muted',t('已保留原始数据，请重新打开应用。','Your data is unchanged. Reopen the app.'))))
})
