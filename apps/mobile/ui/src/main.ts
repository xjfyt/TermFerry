import {
  ArrowRight, ArrowRightLeft, Globe, KeyRound,
  Server, Settings,
  Braces, CircleAlert,
} from 'lucide'
import { editHost } from './host-editor'
import { identityPage, refreshIdentities } from './identities'
import { SettingsPage } from './settings'
import { refreshSessionTabs, sessionTabs } from './session-tabs'
import { bindTerminalTheme, type DesktopTheme } from './terminal-options'
import { leaveEditor } from './host-panel'
import { ToolDirectory } from './tool-directory'
import { initFilePanel } from './files'
import { HostDirectory } from './hosts'
import { describePin } from './routes'
import { snippetPage } from './snippets'
import { identifier } from './bridge'
import { type Host, endpoint, parseTarget, pinKey } from './model'
import { account, hostMetadata, inCloud, initSync, prefs, load } from './store'
import { showReadOnly, syncChanged } from './sync'
import { active, choose, connect, initSessions, openSessionTool, sessions, terminalTools, type HostTool, workspace } from './sessions'
import { button, el, icon, language, sheet, t, toast } from './ui'
import { enterPage, stopPage } from './motion'
import './style.css'
import './motion.css'

type Page=HostTool|'hosts'|'terminal'|'snippets'|'keys'|'settings'
let page:Page='hosts'
const library=new HostDirectory(hostEditor,quickConnect)
const tools=new ToolDirectory()
const preferences=new SettingsPage(refresh,()=>go('keys'))
const root=document.getElementById('app')!
const nav=el('nav','nav')
const main=el('main','main')
const header=el('header','term-head',sessionTabs(()=>{if (page!=='hosts') go('hosts')},()=>{
  if (page==='hosts') return library.focus()
  go('hosts')
  if (matchMedia('(pointer:fine)').matches) library.focus()
},()=>{
  if (active?.state==='live' && !filePanel) openSessionTool(active,'files')
  else go('files')
}),terminalTools)
root.append(header,nav,main,workspace)
let filePanel=false
initFilePanel(root,header,visible=>{
  filePanel=visible
  for (const node of [main,workspace,nav]) node.inert=visible
  root.toggleAttribute('data-file-panel',visible)
  refreshSessionTabs(page!=='terminal' && page!=='files' && !visible,visible || page==='files')
})
initSessions(refresh,go)

function go(next:Page) {
  const changed=page!==next
  if (changed) stopPage()
  if (page==='hosts' && next!=='hosts') library.leave()
  if (next!=='terminal' && active) choose()
  if (next==='terminal' && page!=='terminal') main.replaceChildren()
  page=next
  root.dataset.page=page
  main.hidden=page==='terminal'
  if (page==='hosts') library.mount(main)
  if (page==='files' || page==='forwards' || page==='browser') tools.mount(main,page,()=>go('hosts'))
  if (page==='snippets') snippetPage(main)
  if (page==='keys') identityPage(main)
  if (page==='settings') preferences.mount(main)
  main.scrollTop=0
  refresh()
  if (page==='hosts') library.restorePosition()
  if (changed && !main.hidden) enterPage(main,page==='hosts')
}

let theme:DesktopTheme|undefined
let unbindTheme=bindTerminalTheme(document.documentElement)
let navigation:ReturnType<typeof mountNavigation>|undefined
let navLanguage=''

function mountNavigation() {
  const tabs={
    hosts:button(t('主机','Hosts'),Server,()=>{library.reset();go('hosts')}),
    keys:button(t('密钥','Keys'),KeyRound,()=>go('keys'),'nav-keys'),
    forwards:button(t('端口转发','Port forwarding'),ArrowRightLeft,()=>go('forwards'),'nav-forwards'),
    browser:button(t('浏览器','Browser'),Globe,()=>go('browser'),'nav-browser'),
    snippets:button(t('片段','Snippets'),Braces,()=>go('snippets'),'nav-snippets'),
    settings:button(t('设置','Settings'),Settings,()=>go('settings')),
  }
  for (const [b,short] of [[tabs.forwards,t('转发','Ports')],[tabs.snippets,t('片段','Snips')]] as const) {
    const title=b.lastChild!.textContent!
    b.setAttribute('aria-label',title)
    b.lastChild!.replaceWith(el('span','nav-long',title),el('span','nav-short',short))
  }
  navLanguage=document.documentElement.lang
  nav.replaceChildren(...Object.values(tabs))
  return tabs
}

function refresh() {
  if (theme!==active?.theme) {
    theme=active?.theme
    unbindTheme()
    unbindTheme=bindTerminalTheme(document.documentElement,theme)
  }
  // Keep the navigation's focus and scroll position through sync and SSH updates.
  if (!navigation || navLanguage!==document.documentElement.lang) navigation=mountNavigation()
  const next=page==='terminal' || page==='files'?null:navigation[page]
  const previous=nav.querySelector('button[aria-current]')
  if (previous!==next) {
    previous?.removeAttribute('aria-current')
    next?.setAttribute('aria-current','page')
  }
  if (page==='hosts') library.render()
  if (page==='files' || page==='forwards' || page==='browser') tools.render()
  refreshSessionTabs(page!=='terminal' && page!=='files' && !filePanel,page==='files' || filePanel)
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

function hostEditor(existing?:Host,initialGroup='',groupId?:string) {
  if (existing && library.editing===existing.id) return
  leaveEditor(()=>{
    if (page!=='hosts') return
    // Updating recent sessions can replace the profile without rebuilding
    // the directory. Never use an old card's object as an editing baseline.
    const h=existing?prefs.hosts.find(row=>row.id===existing.id):
      {...blank(),...parseTarget(library.query),group:initialGroup}
    if (!h) return toast(t('主机已不存在。','This host no longer exists.'))
    const originalGroup=hostMetadata(h).groupId
    library.setEditor(h.id)
    editHost(h,!!existing,groupId,(actual,open)=>{
      if (!existing || !actual || actual.group!==h.group || hostMetadata(actual).groupId!==originalGroup) {
        library.reset(actual)
        go('hosts')
      }
      if (actual && open) connect(actual)
    },()=>library.setEditor())
  })
}

function back() {
  const dialogs=document.querySelectorAll<HTMLDialogElement>('dialog[open]')
  if (dialogs.length) {
    const top=dialogs[dialogs.length-1]
    if (top.matches('.editor')) leaveEditor()
    else if (!top.matches('.host-batch[aria-busy=true]')) top.close()
    return true
  }
  if (page==='settings' && preferences.back()) return true
  if (page==='terminal' && active?.term.closeSearch()) return true
  if (page!=='hosts') {go('hosts');return true}
  return library.back()
}

window.termferryBack=back
window.addEventListener('keydown',e=>{
  if (e.isComposing || e.keyCode===229 || e.defaultPrevented) return
  if (document.querySelector('dialog[open]')) {
    if (e.key==='Escape' && !document.querySelector('dialog[open]:not(.editor)') && back()) e.preventDefault()
    return
  }
  if (page==='terminal') return // let the remote shell own Esc and Ctrl shortcuts
  if (e.key==='Escape' && back()) e.preventDefault()
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase()==='k') {
    e.preventDefault()
    if (page!=='hosts') go('hosts')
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
      const selecting=switched && page==='hosts' && library.selecting
      if (switched) library.reset()
      if (page==='hosts' && !switched) refresh()
      else if (page==='terminal' || (!switched && (page==='forwards' || page==='browser' || page==='files'))) refresh()
      else if (page==='keys' && !switched) refreshIdentities()
      else go(page)
      if (selecting) library.reselect()
    }
    syncChanged()
    if (page==='settings') preferences.statusChanged()
  },()=>!sessions.length && !document.querySelector('dialog[open]:not(.sync-sheet)'))
  go('hosts')
}).catch(()=>{
  root.replaceChildren(el('div','empty',icon(CircleAlert,36),el('h2','',t('无法读取本机资料','Local data unavailable')),
    el('p','muted',t('已保留原始数据，请重新打开应用。','Your data is unchanged. Reopen the app.'))))
})
