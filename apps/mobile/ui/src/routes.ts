import { type Host, endpoint, splitPin } from './model'
import { prefs } from './store'
import { button, el, sheet, t } from './ui'

export function jumpFor(host:Host) {
  return prefs.hosts.find(h=>h.id===host.jumpId && !h.jumpId)
}

export function describePin(key:string) {
  const {jumpId,addr}=splitPin(key)
  const jump=jumpId && prefs.hosts.find(h=>h.id===jumpId)
  return jump ? viaLabel(addr,jump) : addr
}

export function viaLabel(destination:string,jump:Host) {
  return destination+t(' · 经由 ',' via ')+(jump.label || jump.host)+' ('+address(jump)+')'
}

const address=(h:Host)=>(h.username?h.username+'@':'')+endpoint(h)

export function promptJump(host:Host,jump:Host,run:()=>void) {
  const {body,foot,close}=sheet(t('先连接跳板机','Connect jump host first'),'jump-prompt')
  body.append(el('p','muted',t('先登录跳板机，再单独核验并登录目标。将打开两个会话。',
    'Sign in to the jump host first, then verify and sign in to the target separately. This opens two sessions.')),
    el('bdi','endpoint',address(jump)),
    el('bdi','endpoint','→ '+address(host)))
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),
    button(t('连接跳板机','Connect jump host'),null,()=>{close();run()},'primary'))
}
