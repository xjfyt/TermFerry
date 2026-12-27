import { type Host, endpoint, pinKey } from './model'
import { account, inCloud, trustedKey, type CloudIdentity, type Association } from './store'
import { t, el } from './ui'

export function identityCaption(i:CloudIdentity) {
  const kind=i.kind==='password'?t('密码','Password'):i.kind==='interactive'?t('交互','Interactive'):t('私钥','Key')
  return [i.label || i.username || i.id.slice(0,8),i.label && i.username && i.username!==i.label?i.username:'',kind]
    .filter(Boolean).join(' · ')
}

export function identityUnavailable(i?:CloudIdentity) {
  if (i?.reason==='conflict') return t('身份有同步冲突，请先核对版本。','Resolve the identity conflict first.')
  if (i?.reason==='keyFile') return t('这把私钥只保存在桌面的文件中。','This key is stored in a file on your desktop.')
  if (i?.kind==='interactive') return t('此身份需要交互认证。','This identity needs interactive sign-in.')
  return t('关联的凭据尚不可用。请在桌面「设置 → 账号」检查“上传身份凭据”，本机文件路径不会同步。',
    'This login is unavailable. Check Upload credentials in desktop account settings. Local key files stay on the desktop.')
}

// A new endpoint may be an unrelated server. Keep a saved association only
// when there was no route change, or the user explicitly picked a login again.
export function bindingForm(h:Host,box:HTMLElement,user:HTMLInputElement,addr:HTMLInputElement,port:HTMLInputElement,jump:HTMLSelectElement) {
  const old=account?.hostMeta?.[h.id]?.identityId
  const rows=account?.identityList ?? []
  const select=el('select','cloud-binding')
  select.append(new Option(t('连接时选择','Choose when connecting'),''))
  for (const item of rows) {
    const opt=new Option(identityCaption(item)+(item.available?'':t(' · 不可用',' · Unavailable')),item.id)
    opt.disabled=!item.available
    select.append(opt)
  }
  if (old && !rows.some(i=>i.id===old)) {
    const opt=new Option(t('关联身份未同步','Linked identity not synced'),old)
    opt.disabled=true
    select.append(opt)
  }
  const hint=el('p','muted login-note')
  const label=el('label','',t('同步身份','Synced identity'),select)
  select.value=old ?? ''
  box.replaceChildren(label,hint)
  let touched=false
  let filled=''
  const original=()=>h.username===user.value.trim() && h.host===addr.value.trim() &&
    h.port===Number(port.value) && !h.jumpId && !jump.value
  function update() {
    const item=rows.find(i=>i.id===select.value)
    label.hidden=!!jump.value || (!old && !rows.length)
    if (jump.value) hint.textContent=t('通过跳板机连接时，单独核验目标指纹和凭据。','Verify the destination key and login separately for jump routes.')
    else if (select.value && !item?.available) hint.textContent=identityUnavailable(item)
    else if (!item && !rows.some(i=>i.available)) hint.textContent=t('暂无可用的同步身份。连接时可使用密码、交互认证或本机密钥。',
      'No synced login available. Use a password, interactive sign-in or a device key when connecting.')
    else if (item) {
      const name=user.value.trim() || item.username
      const trusted=trustedKey(pinKey({...h,host:addr.value.trim(),port:Number(port.value),jumpId:undefined}))
      hint.textContent=!name?t('连接时填写用户名。','Enter the username when connecting.'):
        (trusted?t('已保存指纹。','Host key saved. '):t('首次连接需核对指纹。','Verify the host key on first use. '))+
        t('登录用户为 ','Sign in as ')+name
    } else hint.textContent=t('保存后会同步到其他设备。未关联身份时，连接时选择登录方式。','Changes sync across devices. Without a linked identity, choose a login when connecting.')
  }
  function reset() {select.value=original()?old ?? '':''; touched=false; filled=''; update()}
  for (const input of [addr,port,jump]) input.addEventListener('input',reset)
  user.addEventListener('input',()=>{filled='';if (!touched) reset();else update()})
  select.onchange=()=>{
    touched=true
    const item=rows.find(i=>i.id===select.value)
    if (item?.username && (!user.value.trim() || user.value===filled)) user.value=filled=item.username
    update()
  }
  update()
  return {
    select,
    change():Association|undefined {
      if (!touched || jump.value) return
      const identityId=select.value || null
      if (identityId===(old ?? null) && original()) return
      return {hostId:h.id,identityId}
    },
    confirmation(next:Host,changed:boolean) {
      const item=rows.find(i=>i.id===select.value)
      const target=(next.username?next.username+'@':'')+endpoint(next)
      return (item?t('为 ','Link ')+target+t(' 使用 ',' to ')+identityCaption(item):t('解除同步身份关联','Unlink the synced identity'))+
        t('。更改会同步到其他设备。','. Changes sync to other devices.')+
        (changed?t('原启动片段将解除关联。',' The startup snippet will be detached.'):'')
    }
  }
}

export function linkedLogin(h:Host) {
  if (!inCloud || h.jumpId || !account?.approved) return
  return account.identityList?.find(i=>i.id===account?.hostMeta?.[h.id]?.identityId)
}
