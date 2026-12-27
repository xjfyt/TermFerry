import {
  AlertCircle, ChevronRight, Cloud, CloudOff, CloudUpload, HardDrive, KeyRound, Laptop,
  LogOut, RefreshCw, ShieldCheck, Smartphone, Unplug, UserCheck, ServerCog,
} from 'lucide'
import { request } from './bridge'
import { account, automatic, deviceError, inCloud, local, refreshIfStale, stopSync, syncAction, syncError, syncing, type ReadOnlyHost, type SyncDevice, type Version } from './store'
import { endpoint } from './model'
import { copyLocal } from './sync-copy'
import { button, confirmAction, el, field, icon, sheet, t, toast, zh } from './ui'
import './sync.css'

const title=()=>t('账号与同步','Account & sync')
let refresh: (()=>void)|undefined
let draft:{server:string;name:string;port:string}|undefined

export function readOnlyReason(reason:string) {
  switch (reason) {
    case 'address':return t('地址格式不受支持','Unsupported address')
    case 'port':return t('端口无效','Invalid port')
    case 'username':return t('用户名格式不受支持','Unsupported username')
    case 'label':return t('名称过长或含特殊字符','Unsupported name or length')
    case 'id':return t('记录标识不兼容','Incompatible record ID')
    case 'multiHop':return t('需要多层跳板','Multiple jump hosts required')
    case 'missingJump':return t('找不到关联的跳板机','Missing jump host')
    default:return t('跳板路径不可用','Jump route unavailable')
  }
}

export function showReadOnly(h:ReadOnlyHost) {
  const {body}=sheet(t('只读主机','Read-only host'),'host-unavailable')
  const address=h.host && h.port?endpoint({host:h.host,port:h.port}):h.host
  if (h.label) body.append(el('h3','endpoint',h.label))
  if (address && address!==h.label) body.append(el('bdi','endpoint',address))
  body.append(el('strong','',readOnlyReason(h.reason)),el('p','muted',t(
    '这台主机已同步。请在桌面端核对配置，移动端不会尝试直连或修改原记录。',
    'This host has synced. Review its settings on desktop. Mobile leaves the record intact and will not connect directly.')))
}

function reviewReadOnly(rows:ReadOnlyHost[]) {
  if (rows.length===1) return showReadOnly(rows[0])
  const {body}=sheet(t('只读主机','Read-only hosts'),'host-options')
  for (const h of rows) body.append(button((h.label || h.host || t('主机','Host'))+' · '+readOnlyReason(h.reason),
    AlertCircle,()=>showReadOnly(h),'host-option'))
}

function problem(error:string) {
  switch (error) {
    case 'stale':return t('记录已变化，请刷新后再核对。','Record changed. Refresh and review it again.')
    case 'sessions':return t('请先关闭所有会话标签，再切换资料库或账号。','Close all session tabs before switching libraries or accounts.')
    case 'browser':return t('无法打开登录页，请检查默认浏览器。','Could not open sign-in. Check your default browser.')
    case 'account':return t('此服务已绑定其他账号，请使用原账号或更换服务地址。','Use the original account for this server or change servers.')
    case 'invalid':return t('无法使用此地址，请核对同步服务地址。','Check the sync server URL.')
    case 'revoked':return t('登录已失效或设备已被撤销，请重新登录或联系管理员。','Session expired or device revoked. Sign in again or contact your administrator.')
    case 'timeout':return t('登录超时，请重新打开浏览器登录。','Sign-in timed out. Try signing in again.')
    case 'cancelled':return t('已取消，请刷新确认当前状态。','Cancelled. Refresh to check the latest state.')
    case 'approval':return t('设备状态或配对码已变化，请刷新设备列表。','Device status or pairing code changed. Refresh the device list.')
    case 'port':return t('回调端口被占用，请检查端口或使用自动分配。','Callback port in use. Check the port or use automatic selection.')
    case 'recovery':return t('未能恢复，请核对恢复码及网络。','Recovery failed. Check the code and your connection.')
    case 'storage':return t('无法打开账号库，请解锁设备并检查存储空间。','Cannot open the account library. Unlock the device and check storage.')
    case 'network':return t('与同步服务的连接中断，请检查网络和服务地址。','Connection interrupted. Check your network and server address.')
    case 'networkTimeout':return t('同步服务响应超时，请检查网络后重试。','Request timed out. Check your connection and retry.')
    case 'serverBusy':return t('请求过于频繁，请稍后重试。','Too many requests. Please try again later.')
    case 'serverError':return t('同步服务暂时不可用，请稍后重试。','The sync service is unavailable. Try again later.')
    case 'serverResponse':return t('服务返回异常，请核对服务地址、版本和反向代理配置。','Unexpected response. Check the server URL, version and reverse proxy.')
    case 'records':return t('部分账号记录无法读取。原资料已保留，请在桌面端核对记录和设备授权。','Some records could not be read. Your data is kept. Check records and device access on desktop.')
    case 'concurrent':return t('其他设备正在更新资料，请稍后重试。','Another device is updating records. Try again shortly.')
    case 'tls':return t('无法建立安全连接，请检查设备时间和服务证书。','Could not establish a secure connection. Check the device clock and server certificate.')
    default:return t('未能完成操作，请刷新重试。','Could not complete this action. Refresh and try again.')
  }
}

function status() {
  if (syncing) return t('正在同步','Syncing')
  if (syncError) return t('需要检查','Needs attention')
  if (!account?.loggedIn) return t('仅本机','This device')
  if (!account.approved) return t('等待批准','Awaiting approval')
  if (!inCloud) return t('已暂停','Paused')
  if (account.conflicts) return t('有冲突','Conflicts')
  if (account.pending) return t('待上传 ','Pending · ')+account.pending
  return account.lastSync?t('已同步','Synced'):t('账号资料','Account library')
}

function stamp(time?:number|null) {
  return time ? new Date(time*1000).toLocaleString(zh?'zh-CN':'en') : t('暂无记录','No activity yet')
}

function paint(b:HTMLButtonElement) {
  const alert=!!syncError || !!account?.conflicts
  b.classList.toggle('attention',alert)
  b.classList.toggle('connected',inCloud && !alert)
  const glyph=icon(syncing?RefreshCw:alert?CloudOff:Cloud,22)
  b.title=title()+' · '+status()
  b.setAttribute('aria-label',b.title)
  if (b.classList.contains('solo')) b.replaceChildren(glyph)
  else b.replaceChildren(glyph,title(),el('span','cut',status()),icon(ChevronRight))
}

export function syncButton(compact=false) {
  const b=button('',null,openSync,(compact?'solo':'pref')+' sync-open')
  paint(b)
  return b
}

export function syncChanged() {
  document.querySelectorAll<HTMLButtonElement>('.sync-open').forEach(paint)
  refresh?.()
}

function serverUrl(input:HTMLInputElement) {
  const value=input.value.trim()
  let address:URL|undefined
  try {address=new URL(value)} catch {}
  if (!address || address.port==='0' || address.href.length>2048 || address.username || address.password || address.search || address.hash ||
      !/^https?:\/\//i.test(value) || /[\s\\?#]/.test(value) ||
      !(address.protocol==='https:' || (address.protocol==='http:' &&
        ['localhost','127.0.0.1','[::1]'].includes(address.hostname)))) {
    input.focus()
    toast(t('请输入完整 HTTPS 服务地址，不含账号、参数或片段。','Enter an HTTPS URL without credentials, query or fragment.'))
    return
  }
  return address.href.replace(/\/+$/,'')
}

function resetServer(input:HTMLInputElement) {
  const reset=button(t('恢复默认地址','Restore default URL'),RefreshCw,()=>{
    if (account?.defaultServer) input.value=account.defaultServer
  },'sync-reset')
  reset.hidden=!account?.defaultServer
  return reset
}

function serverEditor() {
  const {body,foot,close}=sheet(t('同步服务地址','Sync server URL'),'sync-server-editor')
  const url=field('https://sync.example.org',account?.server || account?.defaultServer,2048,'url')
  url.className='sync-server'
  const form=el('form','fields',
    el('label','',t('服务地址','Server URL'),url),resetServer(url),
    el('p','muted',t('各服务使用独立的账号资料库。切换后需要重新登录，原服务的凭据不会发送到新地址。',
      'Servers use separate libraries. Sign in again after switching. Credentials from the current server stay with it.')))
  body.append(form)
  form.onsubmit=e=>{
    e.preventDefault()
    const server=serverUrl(url)
    if (!server) return
    if (server===account?.server) return close()
    if (account?.pending || account?.conflicts)
      return toast(t('请先完成同步并处理冲突，再切换服务。','Sync pending edits and resolve conflicts before switching.'))
    const change=async()=>{
      close()
      draft=undefined
      if (account?.loggedIn && !await syncAction('logout')) return
      await syncAction('switchServer',{server})
    }
    if (account?.loggedIn) confirmAction(t('退出并切换服务？','Sign out and switch servers?'),
      t('原账号资料会保留。下一次登录将使用 ','Your original library will be kept. Your next sign-in will use ')+server,
      t('退出并切换','Sign out & switch'),()=>void change())
    else void change()
  }
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),
    button(t('保存地址','Save URL'),null,()=>form.requestSubmit(),'primary'))
}

function login(body:HTMLElement,foot:HTMLElement) {
  const url=field('https://sync.example.org',draft?.server ?? (account?.server || account?.defaultServer),2048,'url')
  url.className='sync-server'
  url.readOnly=!!account?.loggedIn
  const device=field(t('设备名称','Device name'),draft?.name ?? (account?.server && account.name?account.name:
    /android/i.test(navigator.userAgent)?'Android':/ipad|macintosh/i.test(navigator.userAgent)?'iPad':'iPhone'),60)
  device.className='sync-name'
  const port=field(t('自动','Automatic'),draft?.port,5)
  port.inputMode='numeric'
  const advanced=el('details','sync-port',
    el('summary','',t('固定回调端口（可选）','Fixed callback port (optional)')),
    el('label','',t('仅当服务要求固定端口时填写','Only for providers requiring a fixed port'),port))
  advanced.open=!!port.value
  const actions=el('div','sync-url-actions',resetServer(url),
    button(t('保存地址','Save URL'),null,async()=>{
      const server=serverUrl(url)
      if (!server) return
      draft={server,name:device.value,port:port.value}
      if (await syncAction('switchServer',{server})) toast(t('服务地址已保存','Server URL saved'))
    },'sync-save-url'))
  actions.hidden=!!account?.loggedIn || !account?.defaultServer
  const form=el('form','fields',
    el('label','',t('TermFerry 服务地址','TermFerry server'),url),actions,
    el('label','',t('这台设备','This device'),device),advanced)
  const submit=button(t('在浏览器登录','Sign in via browser'),Cloud,()=>form.requestSubmit(),'primary sync-login')
  form.onsubmit=async e=>{
    e.preventDefault()
    const server=serverUrl(url)
    if (!server) return
    const name=device.value.trim()
    if (!name || new TextEncoder().encode(name).length>100) {
      device.focus()
      return toast(t('设备名称需为 1 至 100 字节。','Enter a device name of 1 to 100 bytes.'))
    }
    if (port.value && (!/^\d+$/.test(port.value) || Number(port.value)<1024 || Number(port.value)>65535)) {
      advanced.open=true
      port.focus()
      return toast(t('端口范围为 1024 至 65535。','Choose a port from 1024 to 65535.'))
    }
    draft={server,name,port:port.value}
    if (account?.server && account.server!==server && !await syncAction('switchServer',{server})) return
    void syncAction('login',{server,name,port:Number(port.value)})
  }
  body.append(el('p','muted',t('连接桌面端使用的自建服务。授权后切到账号资料，本机主机和片段不会自动上传。',
    'Connect to your desktop’s self-hosted server. Approval opens a separate library. Local hosts and snippets stay on this device.')),
    form,el('p','muted',t('只登录可信服务。托管服务可解密同步的密码和密钥。每个服务地址使用独立的账号资料库。',
    'Use a trusted server. Managed servers can decrypt synced passwords and keys. Each server uses a separate account library.')))
  foot.append(submit)
}

function recovery() {
  const {body,foot,close,dialog}=sheet(t('使用离线恢复码','Use recovery code'),'recovery-form')
  const input=field('TF1-…','',64,'password')
  body.append(el('p','muted',t('仅输入同一账号可信设备生成的恢复码。','Use a code from a trusted device on this account.')),input)
  foot.append(button(t('恢复','Recover'),KeyRound,()=>{
    const code=input.value.trim()
    if (!/^TF1-[A-Za-z0-9_-]{43}$/.test(code)) return toast(t('恢复码格式错误','Invalid recovery code'))
    input.value=''
    close()
    void syncAction('recover',{code})
  },'primary'))
  dialog.addEventListener('close',()=>{input.value=''})
}

function deviceRow(d:SyncDevice) {
  const self=d.id===account?.deviceId
  const row=el('div','sync-device',
    el('strong','',d.name+(self?t(' · 本机',' · This device'):'')),
    el('bdi','muted',[d.platform,d.version,d.id.slice(0,8)].filter(Boolean).join(' · ')),
    el('small','muted',(d.revoked?t('已撤销','Revoked'):d.approved?t('已批准','Approved'):t('待批准','Pending'))+' · '+stamp(d.lastActive)))
  if (self || d.revoked) return row
  if (!d.approved && !account?.delegated && !account?.managed) {
    row.append(el('code','fingerprint',d.pairing),button(t('核对并批准','Review & approve'),UserCheck,()=>{
      const {body,foot,close}=sheet(t('核对新设备','Verify new device'),'approve-device')
      const code=field(t('新设备上的 16 位配对码','16-character pairing code'),'',24)
      body.append(el('strong','',d.name),el('p','muted',t('请从新设备读取完整配对码。批准后此设备可解密账号资料。','Read the full pairing code on the new device. Approval grants access to the decrypted account library.')),code)
      foot.append(button(t('批准设备','Approve device'),ShieldCheck,()=>{
        const pairing=code.value.trim().toUpperCase().replace(/[- ]/g,'')
        if (pairing!==d.pairing || !/^[0-9A-F]{16}$/.test(pairing)) return toast(t('配对码不匹配','Pairing code does not match'))
        close()
        void syncAction('approve',{id:d.id,pairing})
      },'primary'))
    },'subtle'))
  }
  row.append(button(t('撤销设备','Revoke device'),Unplug,()=>{
    confirmAction(t('撤销设备？','Revoke this device?'),d.name+' · '+d.id.slice(0,8)+'\n'+
      t('此设备将无法再次注册。已下载的数据无法远程擦除。','It cannot register again. Data already downloaded cannot be erased remotely.'),
      t('撤销','Revoke'),()=>void syncAction('revoke',{id:d.id}))
  },'red'))
  return row
}

function reviewVersions() {
  const {body,close}=sheet(t('处理同步冲突','Review sync conflicts'),'sync-sheet sync-review')
  const generation=account!.generation
  const names:Record<string,string>={
    host:t('主机','Host'),group:t('分组','Group'),snippet:t('片段','Snippet'),
    identity:t('身份','Identity'),forward:t('转发','Forward'),pin:t('主机指纹','Host key'),
  }
  const version=(v:Version)=>v?[names[v.kind] ?? t('其他','Other'),v.label].filter(Boolean).join(' · '):t('已删除','Deleted')
  body.append(el('p','muted',t('先核对内容，再决定是否采用服务器版本。指纹变更会改变账号对主机的信任，请通过独立渠道确认。',
    'Review each record first. A different host key changes which host your account trusts. Verify it independently.')))
  for (const c of account?.review ?? []) {
    const item=el('section','sync-device',el('code','',c.id.slice(0,8)),
      el('p','',t('本机 · ','Device · ')+version(c.local)),
      el('p','',t('服务器 · ','Server · ')+version(c.remote)))
    item.append(button(t('采用服务器版本','Use server version'),null,()=>{
      confirmAction(t('替换这一条记录？','Replace this record?'),
        t('会丢弃此设备上这条记录的不同版本，无法撤销。','The differing version on this device will be discarded permanently.'),
        t('替换','Replace'),()=>{close();void syncAction('acceptRemote',{id:c.id,generation})})
    },'subtle'))
    body.append(item)
  }
}

function openSync() {
  const {body,foot,dialog}=sheet(title(),'sync-sheet')
  let devices=false
  function progress(run:HTMLButtonElement) {
    run.disabled=true
    run.replaceChildren(el('span','spinner'),t('正在同步…','Syncing…'))
    foot.prepend(button(t('取消','Cancel'),null,stopSync,'subtle sync-stop'))
  }
  function render() {
    if (!dialog.open) return
    const quiet=automatic && !!account?.loggedIn && !devices
    dialog.toggleAttribute('data-auto-sync',!!account?.loggedIn && !devices)
    dialog.setAttribute('aria-busy',String(!!syncing))
    body.inert=quiet
    if (quiet && body.querySelector('.sync-summary')) {
      const run=foot.querySelector<HTMLButtonElement>('.sync-run')
      if (run && !run.disabled) progress(run)
      return
    }
    const top=body.scrollTop
    fill(quiet)
    if (!syncing || quiet) body.scrollTop=top
  }
  function fill(quiet:boolean) {
    body.replaceChildren()
    foot.replaceChildren()
    if (syncing && !quiet) {
      body.append(el('div','working',el('span','spinner'),syncing==='login'?
        t('请在浏览器完成登录后返回 TermFerry。','Finish signing in in your browser, then return to TermFerry.'):
        t('正在更新账号资料…','Updating account…')))
      foot.append(button(t('取消','Cancel'),null,stopSync,'subtle sync-stop'))
      return
    }
    const fault=devices?deviceError:syncError
    if (fault) {
      const message=devices?t('设备管理 · ','Devices · ')+problem(fault):problem(fault)
      const alert=el('div','sync-error',icon(AlertCircle),el('p','',message))
      alert.role='alert'
      body.append(alert)
    }
    const a=account
    if (!a) {
      foot.append(button(t('重试','Retry'),RefreshCw,()=>void syncAction('status'),'primary'))
      return
    }
    if (!a.loggedIn) return login(body,foot)
    const summary=el('section','sync-summary',
      el('span','sync-symbol',icon(a.approved?Cloud:Smartphone,25)),
      el('div','lines',el('strong','',a.name),el('bdi','',a.server),
        el('small','',a.managed?t('托管账号','Managed account'):t('设备配对','Device pairing'))))
    if (a.defaultServer) summary.append(button(t('修改服务地址','Change server URL'),ServerCog,serverEditor,'solo sync-edit-url'))
    const logout=button(t('退出登录','Sign out'),LogOut,()=>{
      confirmAction(t('退出账号？','Sign out?'),
        (a.pending?t('还有未上传的更改。','There are pending changes. '):'')+
        t('将切回本机资料，加密缓存和账号绑定保留。重新登录原账号后可继续。','Returns to local records. The encrypted cache and account link remain. Sign back in with the same account to continue.'),
        t('退出登录','Sign out'),()=>void syncAction('logout'))
    },'red sync-logout')
    const run=button(a.approved?t('立即同步','Sync now'):t('刷新授权','Refresh status'),RefreshCw,()=>{
      devices=false
      void syncAction('run')
    },'primary sync-run')
    if (quiet) progress(run)
    body.append(summary)
    if (!a.approved) {
      const code=el('code','fingerprint sync-pairing',a.pairing || '')
      body.append(el('h3','',t('等待设备批准','Waiting for device approval')),code,
        el('p','muted',a.managed?
          t('在网页的设备管理中核对配对码并授权，再重新登录。','Verify this code in web device management, authorize the device, then sign in again.'):
          t('在已信任的设备上核对完整配对码并批准，再刷新授权。申请超过 15 分钟请重新登录。',
            'Compare the full code on a trusted device and approve, then refresh. Sign in again if the request is over 15 minutes old.')),
        button(t('重新登录','Sign in again'),null,()=>{body.replaceChildren();foot.replaceChildren();login(body,foot)},'subtle'),
        button(t('使用恢复码','Use recovery code'),KeyRound,recovery,'subtle sync-recover'),logout)
      foot.append(run)
      return
    }
    if (devices) {
      body.append(el('h3','',t('账号设备','Account devices')),...(a.devices ?? []).map(deviceRow))
      foot.append(button(t('返回','Back'),null,()=>{devices=false;render()},'subtle'),
        button(t('刷新','Refresh'),RefreshCw,()=>void syncAction('devices'),'primary'))
      return
    }
    draft=undefined
    const data=a.data!
    const readOnly=a.readOnlyHosts ?? []
    const counts=el('div','sync-numbers')
    for (const [label,value] of [[t('主机','Hosts'),data.hosts.length+readOnly.length],[t('片段','Snippets'),data.snippets.length],
      [t('待上传','Pending'),a.pending ?? 0]] as const) counts.append(el('div','',el('strong','',String(value)),el('small','',label)))
    body.append(counts,el('div','sync-detail',el('strong','',status()),
      el('p','muted',t('最近同步 · ','Last sync · ')+stamp(a.lastSync))))
    if (a.identityList && a.knownHosts) {
      const keys=a.identityList.filter(i=>i.kind==='key' && i.available).length
      body.append(el('div','sync-credentials',
        el('span','',icon(KeyRound,17),t('身份 ','Identities ')+a.identityList.length+t('（含私钥 ',' (keys ')+keys+t('）',')')),
        el('span','',icon(ShieldCheck,17),t('主机指纹 ','Host keys ')+a.knownHosts.length)))
    }
    if (a.conflicts) body.append(button(t('检查同步冲突 · ','Review conflicts · ')+a.conflicts,AlertCircle,reviewVersions,'sync-error sync-conflicts'))
    if (syncError && inCloud) body.append(el('p','muted',t(
      '正在显示本机缓存。已保存的更改会保留，前台将自动重试。','Showing cached data. Saved edits are kept and sync will retry in the foreground.')))
    if (readOnly.length) body.append(button(
      t(readOnly.length+' 台只读主机',readOnly.length+' read-only '+(readOnly.length===1?'host':'hosts'))+
      ' · '+(readOnly.length===1?readOnlyReason(readOnly[0].reason):t('查看原因','Review')),
      AlertCircle,()=>reviewReadOnly(readOnly),'subtle sync-readonly'))
    const hidden=(a.skipped ?? 0)-readOnly.length
    if (hidden>0) body.append(el('p','muted sync-skipped',t(
      '另有 '+hidden+(hidden===a.skippedSnippets?' 条片段':' 条记录')+'暂不支持在移动端编辑，原记录已保留。可在桌面端查看。',
      'Kept on the account for desktop use · '+hidden)))
    const switcher=el('div','segmented',
      button(t('本机资料','Local'),HardDrive,()=>void syncAction('local'),'sync-local'),
      button(t('账号资料','Account'),Cloud,()=>void syncAction('cloud'),'sync-cloud'))
    switcher.children[Number(inCloud)].setAttribute('aria-pressed','true')
    body.append(switcher,el('p','muted',inCloud?
      t('前台自动同步。直连主机指纹与账号共享。收藏、跳板路径指纹、会话记录和设备密钥只留在本机。','Direct host keys sync with your account in the foreground. Favorites, jump-route keys, history and device keys stay here.'):
      t('正在使用本机资料，自动同步已暂停。切换到「账号资料」可查看已同步的主机。','Sync is paused for this device. Select Account to see your synced hosts.')))
    const tools=el('div','sync-tools')
    if (inCloud && (local.hosts.length || local.snippets.length)) {
      tools.append(button(t('从本机复制到账号','Copy local records to account'),CloudUpload,
        ()=>copyLocal(local,()=>{render();void syncAction('run')}),'sync-copy-open'))
    }
    tools.append(button(t('管理设备','Manage devices'),Laptop,()=>{
      devices=true
      void syncAction('devices')
    },'sync-devices'))
    if (!a.delegated) tools.append(button(t('查看离线恢复码','View recovery code'),KeyRound,()=>{
      void request('sync',{action:'recovery',language:zh?'zh':'en'}).catch(()=>toast(t('无法查看恢复码。','Recovery code unavailable.')))
    },'sync-recovery'))
    else tools.append(button(t('使用恢复码','Use recovery code'),KeyRound,recovery,'sync-recover'))
    tools.append(logout)
    body.append(tools)
    foot.append(run)
  }
  refresh=render
  dialog.addEventListener('close',()=>{
    if (refresh===render) refresh=undefined
    if (syncing==='login') stopSync()
  })
  if (!account && !syncing) void syncAction('status')
  else {render();refreshIfStale()}
}
