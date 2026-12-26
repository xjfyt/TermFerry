import { ArrowDownToLine, ChevronRight, Copy, KeyRound, Plus, RefreshCw, Search, Trash2 } from 'lucide'
import { identifier, request } from './bridge'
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

function details(item:Identity,refresh:()=>void) {
  const {body,foot,close}=sheet(item.name,'identity-detail')
  const key=el('textarea','public-key')
  key.readOnly=true
  key.value=item.publicKey
  key.setAttribute('aria-label',t('公钥','Public key'))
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
  const copy=button(t('复制公钥','Copy public key'),Copy,()=>{
    key.focus()
    key.select()
    try {
      if (document.execCommand('copy')) return toast(t('公钥已复制','Public key copied'))
    } catch { /* Native selection is also available on mobile. */ }
    toast(t('请长按公钥并选择复制。','Long press the public key to copy it.'))
  },'primary')
  body.append(el('div','fields',el('label','',t('指纹','Fingerprint'),el('code','fingerprint',item.fingerprint)),
    el('label','',t('公钥','Public key'),key)),
    el('p','muted',t('将这行公钥添加到目标账户的 authorized_keys。登录时选择「私钥」，再选这把密钥。',
      'Add this public key to the account’s authorized_keys. Select Key and choose this identity when connecting.')))
  foot.append(remove,copy)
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

export function identityPage(main:HTMLElement) {
  const list=el('div','identity-list')
  let items:Identity[]=[]
  const add=button(t('生成密钥','Generate'),Plus,()=>editor(false,items,reload),'primary new-key')
  const upload=button(t('导入','Import'),ArrowDownToLine,()=>editor(true,items,reload),'subtle import-key')
  const input=field(t('搜索名称或指纹','Search names or fingerprints'),'',128,'search')
  input.setAttribute('aria-label',input.placeholder)
  const search=el('div','quick',icon(Search),input)
  const tools=el('header','title identity-title',el('h1','',t('密钥','Keys')),upload,add)
  main.replaceChildren(tools,search,list)
  function render() {
    const query=input.value.trim().toLowerCase()
    search.hidden=!items.length
    list.replaceChildren()
    for (const item of items) {
      if (![item.name,item.fingerprint].some(v=>v.toLowerCase().includes(query))) continue
      const view=button('',null,()=>details(item,reload),'identity-view')
      view.append(el('span','host-icon',icon(KeyRound)),el('span','lines',el('strong','cut',item.name),
        el('small','cut',item.publicKey.split(' ')[0]),el('code','cut',item.fingerprint)),icon(ChevronRight,16))
      list.append(el('article','identity-card',view))
    }
    if (!list.childElementCount) list.append(el('div','empty',el('span','empty-symbol',icon(KeyRound,32)),
      el('h2','',items.length?t('没有匹配的密钥','No matching keys'):t('还没有密钥','No device keys')),
      el('p','muted',items.length?t('换个名称或指纹试试。','Try another name or fingerprint.'):
        t('生成或导入 SSH 密钥，连接不同主机时都可以选用。','Generate or import an SSH key to use across hosts.'))))
  }
  async function reload() {
    add.disabled=upload.disabled=true
    search.hidden=true
    list.replaceChildren(el('span','spinner'))
    try {
      items=await identities()
      add.disabled=upload.disabled=false
      render()
    } catch {
      list.replaceChildren(el('div','empty',el('p','muted',unavailable()),
        button(t('重试','Retry'),RefreshCw,reload,'subtle')))
    }
  }
  input.oninput=render
  void reload()
}
