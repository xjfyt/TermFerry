import {
  ArrowRight, ArrowUpRight, ChevronRight, X, HardDrive, KeyRound, Languages, Monitor,
  Server, Plus, Search, Settings, ShieldCheck, Star, SquareTerminal, Trash2, Ellipsis,
  Braces, Minus, FileText, Folder, CircleAlert, Terminal,
} from 'lucide'
import { forget, removeLoginAction, sameLogin, storedKind } from './credentials'
import { identityPage } from './identities'
import { configAction } from './config'
import { describePin, jumpFor } from './routes'
import { snippetPage } from './snippets'
import searchLicense from '../node_modules/@xterm/addon-search/LICENSE?raw'
import { identifier } from './bridge'
import { type Host, endpoint, parseTarget, matchHost, pinKey } from './model'
import { account, inCloud, initSync, prefs, edit, load } from './store'
import { syncButton, syncChanged } from './sync'
import { active, choose, connect, initSessions, sessions, workspace } from './sessions'
import { button, confirmAction, el, field, icon, language, sheet, t, toast } from './ui'
import logo from '../../../../assets/TermFerry.png'
import notices from '../../../console/public/notices.txt?raw'
import fontNotice from '../../../../assets/LICENSE-SourceCodePro?raw'
import './style.css'

type Page='hosts'|'sessions'|'terminal'|'snippets'|'keys'|'settings'
let page:Page='hosts'
let filter:string|null=null
let query=''
let favorites=false
let search:HTMLInputElement
const root=document.getElementById('app')!
const nav=el('nav','nav')
const main=el('main','main')
const listing=el('div','listing')
const side=el('aside','side')
const dock=el('div','dock',side,workspace)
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
  if (page==='hosts') library()
  if (page==='snippets') snippetPage(main)
  if (page==='keys') identityPage(main)
  if (page==='settings') settings()
  main.scrollTop=0
  refresh()
}

function refresh() {
  const brand=el('img','mark')
  brand.src=logo
  brand.alt='TermFerry'
  const tabs=[
    button(t('主机','Hosts'),Server,()=>go('hosts')),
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
  nav.replaceChildren(brand,...tabs)
  if (page==='hosts') showHosts()
  if (page==='sessions' || page==='terminal') sessionList()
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
        el('small','cut',h.username+'@'+endpoint(h)),el('small','session-status',t('重新登录','Sign in again'))))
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
  const matches=prefs.hosts.filter(h=>endpoint(h)===endpoint(target) &&
    (!target.username || h.username===target.username) && h.jumpId)
  if (!matches.length) return connect({...blank(),...target})
  const {body,foot,close}=sheet(t('选择连接路径','Choose a route'),'quick-route')
  body.append(el('p','muted',t('此地址已配置跳板机。选择已保存的路径，或明确使用本机网络直连。',
    'This address has a jump host. Choose a saved route or explicitly connect directly from this device.')))
  for (const h of matches) {
    const open=button('',null,()=>{close();connect(h)},'session-link subtle')
    open.append(el('span','lines',el('strong','cut',h.label || h.host),el('small','route-hint',
      h.username+'@'+describePin(pinKey(h)))))
    body.append(open)
  }
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),
    button(t('本次直连','Direct once'),ArrowRight,()=>{close();connect({...blank(),...target})}))
}

function library() {
  const hasHosts=prefs.hosts.length>0
  const title=el('header','title',el('div','row host-heading',el('h1','',t('主机','Hosts')),syncButton(true)))
  const add=button(t('添加主机','Add host'),Plus,()=>hostEditor(),'primary')
  search=field(hasHosts?t('搜索或输入 user@host:port','Search or type user@host:port'):'user@host:port',query,410,'search')
  search.setAttribute('aria-label',t('搜索或快速连接','Search or quick connect'))
  search.enterKeyHint='go'
  search.oninput=()=>{query=search.value; showHosts()}
  const quick=el('form','quick',icon(hasHosts?Search:Terminal),search,
    button(t('快速连接','Quick connect'),ArrowRight,()=>quick.requestSubmit(),'solo'))
  quick.onsubmit=event=>{
    event.preventDefault()
    const target=parseTarget(search.value)
    if (!target) {
      search.focus()
      toast(t('请输入主机名或 user@host:port','Enter a hostname or user@host:port'))
      return
    }
    quickConnect(target)
  }
  if (!hasHosts) {
    const art=el('div','art',el('div','orbit'),
      el('div','screen',el('span','lights'),el('div','prompt',icon(Terminal,42)),el('i'),el('i')),
      el('div','satellite',icon(ShieldCheck,28)))
    art.setAttribute('aria-hidden','true')
    const content=el('section','welcome',art,el('h2','',t('连接到 SSH 主机','Connect to an SSH host')),
      el('p','muted',t('输入地址快速连接，或添加主机以便下次访问。','Connect by address or save a host for next time.')),
      quick,add)
    main.replaceChildren(title,content)
    return
  }
  title.append(add)
  main.replaceChildren(title,quick,listing)
}

function showHosts() {
  if (!listing.isConnected) return
  const groups=[...new Set(prefs.hosts.map(h=>h.group))].sort()
  if (filter!==null && !groups.includes(filter)) filter=null
  const controls=el('div','filters')
  function chip(value:string|null,fav:boolean,label:string) {
    const b=button(label,fav?Star:value!==null?Folder:null,()=>{
      filter=value;favorites=fav;showHosts()
    })
    b.lastChild?.replaceWith(el('span','cut',label))
    b.setAttribute('aria-pressed', String(filter===value && favorites===fav))
    controls.append(b)
  }
  chip(null,false,t('全部','All'))
  chip(null,true,t('收藏','Favorites'))
  if (groups.length>1 || groups[0]) {
    for (const group of groups) chip(group,false,group || t('未分组','Ungrouped'))
  }
  const grid=el('div','hosts')
  const matches=prefs.hosts.filter(h=>matchHost(h,query) && (!favorites || h.favorite) &&
    (filter===null || h.group===filter)).sort((a,b)=>Number(b.favorite)-Number(a.favorite))
  for (const h of matches) {
    const title=h.label || h.host
    const start=button('',null,()=>connect(h),'host-link')
    const symbol=el('span','host-icon',icon(Server,22))
    if (sessions.some(s=>s.current() && s.host.id===h.id && s.state==='live')) symbol.append(el('span','dot live'))
    start.append(symbol,el('div','lines',el('strong','cut',title),
      el('bdi','cut',h.username+'@'+endpoint(h))))
    if (h.jumpId) {
      const hop=jumpFor(h)
      start.querySelector('.lines')!.append(el('small','cut route-hint',t('经由 ','via ')+(hop?.label || hop?.host)))
    }
    const favorite=button(t('收藏','Favorite')+' '+title,Star,async()=>{
      if (await edit(p=>{const item=p.hosts.find(v=>v.id===h.id);if (item) item.favorite=!item.favorite}))
        showHosts()
    },'solo star')
    favorite.setAttribute('aria-pressed',String(h.favorite))
    const card=el('article','host-card',start,el('div','card-tools',
      el('span','cut',h.group || 'SSH'),favorite,
      button(t('编辑','Edit')+' '+title,Ellipsis,()=>hostEditor(h),'solo')))
    grid.append(card)
  }
  const pos=controlsPosition()
  listing.replaceChildren(controls,grid)
  controls.scrollLeft=pos
  if (!matches.length) {
    const empty=el('div','empty',icon(Search,32),el('h2','',t('没有匹配的主机','No matching hosts')))
    const parsed=parseTarget(query)
    if (parsed) empty.append(button(t('快速连接','Quick connect'),ArrowRight,
      ()=>quickConnect(parsed),'primary'))
    else empty.append(button(t('显示全部','Show all'),null,()=>{resetFilter();go('hosts')},'subtle'))
    listing.append(empty)
  }
}

function controlsPosition() { return listing.querySelector('.filters')?.scrollLeft ?? 0 }
function resetFilter() { favorites=false;filter=null;query='' }

function hostEditor(existing?:Host) {
  const h=existing ?? {...blank(),...parseTarget(query),group:filter || ''}
  const {body,foot,close,dialog}=sheet(existing?t('编辑主机','Edit host'):t('添加主机','Add host'),'editor')
  const label=field(t('可选，默认显示主机地址','Optional, defaults to address'),h.label)
  const addr=field('server.example.com',h.host,255)
  addr.inputMode='url'
  const port=field('22',String(h.port),5)
  port.inputMode='numeric'
  const user=field('user',h.username,128)
  const group=field(t('可选','Optional'),h.group,64)
  const jump=el('select','jump-host')
  jump.append(new Option(t('直连','Direct connection'),''))
  for (const other of prefs.hosts) {
    if (other.id!==h.id && !other.jumpId && /^[a-f0-9]{32}$/.test(other.id))
      jump.append(new Option((other.label?other.label+' · ':'')+other.username+'@'+endpoint(other),other.id))
  }
  jump.value=h.jumpId ?? ''
  const route=el('label','',t('跳板机','Jump host'),jump)
  route.hidden=jump.options.length===1
  const dependent=prefs.hosts.find(v=>v.jumpId===h.id)
  const inUse=()=>toast(t('请先为「'+(dependent?.label || dependent?.host)+'」更换跳板机。','Change the jump host on '+(dependent?.label || dependent?.host)+' first.'))
  const choices=el('datalist')
  choices.id='groups'
  for (const name of new Set(prefs.hosts.map(v=>v.group).filter(Boolean))) choices.append(new Option(name,name))
  group.setAttribute('list',choices.id)
  const help=el('p','muted',t('连接时再输入密码或私钥。','Enter your password or private key when connecting.'))
  const login=el('div','fields',help)
  if (inCloud) help.textContent=existing && account?.identities?.[h.id]?
    t('已关联同步身份。在本机核对并保存指纹后可使用。','A synced identity is available after you verify and save the host key here.'):
    t('更改会同步到其他设备。登录时可手动输入凭据。','Edits sync to other devices. Enter credentials when connecting.')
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
    if (!user.value.trim()) {
      user.focus()
      return toast(t('请填写用户名','Enter a username'))
    }
    const result:Host={id:h.id,label:label.value.trim(),host:dest.host,port:n,
      username:user.value.trim(),group:group.value.trim(),favorite:h.favorite}
    if (jump.value) result.jumpId=jump.value
    const changed=existing && !sameLogin(h,result)
    if (changed && dependent) return inUse()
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
      },changed?()=>forget(h):undefined)
      saving=false
      if (!ok) return
      const shouldOpen=open && dialog.open
      close()
      resetFilter()
      go('hosts')
      if (shouldOpen) connect(result)
    }
    if (changed) confirmAction(t('更改登录信息？','Change login details?'),
      inCloud?t('会同步到其他设备，并解除原有的身份和启动片段关联。','This change syncs to other devices and detaches any linked identity and startup snippet.'):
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
        close();resetFilter();go('hosts')
      })
  },'solo red push'))
  foot.append(button(t('保存','Save'),null,()=>void save(false),'subtle'),
    button(t('保存并连接','Save & connect'),null,()=>void save(true),'primary'))
}

function knownHosts() {
  const {body}=sheet(t('已信任的主机','Trusted hosts'))
  function render() {
    const entries=Object.entries(prefs.pins)
    body.replaceChildren(el('p','muted',entries.length?
      t('只在已核实服务器更换密钥时移除旧指纹。','Only remove an old key after verifying a server key rotation.'):
      t('尚未保存主机指纹。','No saved fingerprints.')))
    for (const [key,fp] of entries) {
      const addr=describePin(key)
      body.append(el('div','pin',el('bdi','cut',addr),
        button(t('移除指纹','Forget key')+' '+addr,Trash2,()=>{
          confirmAction(t('移除已信任的指纹？','Forget host key?'),addr+' · '+
            (inCloud?t('下次使用同步身份前需重新核对指纹。','Verify the host key again before using the synced identity.'):
            t('会一并移除此地址和端口下所有用户的本机凭据。','All saved logins for this address and port will also be removed.')),
            t('移除','Forget'),async()=>{
              if (await edit(p=>{ delete p.pins[key] },async()=>{
                for (const host of prefs.hosts) if (pinKey(host)===key && !await forget(host)) return false
                return true
              })) {render();settings()}
            })
        },'solo red'),el('code','fingerprint',fp)))
    }
  }
  render()
}

function settings() {
  const heading=el('header','title',el('h1','',t('设置','Settings')))
  const lang=el('select')
  lang.setAttribute('aria-label',t('语言','Language'))
  for (const [label,value] of [[t('跟随系统','System'),'system'],['简体中文','zh'],['English','en']])
    lang.append(new Option(label,value))
  lang.value=prefs.language
  lang.onchange=async()=>{
    if (await edit(p=>{p.language=lang.value as typeof p.language})) {
      language(prefs.language)
      go('settings')
    } else lang.value=prefs.language
  }
  const preview=el('pre','preview','~ $ ssh dev.example\n'+t('已连接','Connected')+' ▋')
  const value=el('span','',String(prefs.font))
  preview.style.fontSize=prefs.font+'px'
  const zoom=async(delta:number)=>{
    if (await edit(p=>{p.font=Math.min(28,Math.max(10,p.font+delta))})) {
      value.textContent=String(prefs.font)
      preview.style.fontSize=prefs.font+'px'
      for (const s of sessions) s.term.setFontSize(s.font=prefs.font)
    }
  }
  const pin=button(t('已信任的主机','Trusted hosts'),KeyRound,knownHosts,'pref')
  pin.append(el('span','',String(Object.keys(prefs.pins).length)),icon(ChevronRight))
  const licenses=button(t('开源许可','Open source licenses'),FileText,()=>{
    const {body}=sheet(t('开源许可','Open source licenses'))
    body.append(el('pre','licenses',notices+'\n@xterm/addon-search\n'+searchLicense+'\n'+fontNotice))
  },'pref')
  licenses.append(icon(ChevronRight))
  const layout=el('div','settings',el('section','setting-card',
    el('label','pref',icon(Languages),t('语言','Language'),lang),
    el('div','pref',icon(Monitor),t('终端字号','Font size'),el('div','stepper',
      button(t('缩小','Smaller'),Minus,()=>void zoom(-1),'solo'),value,
      button(t('放大','Larger'),Plus,()=>void zoom(1),'solo'))),preview),
    el('section','setting-card',syncButton(),pin,configAction(),licenses,el('p','privacy',icon(HardDrive),
      inCloud?t('当前使用账号资料。主机和片段的修改会同步。设备密钥和信任记录仅在本机。','Using the account library. Host and snippet changes sync. Device keys and trust stay here.'):
      t('主机、指纹、片段和偏好仅保存在本机。可在编辑主机时移除已保存的凭据。','Hosts, keys, snippets and preferences stay on this device. Edit a host to remove its saved login.'))))
  main.replaceChildren(heading,layout)
}

function back() {
  const dialogs=document.querySelectorAll<HTMLDialogElement>('dialog[open]')
  if (dialogs.length) { dialogs[dialogs.length-1].close();return true }
  if (page==='terminal' && active?.term.closeSearch()) return true
  if (page==='terminal') {go('sessions');return true}
  if (page!=='hosts' || query || favorites || filter!==null) {resetFilter();go('hosts');return true}
  return false
}

window.termferryBack=back
window.addEventListener('keydown',e=>{
  if (e.isComposing || document.querySelector('dialog[open]')) return
  if (page==='terminal') return // let the remote shell own Esc and Ctrl shortcuts
  if (e.key==='Escape') back()
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase()==='k') {
    e.preventDefault()
    go('hosts')
    search.focus()
  }
})

language('system')
load().then(()=>{
  let cloud=inCloud
  initSync(changed=>{
    if (changed) {
      const switched=cloud!==inCloud
      cloud=inCloud
      if (switched) resetFilter()
      if (page==='hosts' && !switched && listing.isConnected===!!prefs.hosts.length) refresh()
      else if (page==='terminal' || page==='sessions') refresh()
      else if (page!=='keys' || switched) go(page)
    }
    syncChanged()
  },()=>!sessions.length && !document.querySelector('dialog[open]:not(.sync-sheet)'))
  go('hosts')
}).catch(()=>{
  root.replaceChildren(el('div','empty',icon(CircleAlert,36),el('h2','',t('无法读取本机资料','Local data unavailable')),
    el('p','muted',t('已保留原始数据，请重新打开应用。','Your data is unchanged. Reopen the app.'))))
})
