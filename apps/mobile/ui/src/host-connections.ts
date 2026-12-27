import { FolderOpen, SquareTerminal } from 'lucide'
import { sameLogin } from './credentials'
import { type Host, endpoint, pinKey } from './model'
import { jumpFor, viaLabel } from './routes'
import { batchSlots, connect, sessions } from './sessions'
import { account, inCloud, prefs, trustedKey } from './store'
import { button, el, sheet, t, toast } from './ui'
import './host-connections.css'

// Each successful session writes its own resume record and can advance the
// account generation. Compare the actual login data instead of that counter.
function plan(host:Host) {
  const jump=jumpFor(host)
  const destination=(host.username?host.username+'@':'')+endpoint(host)
  const route=jump?[host,jump]:[host]
  const cloud=inCloud
  const identity=()=>cloud?JSON.stringify([account?.server,account?.deviceId,
    ...route.map(h=>[account?.hostMeta?.[h.id]?.identityId,account?.identities?.[h.id]])]):''
  const binding=identity()
  const current=()=>cloud===inCloud && binding===identity() && (!host.jumpId || !!jump) &&
    route.every(h=>prefs.hosts.some(row=>sameLogin(h,row) && row.label===h.label))
  const keys=route.map(h=>trustedKey(pinKey(h)))
  return {
    host,
    address:jump?viaLabel(destination,jump):destination,
    current,
    // Recheck pins before each new login. During the login itself, the
    // user can explicitly trust a previously unknown key in the normal UI.
    fresh:()=>current() && route.every((h,i)=>trustedKey(pinKey(h))===keys[i]),
  }
}

export function connectHosts(hosts:Host[],files:boolean,done:()=>void) {
  if (!hosts.length || new Set(hosts.map(h=>h.id)).size!==hosts.length) return
  // Open a selected jump host before its dependents so the usual pin and
  // username checks can reuse that transport without another jump prompt.
  const queue=hosts.slice().sort((a,b)=>Number(!!a.jumpId)-Number(!!b.jumpId)).map(plan)
  const {dialog,body,foot,close}=sheet(files?t('批量打开 SFTP','Open SFTP tabs'):t('批量连接','Connect to hosts'),'batch-connections')
  const count=queue.length
  const slots=batchSlots(hosts)
  const room=8-sessions.length
  const note=el('p','muted',t(
    '将按顺序连接 '+count+' 台主机，每台一个标签。取消登录、连接失败、切换页面或进入后台将停止后续连接。',
    'Connect to '+count+' hosts in order, one tab per host. Cancelling, a failed login, switching pages or leaving the app stops the remaining connections.'))
  const list=el('ol','connection-plan')
  for (const item of queue) list.append(el('li','',
    el('strong','',item.host.label || item.host.host),el('bdi','',item.address)))
  const error=el('p','red')
  error.role='alert'
  body.append(note)
  if (hosts.some(h=>h.jumpId)) body.append(el('p','muted',
    t('登录跳板机可能需要额外的标签。','Signing in to jump hosts may require additional tabs.')))
  if (files) body.append(el('p','muted',t('切到对应标签时会打开 SFTP。','Switch to each tab to open SFTP.')))
  body.append(error,list)
  const begin=(i:number)=>{
    const item=queue[i]
    if (!item) return
    if (!item.fresh()) return toast(t('资料已变化，已停止批量连接。','Connection details changed. Batch stopped.'))
    connect(item.host,undefined,files?'files':undefined,false,{
      progress:(i+1)+' / '+count,
      current:item.current,
      next:()=>begin(i+1),
    })
  }
  const start=button(files?t('打开 SFTP','Open SFTP'):t('连接','Connect'),files?FolderOpen:SquareTerminal,()=>{
    if (!dialog.open || start.disabled || document.hidden) return
    if (batchSlots(hosts)+sessions.length>8 || !queue.every(q=>q.fresh())) {
      start.disabled=true
      error.textContent=t('主机或会话已变化，请重新选择。','Hosts or sessions changed. Select the hosts again.')
      return
    }
    close()
    done()
    begin(0)
  },'primary batch-start')
  if (slots>room) {
    error.textContent=t('需要 '+slots+' 个新标签，仅剩 '+room+' 个空位。请减少选择或关闭其他会话。',
      'Needs '+slots+' new tabs but only '+room+' available. Select fewer hosts or close other sessions.')
    start.disabled=true
  }
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),start)
}
