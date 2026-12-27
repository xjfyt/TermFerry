import { request } from './bridge'
import { type Host, endpoint, pinKey } from './model'
import { identities } from './identities'
import { account, inCloud, prefs, trustedKey } from './store'
import { identityCaption, identityUnavailable, linkedLogin } from './cloud-login'
import { button, confirmAction, el, field, icon, t, toast } from './ui'
import { Cloud, MessageSquareLock, KeyRound, LockKeyhole, ShieldCheck, ShieldX } from 'lucide'

type Secret = { password:string } | { privateKey:string; passphrase?:string }
export type Login = { mode:'saved' } | { mode:'cloud'; hostId:string; generation:number; identityId?:string } | { mode:'interactive' } | { mode:'identity'; keyId:string }
  | { mode:'manual'; secret:Secret; remember:boolean }
type StoredKind='password'|'key'
const generation=new Map<string,number>()

export function sameLogin(a:Host,b:Host) {
  return a.id===b.id && a.jumpId===b.jumpId && a.host===b.host && a.port===b.port && a.username===b.username
}

function eligible(host:Host,fingerprint:string) {
  return trustedKey(pinKey(host))===fingerprint && prefs.hosts.some(h=>sameLogin(host,h))
}

export async function storedKind(slot:string):Promise<StoredKind|null> {
  if (inCloud) return null
  const {kind}=await request('vaultInfo',{slot})
  return kind==='password' || kind==='key' ? kind : null
}

// Invalidate a pending login before changing/removing a host or its trust record.
// Only a successful, explicitly opted-in login may later write a new credential.
export async function forget(host:Host) {
  if (inCloud || !/^[0-9a-f]{32}$/.test(host.id)) return true
  generation.set(host.id,(generation.get(host.id) ?? 0)+1)
  try {
    await request('vaultDelete',{slot:host.id})
    return true
  } catch {
    toast(t('未能清除设备上的凭据，请解锁设备后重试。','Could not remove the credential. Unlock your device and try again.'))
    return false
  }
}

export function saveAfterLogin(host:Host,fingerprint:string,secret:Secret) {
  const slot=host.id
  const atStart=generation.get(slot)
  return async()=>{
    if (inCloud || generation.get(slot)!==atStart || !eligible(host,fingerprint)) return
    try {
      await request('vaultSave',{slot,host:host.host,port:host.port,username:host.username,fingerprint,...secret})
    } catch {
      toast(t('连接已建立，但凭据未能保存。','Connected, but the credential could not be saved.'))
    }
  }
}

interface Prompt {
  dialog:HTMLDialogElement
  body:HTMLElement
  foot:HTMLElement
  cancel:HTMLButtonElement
  host:Host
  route?:string
  fingerprint:string
  start:(host:Host,login:Login)=>void
}

export async function promptLogin({dialog,body,foot,cancel,host,route,fingerprint,start}:Prompt) {
  if (!dialog.open) return
  const canUse=inCloud && !host.jumpId && eligible(host,fingerprint)
  const linked=canUse && host.username && account?.identities?.[host.id]
  const identity=linkedLogin(host)
  const choices=canUse?account?.identityList?.filter(i=>i.available) ?? []:[]
  const cloud=el('select','cloud-choice')
  if (linked || !identity?.available) cloud.append(new Option(linked?
    t('主机关联身份','Linked identity'):t('选择同步身份','Select a synced identity'),''))
  for (const i of choices) cloud.append(new Option(identityCaption(i),i.id))
  if (!linked && identity?.available) cloud.value=identity.id
  const canStore=!inCloud && eligible(host,fingerprint) && /^[0-9a-f]{32}$/.test(host.id)
  let stored:StoredKind|null=null
  let unavailable=false
  if (canStore) {
    body.replaceChildren(el('div','working',el('span','spinner'),t('正在检查本机凭据…','Checking this device…')))
    foot.replaceChildren(cancel)
    try { stored=await storedKind(host.id) } catch { unavailable=true }
    if (!dialog.open) return
  }
  const select=el('select','identity-select')
  select.append(new Option(t('手动输入私钥','Enter key manually'),''))
  const manual=el('div','fields')
  const identityInfo=el('code','fingerprint')
  const source=el('label','',t('密钥来源','Key source'),select)
  source.hidden=true
  const publicInfo=new Map<string,string>()
  // A preference is never a sign-in gesture. Preselect a reference only for
  // the current, trusted local record, and always require a separate tap.
  const preferred=!inCloud?prefs.hosts.find(row=>sameLogin(row,host))?.options:undefined
  const keyId=canStore && preferred?.auth==='key'?preferred.keyId:undefined
  const currentKey=()=>!inCloud && keyId && eligible(host,fingerprint) &&
    prefs.hosts.some(row=>sameLogin(row,host) && row.options?.auth==='key' && row.options.keyId===keyId)
  let automatic=!!keyId
  const pending=new Option(t('正在读取密钥…','Loading key…'),'pending')
  if (keyId) {
    pending.disabled=true
    select.append(pending)
    select.value=pending.value
    source.hidden=false
  }
  function clearPreferredKey() {
    if (!automatic) return
    automatic=false
    pending.remove()
    select.value=''
  }
  let listed=false
  function listKeys() {
    if (listed) return
    listed=true
    void identities().catch(()=>{
      listed=false
      if (dialog.open) toast(t('无法读取本机密钥，可以手动输入。','Cannot list device keys. Enter a key manually.'))
      return []
    }).then(keys=>{
      if (!dialog.open) return
      for (const item of keys) {
        select.append(new Option(item.name+' · '+item.fingerprint.slice(7,15),item.keyId))
        publicInfo.set(item.keyId,item.fingerprint)
      }
      if (keys.length) source.hidden=false
      if (automatic && keyId) {
        if (currentKey() && publicInfo.has(keyId)) {
          select.value=keyId
          pending.remove()
        } else pending.text=t('原密钥不可用，请重新选择','Key unavailable. Choose another.')
        update()
      }
    })
  }
  const name=field(t('用户名','Username'),host.username,128)
  const password=field(t('输入密码','Enter password'),'',8192,'password')
  const key=el('textarea','key')
  key.spellcheck=false
  key.autocapitalize='off'
  key.autocomplete='off'
  key.placeholder='-----BEGIN OPENSSH PRIVATE KEY-----'
  key.maxLength=128*1024
  const pass=field(t('可选','Optional'),'',8192,'password')
  const form=el('form','fields')
  const fields=el('div','fields')
  const remember=el('input')
  remember.type='checkbox'
  const rememberText=el('span')
  const option=el('label','remember-login',remember,rememberText)
  const note=el('p','muted')
  const actions=el('div','segmented')
  const cloudBtn=button(t('同步','Synced'),Cloud,()=>mode('cloud'),'use-cloud')
  if (linked || choices.length) actions.append(cloudBtn)
  const savedBtn=button(t('已保存','Saved'),ShieldCheck,()=>mode('saved'))
  const pwdBtn=button(t('密码','Password'),LockKeyhole,()=>mode('password'))
  const interactive=button(t('交互','Interactive'),MessageSquareLock,()=>mode('interactive'),'interactive')
  const keyBtn=button(t('私钥','Key'),KeyRound,()=>mode('key'))
  if (stored) actions.append(savedBtn)
  actions.append(pwdBtn,interactive,keyBtn)
  manual.append(el('label','',t('私钥内容','Private key'),key),el('label','',t('密钥口令','Passphrase'),pass))
  const submit=button(t('连接','Connect'),null,()=>form.requestSubmit(),'primary')
  let choice:'cloud'|'password'|'key'|'saved'|'interactive'
  function update() {
    const fromList=choice==='key' && !!select.value
    submit.disabled=fromList && !publicInfo.has(select.value)
    manual.hidden=fromList
    identityInfo.hidden=!fromList || submit.disabled
    identityInfo.textContent=publicInfo.get(select.value) ?? ''
    const visible=canStore && !unavailable && (choice==='password' || (choice==='key' && !fromList)) && name.value.trim()===host.username
    option.hidden=!visible
    if (!visible) remember.checked=false
    rememberText.textContent=stored?t('登录成功后替换本机凭据','Replace saved login after sign-in'):
      t('登录成功后在本机保存','Save on this device after sign-in')
    note.hidden=choice==='cloud' || choice==='saved' || choice==='interactive' || fromList
    if (inCloud && !host.jumpId && account?.hostMeta?.[host.id]?.identityId && !identity?.available)
      note.textContent=identityUnavailable(identity)
    else if (inCloud) note.textContent=t('手动输入仅用于这次登录，不会更改账号身份。','Manual credentials are used once and do not change the synced identity.')
    else if (unavailable) note.textContent=t('本机凭据暂不可用。可以仅登录本次。','Saved login unavailable. You can sign in just this once.')
    else if (visible && remember.checked) note.textContent=choice==='key'?
      t('设备将保护这份私钥和口令。仅用于这台主机和当前用户名。','The protected key and passphrase are tied to this host and username.'):
      t('设备将保护这个密码。仅用于这台主机和当前用户名。','The protected password is tied to this host and username.')
    else if (visible) note.textContent=stored?
      t('本次输入不会替换已保存的凭据。','This sign-in leaves the saved login unchanged.'):
      t('默认仅用于本次登录。','Use once unless you choose to save.')
    else note.textContent=t('仅本次登录。保存主机并信任指纹后，可记住该主机用户名的凭据。',
      'One-time login. To remember credentials, use the saved username and trust the host key.')
  }
  select.onchange=()=>{automatic=false;pending.remove();update()}
  name.oninput=()=>{clearPreferredKey();update()}
  remember.onchange=update
  function mode(next:typeof choice) {
    if (next!=='key') clearPreferredKey()
    choice=next
    remember.checked=false
    name.readOnly=choice==='saved' || (choice==='cloud' && !!linked && !cloud.value)
    cloudBtn.setAttribute('aria-pressed',String(choice==='cloud'))
    if (name.readOnly) name.value=host.username
    savedBtn.setAttribute('aria-pressed',String(choice==='saved'))
    pwdBtn.setAttribute('aria-pressed',String(choice==='password'))
    interactive.setAttribute('aria-pressed',String(choice==='interactive'))
    keyBtn.setAttribute('aria-pressed',String(choice==='key'))
    if (choice==='cloud') {
      const hint=el('p','muted')
      cloud.onchange=()=>{
        const item=choices.find(i=>i.id===cloud.value)
        name.readOnly=!item && !!linked
        if (item?.username) name.value=item.username
        else if (name.readOnly) name.value=host.username
        hint.textContent=item?t('仅本次使用。可在编辑主机时关联此身份。','Use once. Link this identity in Edit host to keep it.'):
          linked?((identity?.label?identity.label+' · ':'')+(linked==='key'?t('使用此主机的同步私钥','Use this host’s synced key'):
            t('使用此主机的同步密码','Use this host’s synced password'))):
            t('选择一个身份，再核对登录用户名。','Choose a login and check its username.')
      }
      fields.replaceChildren()
      if (choices.length) fields.append(el('label','',t('同步身份','Synced identity'),cloud))
      fields.append(hint)
      cloud.dispatchEvent(new Event('change'))
    } else if (choice==='saved') {
      fields.replaceChildren(el('div','saved-hint',icon(ShieldCheck,23),
        el('span','',stored==='key'?t('使用本机保存的私钥','Use the key saved on this device'):
          t('使用本机保存的密码','Use the password saved on this device'))))
    } else if (choice==='key') {
      fields.replaceChildren(source,identityInfo,manual)
      listKeys()
    } else if (choice==='interactive') {
      fields.replaceChildren(el('p','muted',t('连接后按服务器提示输入密码、验证码等。回答仅用于本次认证。','Follow server prompts for passwords or codes. Answers are used for this sign-in only.')))
    } else fields.replaceChildren(el('label','',t('密码','Password'),password))
    update()
  }
  mode(linked || (canUse && identity?.available)?'cloud':
    preferred?.auth==='key'?'key':preferred?.auth==='interactive'?'interactive':
    stored && (!preferred?.auth || preferred.auth===stored)?'saved':
    identity?.kind==='interactive'?'interactive':'password')
  const hidden=el('button')
  hidden.hidden=true
  hidden.type='submit'
  form.append(el('label','',t('用户名','Username'),name),actions,fields,option,note,hidden)
  const clear=()=>{password.value='';key.value='';pass.value=''}
  dialog.addEventListener('close',clear)
  form.onsubmit=e=>{
    e.preventDefault()
    if (!dialog.open || submit.disabled) return
    const username=name.value.trim()
    if (choice==='cloud' && !linked && !cloud.value) return cloud.focus()
    if (!username) return name.focus()
    if (choice==='key' && !select.value && !key.value.trim()) return key.focus()
    if (choice==='password' && !password.value) return password.focus()
    const target={...host,username}
    if (dialog.dataset.stale) return toast(t('主机资料已更新，请重新连接。','Host details changed. Reconnect from Hosts.'))
    if (choice==='key' && automatic && (!currentKey() || !sameLogin(target,host) || select.value!==keyId)) {
      clearPreferredKey()
      update()
      return toast(t('主机资料已变化，请重新选择密钥。','Host details changed. Choose the key again.'))
    }
    if ((choice==='saved' || choice==='cloud') && !eligible(choice==='cloud' && cloud.value?host:target,fingerprint)) {
      mode('password')
      return toast(t('主机资料已变化，请重新输入。','Host details changed. Enter your credentials again.'))
    }
    const login:Login=choice==='cloud'?{mode:'cloud',hostId:host.id,identityId:cloud.value || undefined,generation:account!.generation}:
      choice==='saved'?{mode:'saved'}:
      choice==='interactive'?{mode:'interactive'}:
      choice==='key' && select.value?{mode:'identity',keyId:select.value}:{
      mode:'manual',remember:remember.checked && eligible(target,fingerprint),
      secret:choice==='key'?{privateKey:key.value,passphrase:pass.value || undefined}:{password:password.value}
    }
    submit.disabled=true
    clear()
    dialog.close()
    start(target,login)
  }
  body.replaceChildren(el('bdi','endpoint',route || endpoint(host)),form)
  foot.replaceChildren(cancel,submit)
  body.scrollTop=0
}

export function removeLoginAction(host:Host,onRemove:()=>void) {
  return button(t('移除本机凭据','Forget saved login'),ShieldX,()=>{
    confirmAction(t('移除本机凭据？','Forget saved login?'),host.username+'@'+endpoint(host),
      t('移除','Forget'),async()=>{if (await forget(host)) onRemove()})
  },'red forget-login')
}
