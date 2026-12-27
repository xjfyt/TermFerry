import {
  ArrowRightLeft, Check, CheckCheck, Copy, CopyPlus, Ellipsis, FileCode2, FolderInput, FolderOpen,
  Globe, KeyRound, Minus, Pencil, SquareTerminal, Terminal, Trash2, X,
} from 'lucide'
import { request } from './bridge'
import { copyHosts, deleteHosts, duplicateHost, moveHosts } from './host-batch'
import { connectHosts } from './host-connections'
import { bindHostGesture } from './host-gesture'
import { pinKey, type Host } from './model'
import { choose, connect, openHostTool, sessions } from './sessions'
import { exportable, formatConfig } from './ssh-config'
import { account, inCloud, prefs, trustedKey } from './store'
import { button, el, icon, sheet, t, toast } from './ui'
import './host-selection.css'

type Glyph=Parameters<typeof icon>[0]
type Target={card:HTMLElement;link:HTMLButtonElement;hosts:Host[]}

function binding(h:Host) {
  const meta=inCloud?account?.hostMeta?.[h.id]:undefined
  return JSON.stringify([h.label,h.host,h.port,h.username,h.jumpId,h.group,meta?.groupId,
    meta?.identityId,trustedKey(pinKey(h))])
}

function exportHosts(hosts:Host[]) {
  const compatible=exportable(hosts).slice(0,256)
  const {body,foot}=sheet(t('导出 SSH 配置','Export SSH config'),'selection-config')
  const text=el('textarea','config-text')
  text.value=formatConfig(compatible)
  text.readOnly=true
  text.setAttribute('aria-label',t('SSH 配置','SSH config'))
  const skipped=hosts.length-compatible.length
  body.append(el('p','muted',t('仅包含别名、地址、用户名和端口，不含密码和密钥。','Includes aliases, addresses, usernames and ports only. No passwords or keys.')))
  if (skipped) body.append(el('p','muted',t('已跳过 '+skipped+' 项。仅支持 256 个不重名的兼容直连配置。',
    'Skipped '+skipped+' entries. Up to 256 compatible direct hosts with unique aliases are supported.')))
  body.append(text)
  foot.append(button(t('复制配置','Copy config'),Copy,()=>{
    text.focus()
    text.select()
    try { if (document.execCommand('copy')) return toast(t('已复制','Copied')) } catch {}
    toast(t('请长按文本，选择复制。','Long press the text and choose Copy.'))
  },'primary'))
}

// Keep the original buttons and scroll offsets for the entire selection.
// Groups are shortcuts for their editable members, never records to delete.
export class HostSelection {
  readonly bar=el('div','host-selection')
  private items:Target[]=[]
  private scope:Host[]=[]
  private chosen=new Map<string,string>()
  private count=el('strong','selection-count')
  private edit!:HTMLButtonElement
  private all!:HTMLButtonElement
  private menu!:HTMLButtonElement
  private tools=el('div','selection-tools')
  private first?:HTMLButtonElement

  constructor(private editor:(h:Host)=>void,private refresh:()=>void,private clearHighlight:()=>void) {
    this.bar.hidden=true
    document.addEventListener('keydown',e=>{
      if (!this.active || !this.bar.isConnected || e.isComposing || e.defaultPrevented ||
          document.querySelector('dialog[open]')) return
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase()==='a') {
        e.preventDefault()
        if (!e.repeat) this.toggleAll()
      }
    })
  }

  get active() {return !this.bar.hidden}
  get available() {return this.scope.length>0}

  resetRows(scope:Host[]) {
    this.scope=scope
    this.items=[]
    // A pull must never silently turn the next selection tap into a login.
    if (this.active) this.reconcile(scope)
  }

  private reconcile(rows:Host[]) {
    const matches=rows.filter(h=>this.chosen.has(h.id))
    if (matches.length===this.chosen.size && matches.every(h=>this.chosen.get(h.id)===binding(h))) return matches
    this.chosen.clear()
    toast(t('已选主机有变化，请重新选择。','Selected hosts changed. Select again.'))
    return []
  }

  bind(card:HTMLElement,link:HTMLButtonElement,hosts:Host[],open:()=>void,context?:()=>void) {
    this.items.push({card,link,hosts})
    const tile=link.querySelector<HTMLElement>('.badge')!
    tile.setAttribute('aria-hidden','true')
    tile.append(el('span','check-face',icon(Check,22),icon(Minus,22)))
    const toggle=()=>{
      if (!hosts.length || !card.isConnected) return
      const first=!this.active
      if (first) this.start(link)
      const add=hosts.some(h=>!this.chosen.has(h.id))
      for (const h of hosts) {
        if (add) this.chosen.set(h.id,binding(h))
        else this.chosen.delete(h.id)
      }
      if (!this.chosen.size) this.clear()
      else {
        this.paint()
        if (first && matchMedia('(max-height:330px)').matches)
          link.scrollIntoView({block:'nearest'})
      }
    }
    // Treat the icon and its surrounding padding as one touch target. A
    // WebView may retarget a compatibility click to the containing button.
    let fromIcon=false
    link.onpointerdown=e=>{
      fromIcon=!!context && e.clientX<=tile.getBoundingClientRect().right+5
    }
    link.onclick=e=>{
      const iconTap=context && ((e.detail>0 && fromIcon) || (e.target instanceof Node && tile.contains(e.target)))
      fromIcon=false
      if (this.active || iconTap) toggle()
      else open()
    }
    const show=()=>{
      if (this.active) return
      if (context) context()
      else toggle()
    }
    bindHostGesture(card,()=>{
      if (!hosts.length) return
      void request('selectionHaptic').catch(()=>{})
      toggle()
    },show)
    link.onkeydown=e=>{
      if (e.isComposing || e.repeat) return
      if (e.key===' ' && e.shiftKey) {
        e.preventDefault()
        toggle()
      } else if (e.key==='F2' && context) {
        e.preventDefault()
        if (!this.active) this.editor(hosts[0])
        else if (this.chosen.size===1 && this.chosen.has(hosts[0].id)) this.edit.click()
      } else if (e.key==='ContextMenu' || (e.key==='F10' && e.shiftKey)) {
        e.preventDefault()
        if (this.active) this.menu.click()
        else show()
      }
    }
  }

  private start(link?:HTMLButtonElement) {
    this.first=link
    const main=this.bar.parentElement!
    main.querySelector('input')?.blur()
    this.clearHighlight()
    main.querySelector('.host-card.selected')?.classList.remove('selected')
    main.classList.add('selecting')
    this.bar.hidden=false
    const close=button(t('退出选择','Exit selection'),X,()=>this.clear(true),'solo selection-cancel')
    this.count.setAttribute('role','status')
    this.all=button('',CheckCheck,()=>this.toggleAll(),'selection-all')
    this.edit=button(t('编辑主机','Edit host'),Pencil,()=>{
      const [h]=this.hosts()
      if (h && this.chosen.size===1) {this.clear();this.editor(h)}
    },'solo selection-edit')
    this.menu=button(t('更多操作','More actions'),Ellipsis,()=>this.more(),'solo selection-more')
    this.menu.setAttribute('aria-haspopup','dialog')
    const action=(name:string,label:string,glyph:Glyph,run:()=>void)=>{
      const b=button('',glyph,run,'selection-'+name)
      b.append(el('span','cut',label))
      b.setAttribute('aria-label',label)
      return b
    }
    this.tools.replaceChildren(
      action('connect',t('连接','Connect'),SquareTerminal,()=>this.connect(false)),
      action('files','SFTP',FolderOpen,()=>this.connect(true)),
      action('move',t('移动分组','Move'),FolderInput,()=>this.run(moveHosts)),
      action('delete',t('删除','Delete'),Trash2,()=>this.run(deleteHosts)))
    this.bar.replaceChildren(el('div','selection-head',close,this.count,this.all,this.edit,this.menu),this.tools)
  }

  select() {
    if (!this.scope.length || this.active) return
    this.start()
    this.paint()
    if (this.all.offsetWidth) this.all.focus({preventScroll:true})
  }

  private toggleAll() {
    if (!this.active) return
    if (this.chosen.size===this.scope.length) this.chosen.clear()
    else this.chosen=new Map(this.scope.map(h=>[h.id,binding(h)]))
    this.paint()
  }

  clear(restoreFocus=false) {
    if (!this.active) return
    this.chosen.clear()
    this.bar.hidden=true
    this.bar.parentElement?.classList.remove('selecting')
    this.paint()
    if (restoreFocus) this.first?.focus({preventScroll:true})
    this.first=undefined
  }

  paint() {
    const n=this.chosen.size
    if (this.active) {
      this.count.textContent=t('已选 '+n+' 项',n+' selected')
      this.count.dataset.count=String(n)
      const full=!!n && n===this.scope.length
      const label=full?t('取消全选','Deselect all'):t('全选','Select all')
      this.all.lastChild!.replaceWith(el('span','',label))
      this.all.setAttribute('aria-label',label+' · '+this.scope.length)
      this.all.setAttribute('aria-pressed',String(full))
      this.all.disabled=!this.scope.length
      this.edit.hidden=n!==1
      this.menu.disabled=!this.scope.length
      for (const b of this.tools.querySelectorAll('button')) b.disabled=!n
    }
    for (const {card,link,hosts} of this.items) {
      const count=hosts.reduce((sum,h)=>sum+Number(this.chosen.has(h.id)),0)
      const state=!count?'false':count===hosts.length?'true':'mixed'
      if (this.active) link.setAttribute('aria-pressed',state)
      else link.removeAttribute('aria-pressed')
      link.disabled=this.active && !hosts.length
      card.classList.toggle('picked',!!count)
      card.classList.toggle('partial',state==='mixed')
    }
    for (const button of this.bar.parentElement?.querySelectorAll<HTMLButtonElement>('.host-home,.host-clear,.host-readonly button') ?? [])
      button.disabled=this.active
  }

  private hosts() {
    // Saving another session's resume record can replace profile references
    // without rerendering the directory. Always pass current objects to edit.
    const hosts=this.reconcile(prefs.hosts)
    if (!hosts.length) this.paint()
    return hosts
  }

  private run(action:(hosts:Host[],done:()=>void)=>void) {
    const rows=this.hosts()
    if (rows.length) action(rows,()=>{this.clear();this.refresh()})
  }

  private connect(files:boolean) {
    const hosts=this.hosts()
    if (hosts.length>1) return connectHosts(hosts,files,()=>this.clear())
    if (!hosts.length) return
    this.clear()
    if (files) openHostTool(hosts[0],'files')
    else connect(hosts[0])
  }

  private more() {
    const hosts=this.hosts()
    if (!hosts.length && !this.active) return
    const h=hosts[0]
    const snapshot=prefs
    const {dialog,body,close}=sheet(hosts.length===1?h.label || h.host:this.count.textContent!,'selection-options')
    const item=(name:string,label:string,glyph:Glyph,run:()=>void)=>{
      const b=button('',glyph,()=>{
        close()
        if (snapshot!==prefs || !this.active) return toast(t('主机已变化，请重新选择。','Hosts changed. Select again.'))
        run()
      },'selection-'+name)
      b.append(el('span','cut',label))
      body.append(b)
    }
    if (!hosts.length || !this.all.offsetWidth)
      item('menu-all',this.all.getAttribute('aria-label')!,CheckCheck,()=>this.toggleAll())
    if (hosts.length===1) {
      if (!this.edit.offsetWidth) item('menu-edit',t('编辑主机','Edit host'),Pencil,()=>this.edit.click())
      const session=sessions.slice().reverse().find(s=>s.host.id===h.id && s.state==='live' && s.current())
      if (session) item('return',t('返回已连接的会话','Return to session'),Terminal,()=>{
        if (sessions.includes(session) && session.state==='live') choose(session)
      })
      item('login',t('选择登录方式','Choose sign-in method'),KeyRound,()=>{this.clear();connect(h,undefined,undefined,true)})
      item('forwards',t('端口转发','Port forwarding'),ArrowRightLeft,()=>{this.clear();openHostTool(h,'forwards')})
      item('browser',t('浏览器','Browser'),Globe,()=>{this.clear();openHostTool(h,'browser')})
      item('duplicate',t('创建副本','Duplicate'),CopyPlus,()=>duplicateHost(h,()=>{this.clear();this.refresh()}))
    }
    if (hosts.length) item('copy',t('复制地址','Copy addresses'),Copy,()=>this.run(copyHosts))
    if (exportable(hosts).length) item('export',t('导出 SSH 配置','Export SSH config'),FileCode2,()=>exportHosts(hosts))
    dialog.onclick=e=>{
      if (e.target!==dialog) return
      const r=dialog.getBoundingClientRect()
      if (e.clientX<r.left || e.clientX>r.right || e.clientY<r.top || e.clientY>r.bottom) close()
    }
  }
}
