import { House, Layers, Plus, SquareTerminal, X } from 'lucide'
import { endpoint } from './model'
import { active, choose, connect, sessions, type Session } from './sessions'
import { edit, prefs } from './store'
import { button, el, icon, sheet, t } from './ui'
import './session-tabs.css'

const tabs=el('div','tf-tabs')
let strip=el('div','tf-tabs-strip')
let openHosts:()=>void
let newSession:()=>void
let renderPicker:(()=>void)|undefined
let stamp=''
let lastActive:string|undefined

function status(s:Session) {
  return s.questions.waiting?t('等待认证','Awaiting sign-in'):
    s.state==='live'?t('已连接','Connected'):s.state==='opening'?t('正在连接','Connecting'):t('已断开','Disconnected')
}

function marker(s:Session) {
  const point=el('span','tab-marker'+(s===active?' dot '+s.state:''))
  point.dataset.state=s.questions.waiting?'waiting':s.state
  return point
}

function select(s:Session) {
  if (!sessions.includes(s)) return
  const typing=document.activeElement?.classList.contains('xterm-helper-textarea')
  if (s!==active) choose(s)
  else s.continueLogin()
  if (typing && s.state==='live' && !document.querySelector('dialog[open]')) s.term.focus()
  requestAnimationFrame(reveal)
}

function resumeIds() {
  return prefs.resume.filter(id=>prefs.hosts.some(h=>h.id===id) &&
    !sessions.some(s=>s.host.id===id && s.current()))
}

function picker() {
  const {body,foot,dialog,close}=sheet(t('全部会话','All sessions'),'tf-session-picker')
  const render=()=>{
    if (!dialog.open) return
    body.replaceChildren()
    for (const s of sessions) {
      const line=button('',null,()=>{close();select(s)},'tab-destination')
      if (s===active) line.setAttribute('aria-current','true')
      const state=status(s)+(s.tunnels.count?t(' · 转发 ',' · Forwards ')+s.tunnels.count:'')
      const name=s.title
      line.append(marker(s),el('span','lines',el('bdi','cut',name),el('bdi','cut',s.destination),
        el('small','cut',state)))
      body.append(el('div','session-item',line,button(t('关闭 ','Close ')+name,X,()=>s.close(),'solo')))
    }
    const resume=resumeIds()
    if (resume.length) body.append(el('h2','resume-title',t('上次打开','Previously open')))
    for (const id of resume) {
      const h=prefs.hosts.find(h=>h.id===id)!
      const retry=button('',null,()=>{close();connect(h)},'session-link resume-link')
      retry.append(icon(SquareTerminal),el('span','lines',el('strong','cut',h.label || h.host),
        el('small','cut',(h.username?h.username+'@':'')+endpoint(h)),el('small','',t('重新登录','Sign in again'))))
      body.append(el('div','session-item',retry,button(t('从列表移除 ','Dismiss ')+(h.label || h.host),X,async()=>{
        if (await edit(p=>{p.resume=p.resume.filter(v=>v!==id)})) {
          updateCount()
          render()
        }
      },'solo dismiss-resume')))
    }
    if (!sessions.length && !resume.length) body.append(el('p','muted',t('还没有会话，选择一台主机即可新建标签。',
      'No open sessions. Choose a host to open a tab.')))
  }
  renderPicker=render
  dialog.addEventListener('close',()=>{
    if (renderPicker===render) renderPicker=undefined
  })
  render()
  foot.append(button(t('新建会话','New session'),Plus,()=>{close();newSession()},'primary'))
}

// Scroll the strip only. scrollIntoView can also pan the WebView over the IME.
function reveal() {
  const current=strip.querySelector<HTMLElement>('.current,.recent')
  if (!current || !strip.clientWidth) return
  const edge=strip.getBoundingClientRect()
  const item=current.getBoundingClientRect()
  if (item.left<edge.left) strip.scrollLeft+=item.left-edge.left
  else if (item.right>edge.right) strip.scrollLeft+=item.right-edge.right
}
const resize=new ResizeObserver(reveal)
resize.observe(strip)

const home=button('',House,()=>openHosts(),'tab-home')
const add=button('',Plus,()=>newSession(),'solo tab-new')
const overview=button('',Layers,picker,'tab-picker')

function updateCount() {
  const open=sessions.length
  const recent=open?0:resumeIds().length
  const label=recent?t('上次打开','Previously open'):t('全部会话','All sessions')
  overview.title=label
  overview.setAttribute('aria-label',label+' '+(open || recent))
  overview.replaceChildren(icon(Layers,18),el('span','',label),
    el('small',recent?'tab-count recover-count':'tab-count',String(open || recent)))
}

// Match the desktop shortcuts without stealing unmodified Ctrl sequences
// (especially Ctrl+W) from the remote shell or interrupting composition.
function shortcut(e:KeyboardEvent) {
  if (e.isComposing || e.keyCode===229 || e.altKey || e.defaultPrevented ||
      !(e.metaKey || (e.ctrlKey && e.shiftKey)) || document.querySelector('dialog[open]')) return
  const key=e.key.toLowerCase()
  const digit=/^Digit[1-9]$/.test(e.code)?Number(e.code.slice(-1)):Number(key)
  let run:(()=>void)|undefined
  if (key==='j') run=picker
  else if (key==='t') run=newSession
  else if (key==='w' && active) run=()=>active?.close()
  else if (digit===1) run=openHosts
  else if (digit>=2 && digit<=9) {
    const session=sessions[digit-2]
    if (session) run=()=>select(session)
  }
  if (!run) return
  e.preventDefault()
  e.stopPropagation()
  if (!e.repeat) run()
}

export function sessionTabs(hosts:()=>void,create:()=>void) {
  openHosts=hosts
  newSession=create
  strip.role='group'
  overview.setAttribute('aria-haspopup','dialog')
  tabs.append(home,strip,add,overview)
  window.addEventListener('keydown',shortcut,true)
  return tabs
}

export function refreshSessionTabs(onHosts:boolean) {
  home.replaceChildren(icon(House,18),el('span','',t('主页','Home')))
  home.title=t('主页','Home')
  home.setAttribute('aria-label',home.title)
  if (onHosts) home.setAttribute('aria-current','page')
  else home.removeAttribute('aria-current')
  add.title=t('新建会话','New session')
  add.setAttribute('aria-label',add.title)
  if (sessions.length) add.replaceChildren(icon(Plus))
  else add.replaceChildren(icon(Plus,18),el('span','',add.title))
  updateCount()
  renderPicker?.()
  const next=JSON.stringify([active?.id,document.documentElement.lang,sessions.map(s=>[s.id,s.state,s.questions.waiting])])
  if (stamp===next) return
  stamp=next
  // A WebView can keep applying the previous horizontal fling to the same
  // scroll container after the user selects a different tab. Transfer the
  // offset, but start a fresh scroll context on workspace changes.
  const offset=strip.scrollLeft
  const switching=active?active.id!==lastActive || !strip.querySelector('.current'):!!strip.querySelector('.current')
  if (switching) {
    resize.unobserve(strip)
    const previous=strip
    strip=el('div','tf-tabs-strip')
    strip.role='group'
    previous.replaceWith(strip)
    resize.observe(strip)
  }
  if (active || !sessions.length) lastActive=active?.id
  strip.classList.toggle('many',sessions.length>1)
  strip.setAttribute('aria-label',t('终端会话','Terminal sessions'))
  strip.replaceChildren()
  for (const s of sessions) {
    const selected=s===active
    const item=el('div','tab-item'+(selected?' current':''))
    if (!selected && s.id===lastActive) item.classList.add('recent')
    const action=button('',null,()=>selected?picker():select(s),'tab-activate')
    action.onmousedown=e=>{
      if (document.activeElement?.classList.contains('xterm-helper-textarea')) e.preventDefault()
    }
    const name=s.title
    action.title=name+' · '+s.destination+' · '+status(s)
    action.setAttribute('aria-label',action.title)
    action.append(marker(s),el('bdi','cut',name))
    if (selected) {
      action.setAttribute('aria-current','page')
      action.setAttribute('aria-haspopup','dialog')
    }
    item.append(action,button(t('关闭 ','Close ')+name,X,()=>s.close(),'solo tab-close'+(selected?' red':'')))
    strip.append(item)
  }
  strip.scrollLeft=offset
  if (switching || active) reveal()
}
