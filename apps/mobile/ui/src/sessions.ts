import { ArrowLeft, CircleStop, FolderOpen, PanelLeftClose, PanelLeftOpen, KeyRound, LockKeyhole, ShieldCheck, RotateCw, ZoomIn, ZoomOut } from 'lucide'
import { chunks, decode, identifier, request, type Frame } from './bridge'
import { type Host, endpoint } from './model'
import { edit, prefs } from './store'
import { button, confirmAction, el, field, icon, sheet, t, toast, zh } from './ui'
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

  const zoom=(delta:number)=>s.term.setFontSize(s.font=Math.max(10,Math.min(28,s.font+delta)))
  header.replaceChildren(
    button(t('全部会话','All sessions'),ArrowLeft,()=>navigate('sessions'),'solo back'),toggle,
    el('span','dot '+s.state),el('strong','cut',s.title), el('span','remote cut',s.destination),files,
    button(t('缩小','Zoom out'),ZoomOut,()=>zoom(-1),'solo'),
    button(t('放大','Zoom in'),ZoomIn,()=>zoom(1),'solo'),
    button(t('关闭会话','Close session'),CircleStop,()=>s.close(),'solo red'))
}

function reason(code:string) {
  switch (code) {
    case 'closed': return t('会话已结束','Session ended')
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
          if (frame.type==='directory' || frame.type==='preview' || frame.type==='fileError') s.files.handle(frame)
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

interface Credentials { password:string; privateKey?:string; passphrase?:string }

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

  constructor(host:Host, fingerprint:string, credentials:Credentials) {
    this.host=host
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
    void this.start(fingerprint,credentials)
  }

  private async start(fingerprint:string,credentials:Credentials) {
    await document.fonts.load(this.font+'px "Source Code Pro"').catch(()=>{})
    if (this.state!=='opening') return
    const {host,port,username}=this.host
    this.term.fitNow()
    void request('connect',{id:this.id,host,port,username,
      fingerprint,...credentials,...this.term.size()}).then(poll).catch(()=>this.fail())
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
    function login() {
      if (!dialog.open) return
      const name=field(t('用户名','Username'),host.username,128)
      const password=field(t('仅本次使用','This session only'),'',8192,'password')
      const key=el('textarea','key')
      key.spellcheck=false
      key.autocapitalize='off'
      key.autocomplete='off'
      key.placeholder='-----BEGIN OPENSSH PRIVATE KEY-----'
      key.maxLength=128*1024
      const pass=field(t('可选','Optional'),'',8192,'password')
      const form=el('form','fields')
      const secret=el('div','fields')
      let useKey=false
      const pwdBtn=button(t('密码','Password'),LockKeyhole,()=>mode(false))
      const keyBtn=button(t('私钥','Private key'),KeyRound,()=>mode(true))
      function mode(value:boolean) {
        useKey=value
        pwdBtn.setAttribute('aria-pressed',String(!useKey))
        keyBtn.setAttribute('aria-pressed',String(useKey))
        if (value) secret.replaceChildren(el('label','',t('私钥内容','Private key'),key),
          el('label','',t('密钥口令','Passphrase'),pass))
        else secret.replaceChildren(el('label','',t('密码','Password'),password))
      }
      mode(false)
      form.append(el('label','',t('用户名','Username'),name),el('div','segmented',pwdBtn,keyBtn),secret)
      const submit=button(t('连接','Connect'),null,()=>form.requestSubmit(),'primary')
      const clear=()=>{password.value='';key.value='';pass.value=''}
      dialog.addEventListener('close',clear)
      form.onsubmit=e=>{
        e.preventDefault()
        if (!dialog.open || submit.disabled) return
        if (!name.value.trim()) return name.focus()
        if (useKey && !key.value.trim()) return key.focus()
        if (!useKey && !password.value) return password.focus()
        submit.disabled=true
        const creds=useKey?{password:'',privateKey:key.value,passphrase:pass.value || undefined}:{password:password.value}
        clear()
        close()
        previous?.remove()
        new Session({...host,username:name.value.trim()},fp,creds)
      }
      // Two text fields need an actual submit control for IME Return.
      const hidden=el('button')
      hidden.hidden=true
      hidden.type='submit'
      form.append(hidden)
      body.replaceChildren(el('bdi','endpoint',addr),form,
        el('p','muted',t('密码和私钥只用于本次登录，不保存在设备上。','Passwords and keys are used only for this login.')))
      foot.replaceChildren(cancel,submit)
      body.scrollTop=0
    }
    if (pin) return login()
    body.replaceChildren(el('bdi','endpoint',addr),el('h3','row',icon(ShieldCheck),t('首次连接，核对指纹','Verify this host key')),
      el('code','fingerprint',fp),el('p','muted',t('请通过可信渠道核对指纹。无法确认时请取消连接。','Verify the fingerprint through a trusted source. Cancel if unsure.')))
    const remember=button(t('信任并保存','Trust and save'),null,async()=>{
      remember.disabled=true
      const saved=await edit(p=>{ p.pins[addr]=fp })
      remember.disabled=false
      if (saved) login()
    },'primary')
    foot.replaceChildren(cancel,button(t('仅本次','Trust once'),null,login,'subtle'),remember)
  }
  pendingProbe={id,done}
  void request('probe',{id,host:host.host,port:host.port}).then(poll)
    .catch(()=>done({type:'closed',id,reason:'network'}))
}
