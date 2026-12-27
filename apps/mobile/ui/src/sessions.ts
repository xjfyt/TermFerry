import { Braces, Ellipsis, History, Search, Globe, ArrowRightLeft, ShieldCheck, RotateCw, X, ZoomIn, ZoomOut } from 'lucide'
import { chunks, decode, identifier, request, type Frame } from './bridge'
import { type Host, endpoint, pinKey } from './model'
import { account, changePin, connectAccount, edit, hostMetadata, inCloud, prefs, trustedKey } from './store'
import { button, confirmAction, el, icon, sheet, t, toast, zh } from './ui'
import { type Login, promptLogin, saveAfterLogin, sameLogin } from './credentials'
import { Questions } from './challenge'
import { jumpFor, promptJump, viaLabel } from './routes'
import { Tunnels } from './tunnels'
import { pickSnippet } from './snippets'
import { Files } from './files'
import { RemoteBrowser } from './remote-browser'
import { bindTerminalTheme, desktopTheme, type DesktopTheme } from './terminal-options'
import { MobileTerminal } from './terminal'

export const sessions: Session[]=[]
export const workspace=el('section','workspace')
export const terminalTools=el('div','terminal-tools')
terminalTools.hidden=workspace.hidden=true
const notice=el('div','session-notice')
notice.hidden=true
notice.role='status'
const stage=el('div','stage')
workspace.append(notice,stage)
export let active: Session | undefined
// A batch may continue only while its own tab stays in the foreground.
// Leaving and returning before a slow login completes also invalidates it.
let foreground=0
interface BatchStep {
  progress:string
  current:()=>boolean
  next:()=>void
}
function allowed(step:BatchStep|undefined,epoch:number) {
  return !step || (foreground===epoch && !document.hidden && step.current())
}
let refresh:()=>void
let navigate:(page:'hosts'|'terminal')=>void

export function initSessions(changed:typeof refresh, go:typeof navigate) {
  refresh=changed
  navigate=go
  // If the connection finished behind a modal, wait until its close handlers
  // have run before presenting a challenge or opening the requested files.
  document.addEventListener('close',()=>queueMicrotask(()=>active?.continueLogin()),true)
  let hiddenAt=0
  document.addEventListener('visibilitychange',()=>{
    if (document.hidden) { foreground++; hiddenAt=Date.now(); return }
    if (hiddenAt && Date.now()-hiddenAt>=30000) interrupted()
    hiddenAt=0
    active?.continueLogin()
    active?.term.fitNow()
    if (pendingProbe || sessions.some(s=>s.state!=='closed')) poll()
  })
  window.addEventListener('offline',()=>{offline=true; interrupted()})
  window.addEventListener('online',()=>{
    offline=false
    updateNotice()
    if (pendingProbe || sessions.some(s=>s.state!=='closed')) poll()
  })
}

// Browser connectivity is advisory. A LAN session can still work offline.
let offline=navigator.onLine===false
function interrupted() {
  for (const session of sessions) if (session.state==='live') session.interrupted=true
  updateNotice()
}

function updateNotice() {
  const s=active
  notice.hidden=true
  notice.replaceChildren()
  if (!s?.interrupted || s.state!=='live') return
  const message=offline?t('系统报告离线，SSH 可能中断。','Device offline. SSH may be interrupted.'):
    t('若终端无响应，可重新登录。','If the terminal stops responding, sign in again.')
  notice.append(el('span','',message),
    button(t('重连','Retry'),RotateCw,()=>s.retry(),'retry-session'),
    button(t('忽略','Dismiss'),X,()=>{s.interrupted=false;updateNotice()},'solo'))
  notice.hidden=false
}

export function choose(session?:Session) {
  if (active!==session) foreground++
  active?.files.leave()
  active=session
  for (const s of sessions) {
    s.panel.hidden = s !== session
    s.term.setActive(s === session)
  }
  terminalTools.hidden=workspace.hidden=!session
  if (!session) terminalTools.replaceChildren()
  updateNotice()
  if (session) {
    navigate('terminal')
    toolbar(session)
    session.continueLogin()
  }
}

function toolbar(s:Session) {
  function browser(before?:()=>void) {
    const item=button(t('浏览器','Browser'),Globe,()=>{
      before?.()
      if (s===active && s.state==='live') s.browser.open(s.title)
    },before?'open-browser':'solo open-browser')
    item.disabled=s.state!=='live'
    return item
  }
  function find(before?:()=>void) {
    const item=button(t('查找输出','Find in terminal'),Search,()=>{
      before?.()
      s.term.openSearch()
    },before?'find-output':'solo find-output')
    item.disabled=s.state==='opening'
    return item
  }
  function history(before?:()=>void) {
    return button(t('重连前的输出','Previous output'),History,()=>{
      before?.()
      s.showHistory()
    },before?'previous-output':'solo previous-output')
  }

  const zoom=(delta:number)=>s.term.setFontSize(s.font=Math.max(10,Math.min(28,s.font+delta)))
  const snippets=(before?:()=>void)=>{
    const item=button(t('插入片段','Insert snippet'),Braces,()=>{
      before?.()
      s.term.closeSearch()
      pickSnippet(command=>{
        if (s===active && s.state==='live') s.term.insertSnippet(command)
        else toast(t('会话已变化，未插入片段。','Session changed. Snippet was not inserted.'))
      })
    },before?'insert-snippet':'solo insert-snippet')
    item.disabled=s.state!=='live'
    return item
  }
  function forwards(before?:()=>void) {
    const action=button(t('端口转发','Port forwarding'),ArrowRightLeft,()=>{
      before?.()
      if (s===active && s.state==='live') s.tunnels.open(s.title)
    },before?'open-tunnels':'solo open-tunnels')
    action.disabled=s.state!=='live'
    return action
  }
  function more() {
    const {body,close}=sheet(t('终端工具','Terminal tools'),'terminal-menu')
    const value=el('span','',String(s.font))
    const step=(delta:number)=>{zoom(delta);value.textContent=String(s.font)}
    body.append(find(close))
    if (s.history) body.append(history(close))
    body.append(forwards(close),browser(close),snippets(close),el('div','pref',t('终端字号','Font size'),el('div','stepper',
      button(t('缩小','Zoom out'),ZoomOut,()=>step(-1),'solo'),value,
      button(t('放大','Zoom in'),ZoomIn,()=>step(1),'solo'))))
  }
  terminalTools.classList.toggle('forwarding',s.tunnels.count>0)
  terminalTools.replaceChildren(
    find(),...(s.history?[history()]:[]),snippets(),forwards(),browser(),
    button(t('缩小','Zoom out'),ZoomOut,()=>zoom(-1),'solo zoom'),
    button(t('放大','Zoom in'),ZoomIn,()=>zoom(1),'solo zoom'),
    button(t('终端工具','Terminal tools'),Ellipsis,more,'solo more-tools'))
}

function reason(code:string) {
  switch (code) {
    case 'stale': return t('资料已更改，请从主机列表重新连接。','Connection details changed. Reconnect from Hosts.')
    case 'route': return t('跳板机不可用，请先重新连接跳板机。','Jump host unavailable. Reconnect to the jump host first.')
    case 'cancelled': return t('认证已取消','Sign-in cancelled')
    case 'closed': return t('会话已结束','Session ended')
    case 'vault': return t('凭据不可用，请重新登录或手动输入。','Credentials unavailable. Sign in again or enter them manually.')
    case 'auth': return t('登录失败，请检查用户名和认证信息','Login failed. Check your username and credentials.')
    case 'key': return t('无法解锁私钥，请检查格式和口令','Check your private key format and passphrase.')
    case 'changed': return t('主机指纹已变化，已阻止连接。请先独立核实，再到设置中管理指纹。','Host key changed. Connection blocked. Verify independently before managing keys in Settings.')
    case 'conflict': return t('已保存的指纹有冲突。请先在「设置 → 已信任的主机」核对指纹。','Conflicting host keys. Review Trusted hosts in Settings before connecting.')
    case 'timeout': return t('连接超时','Connection timed out')
    case 'busy': return t('会话或输入过多，请稍后重试','Session or input limit reached. Try again later.')
    default: return t('无法连接，请检查网络、地址和端口','Connection failed. Check the network, address and port.')
  }
}

let pendingProbe:{id:string; done:(frame:Frame)=>void}|undefined
let polling=false
let wake:number|undefined
let responsiveUntil=0

// Stop entirely without sessions. Poll slowly when idle, and wake on input
// instead of keeping a high-frequency timer alive on a tablet overnight.
function poll() {
  responsiveUntil=performance.now()+1500
  if (polling) return
  clearTimeout(wake)
  void tick()
}

async function tick() {
  polling=true
  let delay=performance.now()<responsiveUntil ? 24 : 160
  try {
    const {events=[]}=await request('poll')
    if (events.length) delay=8
    const writes:Promise<void>[]=[]
    for (const frame of events) {
      if (pendingProbe?.id===frame.id) pendingProbe.done(frame)
      else {
        const s=sessions.find(s=>s.id===frame.id)
        if (s && s.state!=='closed') {
          if (frame.type==='output') writes.push(s.term.write(decode(frame.data)))
          if ('token' in frame) s.files.handle(frame)
          if ('rule' in frame) {
            if (s.browser.handle(frame)) continue
            s.tunnels.handle(frame)
            if (s===active) toolbar(s)
            refresh()
          }
          if (frame.type==='challenge' && s.state==='opening') {
            s.questions.ask(frame)
            s.status.replaceChildren(button(t('回答登录问题','Answer prompts'),ShieldCheck,()=>s.questions.show(),'primary'))
            if (s===active) s.questions.show()
            refresh()
          }
          if (frame.type==='ready') s.connected()
          if (frame.type==='closed') s.finish(frame.reason)
        }
      }
    }
    // Bound outstanding terminal writes even when a remote command floods stdout.
    await Promise.all(writes)
  } catch {
    if (pendingProbe) pendingProbe.done({id:pendingProbe.id,type:'closed',reason:'network'})
    for (const s of sessions) if (s.state!=='closed') s.fail()
  }
  polling=false
  if (pendingProbe || sessions.some(s=>s.state!=='closed'))
    wake=window.setTimeout(tick,document.hidden ? 500 : delay)
}

// Keep a reference to the saved username even when the user overrides it at
// sign-in. Both the target and its route may change on another device.
function stillCurrent(host:Host) {
  const cloud=inCloud
  const saved=prefs.hosts.find(h=>h.id===host.id)
  const jump=jumpFor(host)
  return ()=>cloud===inCloud &&
    (!saved || prefs.hosts.some(h=>sameLogin(h,saved))) &&
    (!jump || prefs.hosts.some(h=>sameLogin(h,jump)))
}

function changed() {
  toast(t('主机或跳板机资料已更改，请从主机列表重新连接。','Connection details changed. Reconnect from Hosts.'))
}

export class Session {
  readonly id=identifier()
  readonly files:Files
  readonly browser=new RemoteBrowser(this.id)
  readonly tunnels=new Tunnels(this.id,(host,port)=>{
    if (active===this && this.state==='live') this.browser.open(this.title,{host,port})
  })
  readonly questions:Questions
  readonly host:Host
  readonly cloud=inCloud
  readonly current:()=>boolean
  readonly jumpKey?:string
  readonly title:string
  readonly destination:string
  readonly panel=el('div','session-pane')
  readonly term:MobileTerminal
  readonly theme?:DesktopTheme
  readonly osIcon?:string
  readonly status=el('div','session-state')
  state:'opening'|'live'|'closed'='opening'
  font=prefs.font
  interrupted=false
  private needsPrompt=false
  private saveCredential?: ()=>Promise<void>
  private epoch=0

  constructor(host:Host, readonly fingerprint:string, login:Login, readonly via?:string,
              private afterConnect?:AfterConnect, public history='',index=sessions.length,private batch?:BatchStep) {
    this.host=host
    this.current=stillCurrent(host)
    // A reconnect may reuse the old tab's Host. Read current display choices
    // but do not send a saved SFTP path when logging in as another user.
    const saved=prefs.hosts.find(h=>h.id===host.id)
    const options=hostMetadata(saved ?? host)
    this.osIcon=options.osIcon
    this.theme=desktopTheme(options.theme)
    this.files=new Files(this.id,!inCloud && saved && sameLogin(host,saved)?options.sftpPath:undefined)
    if (this.theme) bindTerminalTheme(this.panel,this.theme)
    if (via) this.jumpKey=sessions.find(s=>s.id===via)?.fingerprint
    if (login.mode==='manual' && login.remember) this.saveCredential=saveAfterLogin(host,fingerprint,login.secret)
    this.title=host.label || host.host
    const jump=jumpFor(host)
    const address=host.username+'@'+endpoint(host)
    this.destination=jump?viaLabel(address,jump):address
    this.questions=new Questions(this.destination,()=>{
      if (this.state!=='opening') return
      void request('close',{id:this.id}).catch(()=>{})
      this.finish('cancelled')
    })
    this.status.append(el('span','spinner'),t('正在连接…','Connecting…'))
    if (batch) this.status.append(batch.progress,
      button(t('停止','Stop'),null,()=>this.close(),'subtle batch-stop'))
    this.panel.append(this.status)
    // Mount in the final layout before xterm measures the initial PTY.
    workspace.hidden=false
    navigate('terminal')
    stage.append(this.panel)
    this.term=new MobileTerminal(this.panel,bytes=>this.send(bytes),
      (cols,rows)=>this.resize(cols,rows),zh,this.font,px=>{this.font=px},this.theme,options.backspace)
    sessions.splice(index,0,this)
    choose(this)
    this.epoch=foreground
    void this.start(fingerprint,login)
  }

  private async start(fingerprint:string,login:Login) {
    await document.fonts.load(this.font+'px "Source Code Pro"').catch(()=>{})
    if (this.state!=='opening') return
    if (!allowed(this.batch,this.epoch)) return this.finish('cancelled')
    if (!this.current()) return this.finish('stale')
    const {host,port,username}=this.host
    this.term.fitNow()
    const op=login.mode==='saved'?'connectSaved':login.mode==='identity'?'connectIdentity':login.mode==='cloud'?'sync':'connect'
    const auth=login.mode==='saved'?{slot:this.host.id}:login.mode==='interactive'?{interactive:true}:
      login.mode==='identity'?{keyId:login.keyId}:login.mode==='cloud'?{hostId:login.hostId,identityId:login.identityId}:login.secret
    if (this.host.jumpId && !this.via) return this.finish('route')
    const fields={id:this.id,host,port,username,via:this.via,fingerprint,...auth,...this.term.size()}
    const sent=login.mode==='cloud'?connectAccount(fields,login.generation,
      ()=>this.state==='opening' && this.current() && allowed(this.batch,this.epoch) &&
        trustedKey(pinKey(this.host))===fingerprint):request(op,fields)
    void sent.then(poll).catch(error=>{
        if (this.state!=='opening') return
      this.finish(['route','busy','stale'].includes(error.message)?error.message:op==='connect'?'network':'vault')
      })
  }

  private resize(cols:number,rows:number) {
    if (this.state==='live')
      void request('resize',{id:this.id,cols,rows}).catch(()=>this.fail())
  }

  private send(bytes:Uint8Array) {
    if (this.state!=='live') return
    if (bytes.length>256*1024) return toast(t('单次输入不能超过 256 KiB','Input exceeds 256 KiB'))
    for (const data of chunks(bytes))
      void request('input',{id:this.id,data}).catch(()=>this.fail())
    if (performance.now()>responsiveUntil) poll()
    else responsiveUntil=performance.now()+1500
  }

  connected() {
    this.state='live'
    this.interrupted=offline
    if (this===active) updateNotice()
    this.questions.clear()
    // Store identifiers only. Process eviction never replays commands or signs in.
    let saved:Promise<boolean>|undefined
    if (this.current() && prefs.hosts.some(h=>sameLogin(h,this.host))) {
      saved=edit(p=>{
        if (p.hosts.some(h=>sameLogin(h,this.host)))
          p.resume=[this.host.id,...p.resume.filter(id=>id!==this.host.id)].slice(0,8)
      })
    }
    if (this.current()) void this.saveCredential?.()
    this.saveCredential=undefined
    this.status.hidden=true
    const {cols,rows}=this.term.size()
    this.resize(cols,rows)
    if (this===active) toolbar(this)
    refresh()
    if (!this.batch) return this.continueLogin()
    // Account edits can advance the generation required for the next
    // synced login. Leave any pending SFTP view on this tab until selected.
    void Promise.resolve(saved).then(ok=>{
      const step=this.batch
      this.batch=undefined
      if (!step || this.state!=='live') return
      const jump=typeof this.afterConnect==='function'
      if (ok===false || this!==active || !allowed(step,this.epoch) || document.querySelector('dialog[open]')) {
        if (jump) this.afterConnect=undefined
      } else if (!jump) step.next()
      this.continueLogin()
    })
  }

  // Explicitly picking a tool supersedes a deferred tool, but never the
  // continuation needed to authenticate a destination through a jump host.
  openTool(tool:HostTool) {
    if (typeof this.afterConnect==='string') this.afterConnect=undefined
    if (active!==this) choose(this)
    if (!document.querySelector('dialog[open]')) showTool(this,tool)
  }

  // A jump host or tool can finish connecting in a background tab.
  // Continue the original request only when its owner is in the foreground.
  continueLogin() {
    if (this!==active || document.hidden || document.querySelector('dialog[open]')) return
    this.questions.show()
    if (this.batch || this.state!=='live' || !this.afterConnect) return
    const next=this.afterConnect
    this.afterConnect=undefined
    if (!this.current()) return
    if (typeof next==='string') showTool(this,next)
    else next(this)
  }

  fail() {
    if (this.state==='closed') return
    void request('close',{id:this.id}).catch(()=>{})
    this.finish('network')
  }

  finish(code:string) {
    const wasLive=this.state==='live'
    this.batch=undefined
    this.questions.clear()
    this.browser.close()
    this.tunnels.close()
    this.files.close()
    this.afterConnect=undefined
    this.saveCredential=undefined
    this.state='closed'
    this.needsPrompt=['auth','key','vault','changed'].includes(code)
    this.term.readOnly()
    this.status.hidden=false
    const message=wasLive && (code==='network' || code==='timeout')?
      t('连接中断。重连会启动新终端。','Connection lost. Retry opens a new shell.'):reason(code)
    this.status.replaceChildren(el('span','',message),
      button(t('重连','Retry'),RotateCw,()=>this.retry(),'subtle'))
    this.panel.classList.add('ended')
    if (this===active) {updateNotice();toolbar(this)}
    refresh()
  }

  retry() {
    if (this.state==='closed') return connect(this.host,this,undefined,this.needsPrompt)
    if (!this.current()) return changed()
    if (this.hasDependents()) return
    confirmAction(t('断开并重新登录？','Disconnect and sign in again?'),this.destination+' · '+
      t('将关闭当前终端和端口转发。新连接不会恢复远端任务或回放命令。',
        'This closes the shell and its forwards. A new shell cannot restore jobs or replay commands.'),
      t('断开','Disconnect'),()=>{
        if (this!==active || !this.current()) return changed()
        if (this.hasDependents()) return
        if (this.state==='live') {
          void request('close',{id:this.id}).catch(()=>{})
          this.finish('closed')
        }
        connect(this.host,this)
      })
  }

  showHistory() {
    if (!this.history) return
    const {body,foot,close}=sheet(t('重连前的输出','Previous output'),'session-output')
    const text=el('pre','',this.history)
    body.append(el('bdi','cut',this.destination),text)
    foot.append(button(t('清除历史','Clear history'),null,()=>{
      this.history=''
      close()
      if (this===active) toolbar(this)
    },'red'))
    text.scrollTop=text.scrollHeight
  }

  private hasDependents() {
    if (!sessions.some(s=>s.via===this.id && s.state!=='closed')) return false
    toast(t('请先关闭通过此跳板机连接的会话。','Close sessions using this jump host first.'))
    return true
  }

  close() {
    if (this.hasDependents()) return
    if (this.state!=='live') return this.remove()
    const info=this.destination+(this.tunnels.count?t(' · 将一并停止端口转发。',' · Port forwarding will also stop.'):'')
    confirmAction(t('断开 SSH 会话？','Disconnect SSH session?'),info,
      t('断开','Disconnect'),()=>this.remove())
  }

  remove(retrying=false) {
    const index=sessions.indexOf(this)
    if (index<0) return
    this.batch=undefined
    if (this.state!=='closed') void request('close',{id:this.id}).catch(()=>{})
    this.questions.clear()
    this.browser.close()
    this.tunnels.close()
    this.files.close()
    this.afterConnect=undefined
    this.saveCredential=undefined
    this.state='closed'
    sessions.splice(index,1)
    if (!retrying && this.current() && !sessions.some(s=>s.cloud===this.cloud && s.host.id===this.host.id) && prefs.hosts.some(h=>h.id===this.host.id)) {
      // Queue after the ready edit, even if it is still writing to disk.
      void edit(p=>{p.resume=p.resume.filter(id=>id!==this.host.id)}).then(refresh)
    }
    this.term.dispose()
    this.panel.remove()
    if (this===active && !retrying) {
      choose(sessions[Math.min(index,sessions.length-1)])
      if (!active) navigate('hosts')
    }
    refresh()
  }
}

function closedTab(host:Host) {
  return sessions.slice().reverse().find(s=>s.state==='closed' && s.current() && sameLogin(s.host,host))
}

function limit() {
  toast(t('最多打开 8 个会话，请先关闭不需要的会话。','Close a session before opening another. The limit is eight.'))
}

export type HostTool='files'|'forwards'|'browser'
type AfterConnect=HostTool | ((session:Session)=>void)

function showTool(s:Session,tool:HostTool) {
  if (s.state!=='live' || s!==active) return
  if (tool==='files') s.files.open(s.title)
  if (tool==='forwards') s.tunnels.open(s.title)
  if (tool==='browser') s.browser.open(s.title)
}

export function openSessionTool(s:Session,tool:HostTool) {
  if (!sessions.includes(s) || s.state!=='live') return
  s.openTool(tool)
}

export function openHostTool(host:Host,tool:HostTool) {
  // A host may have been re-keyed while an older tab remains open. Only
  // the explicit session picker can target a previously trusted transport.
  const jump=jumpFor(host)
  const key=trustedKey(pinKey(host))
  const jumpKey=jump && trustedKey(pinKey(jump))
  const live=key && (!host.jumpId || jumpKey) && sessions.slice().reverse().find(s=>
    s.state==='live' && s.current() && sameLogin(s.host,host) && s.fingerprint===key && s.jumpKey===jumpKey)
  if (live) openSessionTool(live,tool)
  else connect(host,undefined,tool)
}

function liveJump(jump:Host) {
  return sessions.find(s=>s.state==='live' && s.current() && sameLogin(s.host,jump) &&
    trustedKey(pinKey(jump))===s.fingerprint)
}

export function batchSlots(hosts:Host[]) {
  const required=new Map(hosts.map(h=>[h.id,h]))
  for (const host of hosts) {
    const jump=jumpFor(host)
    if (jump && !liveJump(jump)) required.set(jump.id,jump)
  }
  return [...required.values()].filter(h=>!closedTab(h)).length
}

export function connect(host:Host, previous=closedTab(host),tool?:HostTool,forcePrompt=false,batch?:BatchStep) {
  if (pendingProbe) return
  if (previous && !previous.current()) return changed()
  const current=stillCurrent(host)
  const jump=jumpFor(host)
  if (host.jumpId && !jump) return toast(reason('route'))
  const via=jump && liveJump(jump)
  const priorJump=jump && !via?closedTab(jump):undefined
  const required=(previous?0:1)+(jump && !via && !priorJump?1:0)
  if (sessions.length+required>8) return limit()
  // Only the final destination owns the requested tool, never its jump host.
  const epoch=foreground
  if (jump && !via) return promptJump(host,jump,()=>current() && allowed(batch,epoch)?begin(jump,priorJump,undefined,session=>{
    if (!current()) return changed()
    // Only this just-authenticated session can supply a missing jump user.
    if (sameLogin(session.host,jump.username?jump:{...jump,username:session.host.username}))
      begin(host,previous,session,tool,forcePrompt,batch)
    else toast(t('跳板机用户名已更改，请重新选择目标。','Jump username changed. Select the target again.'))
  },false,batch):changed())
  begin(host,previous,via,tool,forcePrompt,batch)
}

function begin(host:Host,previous?:Session,via?:Session,afterConnect?:AfterConnect,forcePrompt=false,batch?:BatchStep) {
  if (pendingProbe) return
  const current=stillCurrent(host)
  if (host.jumpId && (via?.state!=='live' || via.host.id!==host.jumpId)) return toast(reason('route'))
  const addr=via?viaLabel(endpoint(host),via.host):endpoint(host)
  const key=pinKey(host)
  const epoch=foreground
  const title=(batch?batch.progress+' · ':'')+(host.label || host.host)
  const {dialog,body,foot,close}=sheet(title,'auth')
  const stale=()=>dialog.dataset.stale || !current() || !allowed(batch,epoch) || (previous && !previous.current())
  const id=identifier()
  body.append(el('bdi','endpoint',addr),el('div','working',el('span','spinner'),
    t('正在核验主机指纹…','Checking host key…')))
  const cancel=button(t('取消','Cancel'),null,close,'subtle')
  foot.append(cancel)
  dialog.addEventListener('close',()=>{
    if (pendingProbe?.id===id) {
      pendingProbe=undefined
      void request('close',{id}).catch(()=>{})
    }
  })
  const failed=(code:string)=>{
    body.replaceChildren(el('bdi','endpoint',addr),el('p','red',reason(code)))
    foot.replaceChildren(cancel)
    if (code!=='changed' && code!=='conflict') foot.append(button(t('重试','Retry'),RotateCw,()=>{
      close()
      if (stale()) return changed()
      if (afterConnect) begin(host,previous,via,afterConnect,forcePrompt,batch)
      else connect(host,previous,undefined,forcePrompt,batch)
    },'primary'))
  }
  function launch(target:Host,fp:string,choice:Login) {
    if (stale()) return changed()
    if (via && via.state!=='live') return toast(reason('route'))
    // Never carry terminal state across accounts, different keys or routes.
    const reuse=previous && sessions.includes(previous) && previous.state==='closed' &&
      sameLogin(previous.host,target) && previous.fingerprint===fp && previous.jumpKey===via?.fingerprint
    if (!reuse && sessions.length>=8) return limit()
    const history=reuse?previous.term.history(previous.history):''
    const index=reuse?sessions.indexOf(previous):sessions.length
    if (reuse) previous.remove(true)
    new Session(target,fp,choice,via?.id,afterConnect,history,index,batch)
  }
  if (inCloud && account?.pinConflicts?.includes(key)) return failed('conflict')
  // A tap on a saved, linked account host is the login gesture. The SSH
  // handshake still checks the exact pinned key before any credential use.
  const known=inCloud && account?.accountPins?.[key]
  if (!forcePrompt && known && !via && host.username && account?.identities?.[host.id] &&
      prefs.hosts.some(row=>sameLogin(row,host))) {
    close()
    return launch(host,known,{mode:'cloud',hostId:host.id,generation:account.generation})
  }
  const done=(frame:Frame)=>{
    if (pendingProbe?.id!==id) return
    pendingProbe=undefined
    if (!dialog.open) return
    if (stale()) {close();return changed()}
    if (frame.type!=='fingerprint') return failed(frame.type==='closed'?frame.reason:'network')
    const fp=frame.fingerprint
    if (inCloud && account?.pinConflicts?.includes(key)) return failed('conflict')
    const pin=trustedKey(key)
    if (pin && pin!==fp) return failed('changed')
    const login=()=>void promptLogin({dialog,body,foot,cancel,host,route:addr,fingerprint:fp,
      start:(target,choice)=>launch(target,fp,choice)})
    if (pin) return login()
    body.replaceChildren(el('bdi','endpoint',addr),el('h3','row',icon(ShieldCheck),t('首次连接，核对指纹','Verify this host key')),
      el('code','fingerprint',fp),el('p','muted',t('请通过可信渠道核对指纹。无法确认时请取消连接。','Verify the fingerprint through a trusted source. Cancel if unsure.')))
    const shared=inCloud && !via && !!account?.accountPins
    const remember=button(shared?t('信任并同步','Trust & sync'):t('信任并保存','Trust and save'),null,async()=>{
      if (stale()) {close();return changed()}
      remember.disabled=true
      once.disabled=true
      const saved=shared?await changePin('trust',host.host,host.port,fp):await edit(p=>{ p.pins[key]=fp })
      remember.disabled=false
      once.disabled=false
      if (saved && dialog.open && !stale() && trustedKey(key)===fp) login()
    },'primary')
    const once=button(t('仅本次','Trust once'),null,login,'subtle')
    foot.replaceChildren(cancel,once,remember)
  }
  pendingProbe={id,done}
  void request('probe',{id,host:host.host,port:host.port,via:via?.id}).then(poll)
    .catch(error=>done({type:'closed',id,reason:error.message==='route'?'route':'network'}))
}
