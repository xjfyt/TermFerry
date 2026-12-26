import { ArrowRight, CircleStop, Plus } from 'lucide'
import { identifier, request } from './bridge'
import { endpoint, parseTarget } from './model'
import { button, el, field, icon, sheet, t } from './ui'
import './tunnels.css'

export type TunnelEvent={id:string;rule:string} & (
  | {type:'forwarded';port:number}
  | {type:'unforwarded'}
  | {type:'forwardError';reason:string}
)

interface Rule {
  host:string
  port:number
  localPort:number
  state:'opening'|'open'|'closing'
}

function failure(reason:string) {
  switch (reason) {
    case 'limit':return t('每个会话最多 8 条转发。','A session can have up to 8 forwards.')
    case 'bind':return t('本机端口不可用，请换一个或留空。','Local port unavailable. Try another or leave it blank.')
    case 'invalid':return t('请检查地址和端口。','Check the address and ports.')
    default:return t('无法更新转发，请检查会话后重试。','Could not update the forward. Check the session and try again.')
  }
}

export class Tunnels {
  private rules=new Map<string,Rule>()
  private dialog?:HTMLDialogElement
  private render?:()=>void
  private error=''

  constructor(private readonly id:string) {}
  get count() { return this.rules.size }

  private send(rule:string,item:Rule) {
    const {host,port,localPort,state}=item
    this.error=''
    this.render?.()
    const payload={id:this.id,rule}
    const job=state==='opening'?request('forward',{...payload,host,port,localPort}):request('unforward',payload)
    void job.catch(error=>{
      // An asynchronous bridge may resolve after a completed operation or teardown.
      if (this.rules.get(rule)?.state===state)
        this.handle({...payload,type:'forwardError',reason:error.message})
    })
  }

  handle(frame:TunnelEvent) {
    const item=this.rules.get(frame.rule)
    if (!item || frame.id!==this.id) return
    if (frame.type==='forwarded' && item.state==='opening') {
      item.localPort=frame.port
      item.state='open'
    } else if (frame.type==='unforwarded' && item.state==='closing') {
      this.rules.delete(frame.rule)
    } else if (frame.type==='forwardError' && item.state!=='open') {
      if (item.state==='opening') this.rules.delete(frame.rule)
      else item.state='open'
      this.error=frame.reason
    } else return
    this.render?.()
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
    const form=el('form','fields',
      el('div','address',el('label','',t('目标主机','Destination host'),host),el('label','',t('端口','Port'),port)),
      el('label','',t('本机端口 · 127.0.0.1','Local port · 127.0.0.1'),local))
    const error=el('p','red tunnel-error')
    error.role='alert'
    const start=button(t('开始转发','Start forwarding'),Plus,()=>form.requestSubmit(),'primary start-tunnel')
    const implicit=el('button')
    implicit.type='submit'
    implicit.hidden=true
    form.append(implicit)
    form.onsubmit=e=>{
      e.preventDefault()
      if (start.disabled || !dialog.open) return
      const raw=host.value.trim()
      const target=parseTarget(raw)
      const invalid=(input:HTMLInputElement)=>{
        input.focus()
        error.hidden=false
        error.textContent=input===host?t('请输入主机名或 IP 地址。','Enter a hostname or IP address.'):
          t('端口范围为 1 至 65535。','Enter a port from 1 to 65535.')
      }
      if (!target || target.username || (!target.host.includes(':') && raw.includes(':')) ||
          (raw.startsWith('[') && !raw.endsWith(']'))) return invalid(host)
      if (!/^\d{1,5}$/.test(port.value) || +port.value<1 || +port.value>65535) return invalid(port)
      if (local.value && (!/^\d{1,5}$/.test(local.value) || +local.value>65535)) return invalid(local)
      const rule=identifier()
      const item:Rule={host:target.host,port:+port.value,localPort:+local.value,state:'opening'}
      this.rules.set(rule,item)
      this.send(rule,item)
      body.scrollTop=0
    }
    this.render=()=>{
      list.replaceChildren()
      list.hidden=!this.rules.size
      for (const [rule,item] of this.rules) {
        const addr='127.0.0.1:'+(item.localPort || '…')
        const dest=endpoint(item)
        const state=item.state==='opening'?t('正在启动','Starting'):item.state==='closing'?t('正在停止','Stopping'):addr
        const line=el('div','tunnel-endpoints',el('code','',state),el('span','row',icon(ArrowRight,16),el('bdi','',dest)))
        const stop=button(t('停止转发','Stop forwarding')+' '+addr,CircleStop,()=>{
          if (item.state!=='open' || !dialog.open) return
          item.state='closing'
          this.send(rule,item)
        },'solo red stop-tunnel')
        stop.disabled=item.state!=='open'
        list.append(el('div','tunnel-rule',line,stop))
      }
      const limit=this.rules.size>=8
      start.disabled=limit || [...this.rules.values()].some(item=>item.state==='opening')
      error.hidden=!this.error && !limit
      error.textContent=error.hidden?'':failure(this.error || 'limit')
    }
    body.append(list,el('p','muted',t(
      '由 SSH 主机连接目标。仅监听本机回环地址，其他本机应用也可能访问该端口。会话结束时停止转发。',
      'The SSH host connects to the destination. Other apps on this device may access the loopback port. Forwarding stops when the session ends.')),form)
    foot.append(error,start)
    this.render()
  }

  close() {
    // Rust owns listeners and all accepted streams for the lifetime of this session.
    this.dialog?.close()
    this.rules.clear()
    this.error=''
  }
}
