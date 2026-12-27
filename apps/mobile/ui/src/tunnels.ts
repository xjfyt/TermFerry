import { ArrowRight, CircleStop, Copy, Globe, Plus } from 'lucide'
import { identifier, request } from './bridge'
import { endpoint, parseTarget } from './model'
import { button, el, field, icon, sheet, t, toast } from './ui'
import './tunnels.css'

export type TunnelEvent={id:string;rule:string} & (
  | {type:'forwarded';port:number}
  | {type:'unforwarded'}
  | {type:'forwardError';reason:string}
)

type Kind='local'|'remote'|'dynamic'
interface ActiveRule {
  rule:string
  kind:Kind
  host:string
  port:number
  localPort:number
}

interface Rule extends ActiveRule {
  ready:boolean
  closing:boolean
}

function failure(reason:string) {
  switch (reason) {
    case 'limit':return t('每个会话最多 8 条转发。','A session can have up to 8 forwards.')
    case 'bind':return t('本机端口不可用，请换一个或留空。','Local port unavailable. Try another or leave it blank.')
    case 'remote':return t('远程转发被拒绝，请检查 SSH 权限或更换端口。','Remote forwarding refused. Check SSH permissions or try another port.')
    case 'stop':return t('无法确认远程端口已关闭。请断开 SSH 并检查服务器上的监听端口。','Could not confirm the remote port closed. Disconnect SSH and check the listener on the server.')
    case 'invalid':return t('请检查地址和端口。','Check the address and ports.')
    default:return t('无法更新转发，请检查会话后重试。','Could not update the forward. Check the session and try again.')
  }
}

function kindLabel(kind:Kind) {
  return kind==='local'?t('本地','Local'):kind==='remote'?t('远程','Remote'):'SOCKS5'
}

function guidance(kind:Kind) {
  if (kind==='remote') return t(
    '从服务器转发到本机可访问的目标。请求仅监听服务器回环地址，服务器策略可能对外开放该端口。请先确认访问范围。',
    'The server forwards to a destination reachable from this device. SSH requests loopback only, but server policy may expose the port publicly. Verify access first.')
  if (kind==='dynamic') return t(
    '在本机提供无认证的 SOCKS5 代理。其他本机应用也能通过此 SSH 会话访问远端网络。',
    'Run a SOCKS5 proxy without authentication. Other apps on this device can use this SSH connection to reach the remote network.')
  return t(
    '从本机转发到 SSH 主机可访问的目标。仅监听本机回环地址，其他本机应用也可访问该端口。',
    'Forward to a destination reachable from the SSH host. Other apps on this device can access the loopback port.')
}

function copyAddress(code:HTMLElement) {
  const range=document.createRange()
  range.selectNodeContents(code)
  const selection=window.getSelection()
  selection?.removeAllRanges()
  selection?.addRange(range)
  try {
    if (selection && document.execCommand('copy')) {
      selection.removeAllRanges()
      return toast(t('已复制监听地址','Listening address copied'))
    }
  } catch { /* Native selection still allows manual copy. */ }
  toast(t('请长按地址复制','Touch and hold the address to copy it'))
}

export class Tunnels {
  private rules=new Map<string,Rule>()
  private dialog?:HTMLDialogElement
  private render?:()=>void
  private error=''

  constructor(private readonly id:string,private readonly browse?:(host:string,port:number)=>void) {}
  get count() { return this.rules.size }
  get activeRules():readonly ActiveRule[] {
    return [...this.rules.values()].filter(r=>r.ready && !r.closing)
      .map(({rule,kind,host,port,localPort})=>({rule,kind,host,port,localPort}))
  }

  private start(kind:Kind,localPort:number,host:string,port:number) {
    const rule=identifier()
    const item:Rule={rule,kind,localPort,host,port,ready:false,closing:false}
    this.rules.set(rule,item)
    this.error=''
    this.render?.()
    const payload={id:this.id,rule,kind,localPort}
    void request('forward',kind==='dynamic'?payload:{...payload,host,port}).catch(error=>{
      if (this.rules.get(rule)===item && !item.ready)
        this.handle({...payload,type:'forwardError',reason:error.message})
    })
  }

  private stop(item:Rule) {
    if (item.closing || this.rules.get(item.rule)!==item) return
    item.closing=true
    this.error=''
    this.render?.()
    void request('unforward',{id:this.id,rule:item.rule}).catch(error=>{
      if (this.rules.get(item.rule)!==item) return
      // A rejected request never reached the worker. The allocation may have
      // completed while the native bridge was dispatching this request.
      item.closing=false
      this.error=error.message
      this.render?.()
    })
  }

  handle(frame:TunnelEvent) {
    const item=this.rules.get(frame.rule)
    if (!item || frame.id!==this.id) return
    if (frame.type==='forwarded' && !item.ready) {
      item.localPort=frame.port
      item.ready=true
    } else if (frame.type==='unforwarded' && item.closing) {
      this.rules.delete(frame.rule)
    } else if (frame.type==='forwardError' && (!item.ready || item.closing)) {
      this.rules.delete(frame.rule)
      this.error=frame.reason
      if (frame.reason==='stop' && !this.dialog?.open) toast(failure(frame.reason))
    } else return
    this.render?.()
  }

  private row(item:Rule,dialog:HTMLDialogElement) {
    const {kind,ready,closing}=item
    const addr='127.0.0.1:'+(item.localPort || '…')
    const state=closing?t('正在停止','Stopping'):ready?addr:t('正在启动','Starting')
    const code=el('code','',state)
    const line=el('div','tunnel-endpoints',el('small','',kindLabel(kind)),code)
    if (kind!=='dynamic') line.append(el('span','row',icon(ArrowRight,16),el('bdi','',endpoint(item))))
    const stop=button((ready?t('停止转发','Stop forwarding'):t('取消转发','Cancel forward'))+' '+addr,
      CircleStop,()=>this.stop(item),'solo red stop-tunnel')
    stop.disabled=closing
    const row=el('div','tunnel-rule',line)
    row.dataset.kind=kind
    if (ready && !closing) {
      row.append(button(t('复制监听地址','Copy listening address'),Copy,()=>copyAddress(code),'solo copy-tunnel'))
      if (kind==='local' && this.browse) row.append(button(t('在浏览器中打开','Open in browser'),Globe,()=>{
        if (!dialog.open || item.closing || this.rules.get(item.rule)!==item) return
        dialog.close()
        this.browse?.(item.host,item.port)
      },'solo browse-tunnel'))
    }
    row.append(stop)
    return row
  }

  open(title:string) {
    if (this.dialog?.open) return
    const {dialog,body,foot}=sheet(t('端口转发','Port forwarding')+' · '+title,'tunnels')
    this.dialog=dialog
    dialog.addEventListener('close',()=>{
      if (this.dialog===dialog) {
        this.dialog=undefined
        this.render=undefined
      }
    })
    const list=el('div','tunnel-list')
    list.setAttribute('aria-live','polite')
    const host=field('db.example','',255)
    host.inputMode='url'
    host.className='tunnel-host'
    const port=field('443','',5)
    const local=field(t('自动分配','Automatic'),'',5)
    port.inputMode=local.inputMode='numeric'
    port.className='tunnel-port'
    local.className='tunnel-local'
    const targetFields=el('div','address',el('label','',t('目标主机','Destination host'),host),el('label','',t('端口','Port'),port))
    const listenLabel=el('span')
    const form=el('form','fields',el('label','',listenLabel,local),targetFields)
    const modes=el('div','segmented tunnel-modes')
    const help=el('p','muted')
    const error=el('p','red tunnel-error')
    let kind:Kind='local'
    const drafts=new Map<Kind,string[]>()
    const select=(next:Kind)=>{
      if (next!==kind) {
        drafts.set(kind,[host.value,port.value,local.value])
        const values=drafts.get(next) ?? ['','','']
        host.value=values[0]
        port.value=values[1]
        local.value=values[2]
        kind=next
        this.error=''
        this.render?.()
      }
      for (const b of modes.children) b.setAttribute('aria-pressed',String((b as HTMLElement).dataset.kind===kind))
      help.textContent=guidance(kind)
      targetFields.hidden=kind==='dynamic'
      listenLabel.textContent=kind==='remote'?t('远程端口 · 127.0.0.1','Remote port · 127.0.0.1'):t('本机端口 · 127.0.0.1','Local port · 127.0.0.1')
    }
    for (const value of ['local','remote','dynamic'] as const) {
      const tab=button(kindLabel(value),null,()=>select(value))
      tab.dataset.kind=value
      modes.append(tab)
    }
    select(kind)
    error.role='alert'
    const start=button(t('开始转发','Start forwarding'),Plus,()=>form.requestSubmit(),'primary start-tunnel')
    const implicit=el('button')
    implicit.type='submit'
    implicit.hidden=true
    form.append(implicit)
    form.onsubmit=e=>{
      e.preventDefault()
      if (start.disabled || !dialog.open) return
      const invalid=(input:HTMLInputElement)=>{
        input.focus()
        error.hidden=false
        error.textContent=input===host?t('请输入主机名或 IP 地址。','Enter a hostname or IP address.'):
          t('端口范围为 1 至 65535。','Enter a port from 1 to 65535.')
      }
      if (local.value && (!/^\d{1,5}$/.test(local.value) || +local.value>65535)) return invalid(local)
      if (kind==='dynamic') this.start(kind,+local.value,'',0)
      else {
        const raw=host.value.trim()
        const target=parseTarget(raw)
        if (!target || target.username || (!target.host.includes(':') && raw.includes(':')) ||
            (raw.startsWith('[') && !raw.endsWith(']'))) return invalid(host)
        if (!/^\d{1,5}$/.test(port.value) || +port.value<1 || +port.value>65535) return invalid(port)
        this.start(kind,+local.value,target.host,+port.value)
      }
      body.scrollTop=0
    }
    this.render=()=>{
      list.replaceChildren(...[...this.rules.values()].map(item=>this.row(item,dialog)))
      list.hidden=!this.rules.size
      const limit=this.rules.size>=8
      start.disabled=limit || [...this.rules.values()].some(item=>!item.ready && !item.closing)
      error.hidden=!this.error && !limit
      error.textContent=error.hidden?'':failure(this.error || 'limit')
    }
    body.append(list,modes,help,form,el('small','muted',t('关闭面板后继续转发，断开 SSH 后停止。','Forwards stay active until stopped or SSH disconnects.')))
    foot.append(error,start)
    this.render()
  }

  close() {
    this.dialog?.close()
    this.rules.clear()
    this.error=''
  }
}
