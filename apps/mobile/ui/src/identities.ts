import {
  ArrowDownToLine, ChevronRight, CircleAlert, Cloud, Copy, KeyRound, LockKeyhole,
  MessageSquareLock, Plus, RefreshCw, Search, Server, Smartphone, Trash2,
} from 'lucide'
import { identifier, request } from './bridge'
import { type Host, endpoint } from './model'
import { type CloudIdentity, account, inCloud, prefs } from './store'
import { syncButton } from './sync'
import { button, confirmAction, el, field, icon, sheet, t, toast } from './ui'
import './identities.css'

export interface Identity {
  keyId:string
  name:string
  publicKey:string
  fingerprint:string
}

// Keep this collection separate from preferences. Only public metadata can
// travel from the native vault to a list, a picker or the clipboard.
export async function identities():Promise<Identity[]> {
  const {identities}=await request('identityList')
  if (!Array.isArray(identities)) throw Error('storage')
  return identities.map(({keyId,name,publicKey,fingerprint})=>({keyId,name,publicKey,fingerprint}))
    .sort((a,b)=>a.name.localeCompare(b.name))
}

const unavailable=()=>t('无法访问设备密钥，请解锁设备并重试。','Cannot access device keys. Unlock your device and try again.')

function showPublicKey(value:string,body:HTMLElement,foot:HTMLElement) {
  const key=el('textarea','public-key')
  key.readOnly=true
  key.value=value
  key.setAttribute('aria-label',t('公钥','Public key'))
  body.append(el('label','',t('公钥','Public key'),key))
  foot.append(button(t('复制公钥','Copy public key'),Copy,()=>{
    key.focus()
    key.select()
    try {
      if (document.execCommand('copy')) return toast(t('公钥已复制','Public key copied'))
    } catch { /* Native selection is also available on mobile. */ }
    toast(t('请长按公钥并选择复制。','Long press the public key to copy it.'))
  },'primary'))
}

function details(item:Identity,refresh:()=>void) {
  const {body,foot,close}=sheet(item.name,'identity-detail')
  const remove=button(t('删除密钥','Delete key'),Trash2,()=>{
    confirmAction(t('从设备删除密钥？','Delete this device key?'),
      item.name+t(' · 所有使用它的主机都将无法再通过这把密钥登录。若它是唯一登录方式，请先添加备用方式。',
        ' · This removes the key for all hosts. Set up another sign-in method first if this is your only key.'),
      t('删除','Delete'),async()=>{
        remove.disabled=true
        try {
          await request('identityDelete',{keyId:item.keyId})
          close()
          refresh()
        } catch {remove.disabled=false;toast(unavailable())}
      })
  },'solo red push')
  const fields=el('div','fields',el('label','',t('指纹','Fingerprint'),el('code','fingerprint',item.fingerprint)))
  body.append(fields,el('p','muted',t('将这行公钥添加到目标账户的 authorized_keys。登录时选择「私钥」，再选这把密钥。',
      'Add this public key to the account’s authorized_keys. Select Key and choose this identity when connecting.')))
  foot.append(remove)
  showPublicKey(item.publicKey,fields,foot)
}

function editor(importing:boolean,items:Identity[],refresh:()=>void) {
  const {body,foot,dialog,close}=sheet(importing?t('导入密钥','Import key'):t('生成 Ed25519 密钥','Generate Ed25519 key'),'identity-editor')
  const name=field(t('例如，开发环境','For example, Development'))
  const form=el('form','fields',el('label','',t('名称','Name'),name))
  const secret=el('textarea','key')
  secret.placeholder='-----BEGIN OPENSSH PRIVATE KEY-----'
  secret.spellcheck=false
  secret.autocapitalize='off'
  secret.autocomplete='off'
  secret.maxLength=128*1024
  const passphrase=field(t('加密私钥需要口令','Required for an encrypted key'),'',8192,'password')
  if (importing) form.append(el('label','',t('OpenSSH 私钥','OpenSSH private key'),secret),
    el('label','',t('密钥口令','Passphrase'),passphrase))
  const error=el('p','red')
  error.role='alert'
  error.hidden=true
  const warning=importing?
    t('私钥和口令会一起保存在本机，供多台主机登录使用。请保留原始私钥的安全备份。',
      'This device will store the private key and passphrase together for reuse across hosts. Keep a secure backup of your original key.'):
    t('私钥仅保存在这台设备上，无法导出。请为服务器保留其他登录方式，以防设备丢失或重置。',
      'The private key stays on this device and cannot be exported. Keep another way to sign in if your device is lost or reset.')
  const submit=button(importing?t('导入','Import'):t('生成密钥','Generate key'),null,()=>form.requestSubmit(),'primary')
  const hidden=el('button')
  hidden.type='submit'
  hidden.hidden=true
  form.append(el('p','muted',warning),error,hidden)
  const wipe=()=>{secret.value='';passphrase.value=''}
  dialog.addEventListener('close',wipe)
  const fail=(message:string)=>{
    error.textContent=message
    error.hidden=false
    error.scrollIntoView({block:'nearest'})
  }
  form.onsubmit=async e=>{
    e.preventDefault()
    if (submit.disabled || !dialog.open) return
    const label=name.value.trim()
    if (!label) return name.focus()
    if (items.some(v=>v.name===label)) return fail(t('请使用其他密钥名称。','Choose a different key name.'))
    if (importing && !secret.value.trim()) return secret.focus()
    if (importing && new TextEncoder().encode(secret.value).length>128*1024)
      return fail(t('私钥不能超过 128 KiB。','Keys must be 128 KiB or smaller.'))
    const data=importing?{privateKey:secret.value,passphrase:passphrase.value || undefined}:{}
    submit.disabled=true
    error.hidden=true
    submit.setAttribute('aria-busy','true')
    try {
      await request('identityCreate',{keyId:identifier(),name:label,...data})
      wipe()
      close()
      refresh()
    } catch (e) {
      const reason=(e as Error).message
      if (reason==='key') {
        passphrase.value=''
        fail(t('无法读取密钥，请检查 OpenSSH 格式和口令。','Cannot read the key. Check the OpenSSH format and passphrase.'))
      } else if (reason==='invalid' || reason==='exists') fail(t('请检查密钥名称和内容。','Check the key name and contents.'))
      else fail(unavailable())
    } finally {
      submit.disabled=false
      submit.removeAttribute('aria-busy')
    }
  }
  body.append(form)
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),submit)
}

function identityName(item:CloudIdentity) {
  return item.label || item.username || t('未命名身份','Unnamed identity')
}

function kindName(item:CloudIdentity) {
  switch (item.kind) {
    case 'password': return t('密码','Password')
    case 'key': return t('SSH 密钥','SSH key')
    case 'keyFile': return t('密钥文件','Key file')
    case 'interactive': return t('交互认证','Interactive')
  }
}

function unavailableReason(item:CloudIdentity) {
  switch (item.reason) {
    case 'missing': return item.kind==='password'?t('未保存密码','No saved password'):t('未保存私钥','No saved private key')
    case 'conflict': return t('同步冲突','Sync conflict')
    case 'keyFile': return t('密钥文件仅在桌面端','Key file on desktop only')
    case 'interactive': return t('连接时交互认证','Answer prompts at sign-in')
    case 'invalid': return t('身份资料不完整','Incomplete identity')
    default: return t('需要在桌面端核对','Check on desktop')
  }
}

function identityNote(item:CloudIdentity) {
  if (item.available) return t('直连已信任的主机时，可在「同步」中选择此身份。密码和私钥不会显示。',
    'Choose this identity under Synced for a direct connection to a trusted host. Passwords and private keys stay hidden.')
  switch (item.reason) {
    case 'keyFile': return t('此身份引用桌面端的文件。需要在桌面端保存密钥内容，或登录时选用本机密钥。',
      'This identity points to a desktop file. Save the key contents on desktop or use a device key when connecting.')
    case 'interactive': return t('登录时选择「交互」，再按服务器提示输入。','Choose Interactive when connecting and follow the server prompts.')
    case 'conflict': return t('请先核对账号资料的冲突版本。','Review the conflicting account records before using this identity.')
    default: return t('请在桌面端核对身份的用户名和登录凭据。','Check the username and saved credentials for this identity on desktop.')
  }
}

function linkedHosts(body:HTMLElement,hosts:Host[]) {
  body.append(el('h3','',t('关联主机','Linked hosts')+' · '+hosts.length))
  if (!hosts.length) body.append(el('p','muted',t('没有可显示的关联主机。','No linked hosts to show.')))
  for (const h of hosts) {
    const destination=(h.username?h.username+'@':'')+endpoint(h)
    body.append(el('div','identity-host',icon(Server,18),el('div','lines',
      el('bdi','',h.label || h.host),el('bdi','',destination+(h.jumpId?t(' · 经跳板',' · Via jump host'):'')))))
  }
}

function cloudDetails(item:CloudIdentity,hosts:Host[]) {
  const {dialog,body,foot}=sheet(t('同步身份','Synced identity'),'cloud-identity')
  const fields=el('div','fields',el('h3','',identityName(item)),
    el('p','',kindName(item)+' · '+(item.username || t('使用主机用户名','Use host username'))))
  if (!item.available) fields.append(el('p','identity-warning',icon(CircleAlert,17),unavailableReason(item)))
  fields.append(el('p','muted',identityNote(item)))
  if (item.fingerprint) fields.append(el('label','',t('指纹','Fingerprint'),el('code','fingerprint',item.fingerprint)))
  if (item.publicKey) showPublicKey(item.publicKey,fields,foot)
  body.append(fields)
  linkedHosts(body,hosts)
  return dialog
}

const checkUpload=()=>t('请在保存身份的桌面端核对「上传身份凭据」。只引用本机文件的密钥不会上传。',
  'Check “Upload credentials” on the desktop where you saved the identity. Keys referenced by file path stay on that device.')

function missingDetails(hosts:Host[]) {
  const {dialog,body}=sheet(t('缺少关联身份','Missing identities'),'cloud-identity')
  body.append(el('p','muted',t('账号库中找不到这些主机引用的身份。','These hosts refer to identities missing from the account. ')+checkUpload()))
  linkedHosts(body,hosts)
  return dialog
}

// Keep the active filter, search and scroll position on an incoming sync.
export function refreshIdentities() {
  document.querySelector('.identity-list')?.dispatchEvent(new Event('identities-changed'))
}

export function identityPage(main:HTMLElement) {
  const list=el('div','identity-list')
  let items:Identity[]=[]
  let status:'loading'|'failed'|'ready'='loading'
  let source:'all'|'cloud'|'device'='all'
  let preview:HTMLDialogElement|undefined
  const add=button(t('生成密钥','Generate'),Plus,()=>editor(false,items,reload),'new-key')
  const upload=button(t('导入','Import'),ArrowDownToLine,()=>editor(true,items,reload),'import-key')
  const input=field(inCloud?t('搜索身份、主机或指纹','Search identities, hosts or fingerprints'):
    t('搜索名称或指纹','Search names or fingerprints'),'',128,'search')
  input.setAttribute('aria-label',input.placeholder)
  const search=el('div','quick',icon(Search),input)
  const tools=el('header','identity-title',el('h1','',t('密钥与身份','Keys & identities')),search,syncButton(true))
  const filters=el('div','identity-filters')
  filters.hidden=!inCloud
  const compact=el('select','identity-source')
  compact.hidden=!inCloud
  compact.setAttribute('aria-label',t('密钥来源','Key source'))
  function select(next:typeof source) {
    source=next
    compact.value=next
    for (const child of filters.children) child.setAttribute('aria-pressed',String((child as HTMLElement).dataset.source===next))
    render()
    list.scrollTop=0
  }
  for (const [value,title] of [['all',t('全部','All')],['cloud',t('同步身份','Synced')],['device',t('本机密钥','Device')]] as const) {
    const action=button(title,null,()=>select(value))
    action.dataset.source=value
    action.setAttribute('aria-pressed',String(value===source))
    filters.append(action)
    compact.append(new Option(title,value))
  }
  compact.onchange=()=>select(compact.value as typeof source)
  search.after(compact)
  main.replaceChildren(tools,filters,list)
  function render() {
    const query=input.value.trim().toLowerCase()
    const matches=(...values:(string|undefined)[])=>!query || values.some(v=>v?.toLowerCase().includes(query))
    const sections:HTMLElement[]=[]
    const empty=()=>el('p','identity-empty',t('没有匹配结果','No matches'))
    if (source!=='device' && inCloud) {
      const grid=el('div','identity-grid')
      const byId=new Map(prefs.hosts.map(h=>[h.id,h]))
      const synced=[...account?.identityList ?? []].sort((a,b)=>identityName(a).localeCompare(identityName(b)))
      const known=new Set(synced.map(item=>item.id))
      const matchHost=(h:Host)=>matches(h.label,h.group,h.username,endpoint(h))
      const missing=prefs.hosts.filter(h=>{
        const id=account?.hostMeta?.[h.id]?.identityId
        return id && !known.has(id) && matchHost(h)
      })
      for (const item of synced) {
        const hosts=item.hostIds.map(id=>byId.get(id)).filter((host):host is Host=>!!host)
        if (!matches(item.label,item.username,item.fingerprint,kindName(item)) && !hosts.some(matchHost)) continue
        const shape=item.kind==='password'?LockKeyhole:item.kind==='interactive'?MessageSquareLock:KeyRound
        const symbol=el('span','identity-symbol kind-'+item.kind,icon(shape))
        const title=identityName(item)
        const summary=[item.username!==title?item.username:'',kindName(item)].filter(Boolean).join(' · ')
        const first=hosts[0]
        const links=first?(first.label || first.host)+(hosts.length>1?' +'+(hosts.length-1):''):t('未关联主机','No linked hosts')
        const info=item.available?el('small','cut',links):el('small','cut identity-warning',icon(CircleAlert,14),unavailableReason(item))
        const view=button('',null,()=>{preview=cloudDetails(item,hosts)},'identity-view')
        view.append(symbol,el('span','lines',el('strong','cut',title),el('bdi','cut',summary),info),icon(ChevronRight,16))
        grid.append(el('article','identity-card synced-identity',view))
      }
      const title=el('h2','',icon(Cloud,18),t('同步身份','Synced identities'),el('small','',String(grid.childElementCount)))
      const section=el('section','identity-section',el('header','',title))
      if (missing.length) {
        const text=t(missing.length+' 台主机缺少关联身份',missing.length===1?'1 host has a missing identity':
          missing.length+' hosts have missing identities')
        const check=button(text,CircleAlert,()=>{preview=missingDetails(missing)},'identity-missing')
        check.append(icon(ChevronRight,16))
        section.append(check)
      }
      if (grid.childElementCount) section.append(grid)
      else if (!missing.length) section.append(query?empty():
        el('p','identity-empty',t('还没有同步身份。','No synced identities yet. ')+checkUpload()))
      sections.push(section)
    }
    if (source!=='cloud') {
      const grid=el('div','identity-grid')
      for (const item of items) {
        if (!matches(item.name,item.fingerprint,item.publicKey.split(' ')[0])) continue
        const view=button('',null,()=>details(item,reload),'identity-view')
        view.append(el('span','identity-symbol',icon(KeyRound)),el('span','lines',el('strong','cut',item.name),
          el('small','cut',item.publicKey.split(' ')[0]),el('code','cut',item.fingerprint)),icon(ChevronRight,16))
        grid.append(el('article','identity-card device-identity',view))
      }
      const title=el('h2','',icon(Smartphone,18),t('本机密钥','Device keys'))
      if (status==='ready') title.append(el('small','',String(grid.childElementCount)))
      const section=el('section','identity-section',el('header','',title,upload,add))
      if (status==='failed') section.append(el('div','identity-empty',el('p','',unavailable()),
        button(t('重试','Retry'),RefreshCw,reload,'subtle')))
      else if (status==='loading') section.append(el('div','spinner'))
      else if (grid.childElementCount) section.append(grid)
      else section.append(query?empty():el('p','identity-empty',t('可生成或导入一把 SSH 密钥，保存在这台设备上。',
        'Generate or import an SSH key to keep on this device.')))
      sections.push(section)
    }
    list.replaceChildren(...sections)
  }
  async function reload() {
    add.disabled=upload.disabled=true
    status='loading'
    render()
    try {
      items=await identities()
      status='ready'
      add.disabled=upload.disabled=false
    } catch {status='failed'}
    render()
  }
  input.oninput=()=>{render();list.scrollTop=0}
  list.addEventListener('identities-changed',()=>{
    if (preview?.open) preview.close()
    render()
  })
  void reload()
}
