import { ShieldCheck } from 'lucide'
import { bindingForm } from './cloud-login'
import { removeLoginAction, storedKind } from './credentials'
import { identities } from './identities'
import type { Host, HostOptions } from './model'
import { inCloud, prefs } from './store'
import { el, field, icon, t } from './ui'
import './editor-login.css'

// Keep the current value and the unbind option available for every search.
// Rebuild the native picker because some WebViews ignore hidden on <option>.
function search(select:HTMLSelectElement,placeholder:string) {
  const entries=Array.from(select.options)
  if (entries.length<=7) return
  const original=select.value
  const input=field(placeholder,'',128,'search')
  input.className='login-search'
  input.setAttribute('aria-label',placeholder)
  const status=el('p','login-results')
  status.role='status'
  input.oninput=e=>{
    e.stopPropagation()
    const query=input.value.trim().toLowerCase()
    const current=select.value
    const matches=new Set(entries.filter(row=>row.value && row.text.toLowerCase().includes(query)))
    select.replaceChildren(...entries.filter(row=>!row.value || row.value===original || row.value===current || matches.has(row)))
    select.value=current
    status.textContent=query?t('匹配 '+matches.size+' 项',matches.size+' matching'):''
  }
  input.onchange=e=>e.stopPropagation()
  input.onkeydown=e=>{
    if (e.key==='Enter') {e.preventDefault();select.focus()}
  }
  const label=select.parentElement!
  const tools=el('div','login-search-bar',input,status)
  label.before(tools)
  tools.hidden=label.hidden
  return tools
}

type Preferred=Pick<HostOptions,'auth'|'keyId'>
export function editorLogin(h:Host,dialog:HTMLDialogElement,user:HTMLInputElement,addr:HTMLInputElement,
  port:HTMLInputElement,jump:HTMLSelectElement):{
    box:HTMLElement;link?:ReturnType<typeof bindingForm>;values:()=>Preferred
  } {
  const box=el('div','editor-login')
  if (inCloud) {
    const link=bindingForm(h,box,user,addr,port,jump)
    const tools=search(link.select,t('查找同步身份','Find a synced identity'))
    if (tools) jump.addEventListener('input',()=>{tools.hidden=!!jump.value})
    return {box,link,values:()=>({})}
  }

  const auth=el('select','device-auth')
  auth.append(new Option(t('自动','Automatic'),''),
    new Option(t('密码','Password'),'password'),new Option(t('私钥','Private key'),'key'),
    new Option(t('交互认证','Interactive'),'interactive'))
  auth.value=h.options?.auth ?? ''
  const key=el('select','device-key')
  const manual=new Option(t('连接时选择或粘贴','Choose or paste when connecting'),'')
  key.append(manual)
  // Preserve the key reference during a slow native lookup, including a
  // failed lookup. A label-only edit must never silently drop the reference.
  const prior=h.options?.keyId
  const pending=new Option(t('正在读取密钥…','Loading key…'),prior ?? '')
  pending.disabled=true
  if (prior) {key.append(pending);key.value=prior}
  const keys=el('div','login-keys',el('label','',t('本机密钥','Device key'),key))
  const hint=el('p','muted login-note')
  const saved=el('div','login-saved')
  const fingerprints=new Map<string,string>()
  let loaded=false,failed=false,missing=false
  function update() {
    keys.hidden=auth.value!=='key'
    if (!keys.hidden && !loaded) {
      loaded=true
      void identities().then(items=>{
        if (!dialog.open) return
        const selected=key.value
        for (const item of items) {
          key.append(new Option(item.name+' · '+item.fingerprint.slice(7,15),item.keyId))
          fingerprints.set(item.keyId,item.fingerprint)
        }
        missing=!!prior && !fingerprints.has(prior)
        if (missing) pending.text=t('已选密钥不可用','Selected key unavailable')
        else pending.remove()
        key.value=selected
        search(key,t('查找本机密钥','Find a device key'))
        update()
      }).catch(()=>{
        if (!dialog.open) return
        failed=true
        pending.text=t('无法读取本机密钥','Cannot access device keys')
        update()
      })
    }
    if (auth.value==='interactive') hint.textContent=t('连接时按服务器提示输入密码或验证码。','Follow the server prompts when connecting.')
    else if (auth.value==='password') hint.textContent=t('核对主机指纹后，输入密码或使用本机保存的密码。','Verify the host key before entering or reusing a password.')
    else if (auth.value!=='key') hint.textContent=t('优先使用本机已保存的凭据。可在连接时更换。','Prefer a saved login when available. Change it when connecting.')
    else if (failed) hint.textContent=t('请解锁设备后重试，原有选择会保留。','Unlock the device and try again. Your selection is preserved.')
    else if (fingerprints.has(key.value)) hint.textContent=fingerprints.get(key.value)!
    else if (key.value && missing)
      hint.textContent=t('此密钥可能已删除，请重新选择。','This key may have been deleted. Choose another.')
    else hint.textContent=t('核对并保存指纹后才会预选本机密钥。','A device key is preselected only after you save the host key.')
  }
  for (const input of [addr,port,user,jump]) input.addEventListener('input',()=>{
    if (key.value) {key.value='';update()}
  })
  auth.onchange=key.onchange=update
  box.append(el('label','',t('首选登录方式','Preferred sign-in'),auth),keys,hint,saved)
  update()

  function showSaved(kind?:'password'|'key') {
    if (!dialog.open) return
    const label=kind==='key'?t('本机已保存私钥','Key saved on device'):kind==='password'?
      t('本机已保存密码','Password saved on device'):t('本机凭据暂不可用。','Saved login unavailable.')
    saved.append(el('span',kind?'saved-hint':'muted',...(kind?[icon(ShieldCheck,18)]:[]),label),
      removeLoginAction(h,()=>saved.replaceChildren()))
  }
  if (prefs.hosts.some(row=>row.id===h.id))
    void storedKind(h.id).then(kind=>{if (kind) showSaved(kind)},()=>showSaved())
  return {
    box,
    values() {
      if (auth.value==='key') return key.value?{auth:'key',keyId:key.value}:{auth:'key'}
      if (auth.value==='interactive' || auth.value==='password') return {auth:auth.value}
      return {}
    }
  }
}
