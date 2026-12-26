import { ArrowLeft, Braces, CircleStop, Ellipsis, Search, FolderOpen, PanelLeftClose, PanelLeftOpen, ShieldCheck, RotateCw, ZoomIn, ZoomOut } from 'lucide'
import { chunks, decode, identifier, request, type Frame } from './bridge'
import { type Host, endpoint } from './model'
import { edit, prefs } from './store'
import { button, confirmAction, el, icon, sheet, t, toast, zh } from './ui'
import { type Login, promptLogin, saveAfterLogin } from './credentials'
import { pickSnippet } from './snippets'
import { Files } from './files'
import { MobileTerminal } from './terminal'

export const sessions: Session[]=[]
export const workspace=el('section','workspace')
const header=el('header','term-head')
const stage=el('div','stage')
workspace.append(header,stage)
export let active: Session | undefined
let refresh:()=>void
let navigate:(page:'hosts'|'sessions'|'terminal')=>void

export function initSessions(changed:typeof refresh, go:typeof navigate) {
  refresh=changed
  navigate=go
}

export function choose(session?:Session) {
  active=session
  for (const s of sessions) {
    s.panel.hidden = s !== session
    s.term.setActive(s === session)
  }
  workspace.hidden=!session
  if (session) {
    navigate('terminal')
    toolbar(session)
  }
}

function toolbar(s:Session) {
  const dock=workspace.parentElement!
  const wide=dock.classList.contains('expanded')
  const toggle=button(wide?t('显示侧栏','Show sidebar'):t('收起侧栏','Hide sidebar'),
    wide?PanelLeftOpen:PanelLeftClose,()=>{
      dock.classList.toggle('expanded')
      toolbar(s)
    },'solo expand')
  const files=button(t('远端文件','Remote files'),FolderOpen,()=>s.files.open(s.title),'solo open-files')
  files.disabled=s.state!=='live'
  const find=button(t('查找输出','Find in terminal'),Search,()=>s.term.openSearch(),'solo find-output')
  find.disabled=s.state==='opening'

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
  function more() {
    const {body,close}=sheet(t('终端工具','Terminal tools'),'terminal-menu')
    const value=el('span','',String(s.font))
    const step=(delta:number)=>{zoom(delta);value.textContent=String(s.font)}
    body.append(snippets(close),el('div','pref',t('终端字号','Font size'),el('div','stepper',
      button(t('缩小','Zoom out'),ZoomOut,()=>step(-1),'solo'),value,
      button(t('放大','Zoom in'),ZoomIn,()=>step(1),'solo'))))
  }
  header.replaceChildren(
    button(t('全部会话','All sessions'),ArrowLeft,()=>navigate('sessions'),'solo back'),toggle,
    el('span','dot '+s.state),el('strong','cut',s.title), el('span','remote cut',s.destination),
    find,files,snippets(),
    button(t('缩小','Zoom out'),ZoomOut,()=>zoom(-1),'solo zoom'),
    button(t('放大','Zoom in'),ZoomIn,()=>zoom(1),'solo zoom'),
    button(t('终端工具','Terminal tools'),Ellipsis,more,'solo more-tools'),
    button(t('关闭会话','Close session'),CircleStop,()=>s.close(),'solo red'))
}

function reason(code:string) {
  switch (code) {
    case 'closed': return t('会话已结束','Session ended')
    case 'vault': return t('已保存的凭据不可用，请重连并手动输入。','Saved login unavailable. Retry with a password or key.')
    case 'auth': return t('登录失败，请检查用户名和认证信息','Login failed. Check your username and credentials.')
    case 'key': return t('无法解锁私钥，请检查格式和口令','Check your private key format and passphrase.')
    case 'changed': return t('主机指纹已变化，已阻止连接。请先独立核实，再到设置中管理指纹。','Host key changed. Connection blocked. Verify independently before managing keys in Settings.')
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

export class Session {
  readonly id=identifier()
  readonly files=new Files(this.id)
  readonly host:Host
  readonly title:string
  readonly destination:string
  readonly panel=el('div','session-pane')
  readonly term:MobileTerminal
  readonly status=el('div','session-state')
  state:'opening'|'live'|'closed'='opening'
  font=prefs.font
  private saveCredential?: ()=>Promise<void>

  constructor(host:Host, fingerprint:string, login:Login) {
    this.host=host
    if (!login.saved && login.remember) this.saveCredential=saveAfterLogin(host,fingerprint,login.secret)
    this.title=host.label || host.host
    this.destination=host.username+'@'+endpoint(host)
    this.status.append(el('span','spinner'),t('正在连接…','Connecting…'))
    this.panel.append(this.status)
    // Mount in the final layout before xterm measures the initial PTY.
    workspace.hidden=false
    navigate('terminal')
    toolbar(this)
    stage.append(this.panel)
    this.term=new MobileTerminal(this.panel,bytes=>this.send(bytes),
      (cols,rows)=>this.resize(cols,rows),zh,this.font)
    sessions.push(this)
    choose(this)
    void this.start(fingerprint,login)
  }

  private async start(fingerprint:string,login:Login) {
    await document.fonts.load(this.font+'px "Source Code Pro"').catch(()=>{})
    if (this.state!=='opening') return
    const {host,port,username}=this.host
    this.term.fitNow()
    const usingVault=login.saved
    const auth=login.saved?{slot:this.host.id}:login.secret
    void request(login.saved?'connectSaved':'connect',{id:this.id,host,port,username,
      fingerprint,...auth,...this.term.size()}).then(poll).catch(error=>{
        if (this.state!=='opening') return
        this.finish(usingVault?'vault':error.message==='busy'?'busy':'network')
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
    void this.saveCredential?.()
    this.saveCredential=undefined
    this.status.hidden=true
    const {cols,rows}=this.term.size()
    this.resize(cols,rows)
    if (this===active) toolbar(this)
    refresh()
  }

  fail() {
    if (this.state==='closed') return
    void request('close',{id:this.id}).catch(()=>{})
    this.finish('network')
  }

  finish(code:string) {
    this.files.close()
    this.saveCredential=undefined
    this.state='closed'
    this.term.readOnly()
    this.status.hidden=false
    this.status.replaceChildren(el('span','',reason(code)),
      button(t('重连','Retry'),RotateCw,()=>connect(this.host,this),'subtle'))
    this.panel.classList.add('ended')
    if (this===active) toolbar(this)
    refresh()
  }

  close() {
    if (this.state!=='live') return this.remove()
    confirmAction(t('断开 SSH 会话？','Disconnect SSH session?'),this.destination,
      t('断开','Disconnect'),()=>this.remove())
  }

  remove() {
    const index=sessions.indexOf(this)
    if (index<0) return
    if (this.state!=='closed') void request('close',{id:this.id}).catch(()=>{})
    this.files.close()
    this.saveCredential=undefined
    this.state='closed'
    sessions.splice(index,1)
    this.term.dispose()
    this.panel.remove()
    if (this===active) {
      choose(sessions[Math.min(index,sessions.length-1)])
      if (!active) navigate('hosts')
    }
    refresh()
  }
}

export function connect(host:Host, previous?:Session) {
  if (pendingProbe) return
  if (!previous && sessions.length>=8) return toast(t('最多打开 8 个会话，请先关闭不需要的会话。','Close a session before opening another. The limit is eight.'))
  const addr=endpoint(host)
  const {dialog,body,foot,close}=sheet(host.label || host.host,'auth')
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
    if (code!=='changed') foot.append(button(t('重试','Retry'),RotateCw,()=>{
      close()
      connect(host,previous)
    },'primary'))
  }
  const done=(frame:Frame)=>{
    if (pendingProbe?.id!==id) return
    pendingProbe=undefined
    if (!dialog.open) return
    if (frame.type!=='fingerprint') return failed(frame.type==='closed'?frame.reason:'network')
    const fp=frame.fingerprint
    const pin=prefs.pins[addr]
    if (pin && pin!==fp) return failed('changed')
    const login=()=>void promptLogin({dialog,body,foot,cancel,host,fingerprint:fp,start:(target,choice)=>{
      previous?.remove()
      new Session(target,fp,choice)
    }})
    if (pin) return login()
    body.replaceChildren(el('bdi','endpoint',addr),el('h3','row',icon(ShieldCheck),t('首次连接，核对指纹','Verify this host key')),
      el('code','fingerprint',fp),el('p','muted',t('请通过可信渠道核对指纹。无法确认时请取消连接。','Verify the fingerprint through a trusted source. Cancel if unsure.')))
    const remember=button(t('信任并保存','Trust and save'),null,async()=>{
      remember.disabled=true
      once.disabled=true
      const saved=await edit(p=>{ p.pins[addr]=fp })
      remember.disabled=false
      once.disabled=false
      if (saved) login()
    },'primary')
    const once=button(t('仅本次','Trust once'),null,login,'subtle')
    foot.replaceChildren(cancel,once,remember)
  }
  pendingProbe={id,done}
  void request('probe',{id,host:host.host,port:host.port}).then(poll)
    .catch(()=>done({type:'closed',id,reason:'network'}))
}
