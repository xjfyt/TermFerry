import { ChevronDown, Plus, X } from 'lucide'
import { active, choose, sessions, type Session } from './sessions'
import { button, el, icon, sheet, t } from './ui'
import './session-tabs.css'

const tabs=el('div','tf-tabs')
const strip=el('div','tf-tabs-strip')
let openHosts:()=>void
let renderPicker:(()=>void)|undefined
let stamp=''

function titleFor(s:Session,items=sessions) {
  const same=items.filter(peer=>peer.title===s.title)
  return same.length>1?(same.indexOf(s)+1)+' · '+s.title:s.title
}

function status(s:Session) {
  return s.questions.waiting?t('等待认证','Awaiting sign-in'):
    s.state==='live'?t('已连接','Connected'):s.state==='opening'?t('正在连接','Connecting'):t('已断开','Disconnected')
}

function marker(s:Session) {
  const point=el('span','tab-marker')
  point.dataset.state=s.questions.waiting?'waiting':s.state
  return point
}

function select(s:Session) {
  if (sessions.includes(s) && active!==s) choose(s)
}

function picker() {
  const {body,foot,dialog,close}=sheet(t('切换会话','Switch session'),'tf-session-picker')
  const render=()=>{
    if (!dialog.open) return
    body.replaceChildren()
    for (const s of sessions) {
      const line=button('',null,()=>{close();select(s)},'tab-destination')
      if (s===active) line.setAttribute('aria-current','true')
      line.append(marker(s),el('span','lines',el('bdi','cut',titleFor(s)),el('bdi','cut',s.destination)),
        el('small','',status(s)))
      body.append(line)
    }
  }
  renderPicker=render
  dialog.addEventListener('close',()=>{if (renderPicker===render) renderPicker=undefined})
  render()
  foot.append(button(t('新建会话','New session'),Plus,()=>{close();openHosts()},'primary'))
}

// Scroll only the session strip. scrollIntoView can also move the WebView
// vertically when focus changes while the soft keyboard is visible.
function reveal() {
  const current=strip.querySelector<HTMLElement>('.tab-item.current')
  if (!current || !strip.clientWidth) return
  const edge=strip.getBoundingClientRect()
  const item=current.getBoundingClientRect()
  if (item.left<edge.left) strip.scrollLeft+=item.left-edge.left
  else if (item.right>edge.right) strip.scrollLeft+=item.right-edge.right
}
new ResizeObserver(reveal).observe(strip)

function draw(current:Session) {
  // A new session mounts the toolbar before its terminal has measured the
  // viewport. Subsequent refreshes should not reset a user's scroll position.
  const items=sessions.includes(current)?sessions:[...sessions,current]
  const next=JSON.stringify([current.id,document.documentElement.lang,items.map(s=>[s.id,s.state,s.questions.waiting])])
  if (stamp===next) return
  stamp=next
  strip.replaceChildren()
  tabs.classList.toggle('single',items.length===1)
  strip.setAttribute('aria-label',t('终端会话','Terminal sessions'))
  for (const s of items) {
    const selected=s===current
    const item=el('div','tab-item'+(selected?' current':''))
    const action=button('',null,()=>selected?picker():select(s),'tab-activate')
    const name=titleFor(s,items)
    const title=name+' · '+s.destination+' · '+status(s)
    action.title=title
    action.setAttribute('aria-label',selected?t('切换会话，','Switch session, ')+title:title)
    action.append(selected?el('span','dot '+s.state):marker(s),el('bdi','cut',name))
    if (selected) {
      action.setAttribute('aria-current','true')
      action.setAttribute('aria-haspopup','dialog')
      if (items.length>1) action.append(el('small','tab-count',String(items.length)))
      action.append(icon(ChevronDown,14))
    }
    item.append(action)
    if (!selected) item.append(button(t('关闭 ','Close ')+name,X,()=>s.close(),'solo tab-close'))
    strip.append(item)
  }
  requestAnimationFrame(reveal)
}

export function sessionTabs(current:Session,goHosts:()=>void) {
  openHosts=goHosts
  strip.role='group'
  draw(current)
  const add=button(t('新建会话','New session'),Plus,openHosts,'solo tab-new')
  const address=el('bdi','tab-address cut',current.destination)
  tabs.replaceChildren(strip,add,address)
  return tabs
}

export function refreshSessionTabs() {
  if (!active) {
    if (stamp) {
      // Hidden DOM must not retain a disposed session or previous account.
      stamp=''
      strip.replaceChildren()
      tabs.replaceChildren()
    }
    return
  }
  draw(active)
  renderPicker?.()
}
