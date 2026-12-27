import { Globe } from 'lucide'
import { identifier, request } from './bridge'
import { browserTarget } from './browser-target'
import { endpoint } from './model'
import type { TunnelEvent } from './tunnels'
import { button, el, field, sheet, t, toast, zh } from './ui'

type Closed={id:string;rule:string;error?:string}
type Target=NonNullable<ReturnType<typeof browserTarget>>
type Lease={rule:string;target:Target;phase:'opening'|'viewing'|'closing'|'failed'}
declare global {
  interface Window {termferryBrowserClosed?:(event:Closed)=>void}
}

const viewers=new Map<string,RemoteBrowser>()
window.termferryBrowserClosed=event=>viewers.get(event.id)?.closed(event)

export class RemoteBrowser {
  private lease?:Lease
  private dialog?:HTMLDialogElement
  private error?:(message:string)=>void

  constructor(private readonly id:string) {}

  open(title:string,preset?:{host:string;port:number}) {
    if (this.dialog?.open) return
    if (this.lease) {
      if (this.lease.phase==='failed') this.release(this.lease)
      return toast(t('正在关闭上一个网页，请稍后再试。','Closing the previous page. Try again shortly.'))
    }
    const {body,foot,dialog,close}=sheet(t('浏览器','Browser')+' · '+title,'browser-sheet')
    this.dialog=dialog
    const initial=preset?([443,8443].includes(preset.port)?'https://':'http://')+endpoint(preset):''
    const address=field(t('端口或网址，例如 8080','Port or address, e.g. 8080'),initial,8192)
    address.className='browser-address'
    address.inputMode='url'
    address.enterKeyHint='go'
    const form=el('form','fields',el('label','',t('通过 SSH 访问','Browse via SSH'),address))
    const warning=el('p','muted',t('网页通过临时本机端口打开，其他本机应用也可能访问该端口。关闭网页即停止转发。仅支持同源内容，暂不支持 WebSocket。',
      'Pages use a temporary loopback port accessible to other apps on this device. Closing the page stops forwarding. Only same-origin content is supported. WebSockets are unavailable.'))
    if (window.TermFerry) warning.append(t(' Android 暂不支持 POST 提交。',' Android does not support POST submissions.'))
    const destination=el('bdi','browser-target')
    const error=el('p','red browser-error')
    error.role='alert'
    address.oninput=()=>{
      const target=browserTarget(address.value)
      destination.textContent=target?(target.https?'HTTPS · ':'HTTP · ')+endpoint(target):''
      error.textContent=''
    }
    const go=button(t('打开网页','Open page'),Globe,()=>form.requestSubmit(),'primary browser-go')
    this.error=message=>{
      if (!dialog.open) return
      error.textContent=message
      address.disabled=go.disabled=false
      go.lastChild!.textContent=t('重试','Retry')
    }
    form.onsubmit=e=>{
      e.preventDefault()
      if (go.disabled || !dialog.open || this.lease) return
      const target=browserTarget(address.value)
      if (!target) {
        error.textContent=t('请输入有效端口或不含账号密码的 HTTP(S) 地址。','Enter a valid port or an HTTP(S) address without credentials.')
        return address.focus()
      }
      error.textContent=''
      address.disabled=go.disabled=true
      go.lastChild!.textContent=t('正在连接…','Connecting…')
      const rule=identifier()
      this.lease={rule,target,phase:'opening'}
      // Rust connects to the remote origin over SSH and verifies its TLS
      // identity. Both native viewers use only the assigned loopback port.
      void request('forward',{id:this.id,rule,localPort:0,host:target.host,port:target.port,browserHttps:target.https})
        .catch(()=>this.handle({id:this.id,rule,type:'forwardError',reason:'network'}))
    }
    dialog.addEventListener('close',()=>{
      if (this.dialog===dialog) {
        this.dialog=undefined
        this.error=undefined
      }
      // A cancelled pending open still owns its rule until forwarded or
      // forwardError arrives. Never launch a viewer from a late response.
    })
    body.append(form,destination,error,warning)
    foot.append(button(t('取消','Cancel'),null,close,'subtle'),go)
    address.dispatchEvent(new Event('input'))
    address.focus()
  }

  handle(event:TunnelEvent) {
    const lease=this.lease
    if (!lease || event.id!==this.id || event.rule!==lease.rule) return false
    if (event.type==='forwardError') {
      if (lease.phase==='closing') this.releaseFailed(lease)
      else if (lease.phase==='opening') {
        this.lease=undefined
        this.error?.(event.reason==='limit'?t('转发数量已达上限。','Forwarding limit reached.'):
          t('无法建立 SSH 转发。','Could not start the SSH forward.'))
      }
    } else if (event.type==='unforwarded' && lease.phase==='closing') {
      this.lease=undefined
    } else if (event.type==='forwarded' && lease.phase==='opening') {
      if (!this.dialog?.open || document.hidden) {
        this.dialog?.close()
        this.release(lease)
        return true
      }
      lease.phase='viewing'
      viewers.set(this.id,this)
      this.dialog.close()
      const {path}=lease.target
      const owner={id:this.id,rule:lease.rule}
      void request('browse',{...owner,port:event.port,path,zh})
        .catch(()=>this.closed({...owner,error:'browser'}))
    }
    return true
  }

  closed(event:Closed) {
    const lease=this.lease
    if (!lease || event.id!==this.id || event.rule!==lease.rule || lease.phase!=='viewing') return
    if (event.error) toast(t('无法打开内置浏览器。','Could not open the browser.'))
    this.release(lease)
  }

  private release(lease:Lease) {
    viewers.delete(this.id)
    lease.phase='closing'
    const stop=(retry:number)=>{
      if (lease!==this.lease || lease.phase!=='closing') return
      void request('unforward',{id:this.id,rule:lease.rule}).catch(error=>{
        if (lease!==this.lease || lease.phase!=='closing') return
        if (error.message==='closed') this.lease=undefined
        else if (retry) window.setTimeout(()=>stop(retry-1),150)
        else this.releaseFailed(lease)
      })
    }
    stop(2)
  }

  private releaseFailed(lease:Lease) {
    lease.phase='failed'
    toast(t('网页转发尚未停止，请再次打开浏览器重试或断开会话。',
      'Page forwarding could not stop. Open Browser again to retry or disconnect the session.'))
  }

  close() {
    this.dialog?.close()
    viewers.delete(this.id)
    if (this.lease?.phase==='viewing')
      void request('closeBrowser',{id:this.id,rule:this.lease.rule}).catch(()=>{})
    // Closing an SSH session also closes every listener owned by Rust.
    this.lease=undefined
  }
}
