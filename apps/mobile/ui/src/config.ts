import { ArrowLeftRight, ChevronRight, Copy } from 'lucide'
import { identifier } from './bridge'
import { endpoint } from './model'
import { additions, exportable, formatConfig, parseConfig, type ConfigHost } from './ssh-config'
import { prefs, edit } from './store'
import { button, el, icon, sheet, t, toast } from './ui'
import './config.css'

export function configAction():HTMLButtonElement {
  const action=button(t('迁移 SSH 配置','Transfer SSH config'),ArrowLeftRight,()=>openConfig(),'pref config-action')
  action.append(icon(ChevronRight))
  return action
}

export function openConfig(imported?:()=>void) {
  const {dialog,body,foot,close}=sheet(t('迁移 SSH 配置','Transfer SSH config'),'config-sheet')
  const input=el('textarea','config-text')
  input.placeholder='Host demo\n    HostName host.example\n    User demo\n    Port 22'
  input.autocomplete='off'
  input.autocapitalize='off'
  input.setAttribute('autocorrect','off')
  input.spellcheck=false
  input.setAttribute('aria-label',t('粘贴 SSH 配置','Paste SSH config'))
  dialog.addEventListener('close',()=>{input.value=''})
  const from=button(t('导入','Import'),null,compose,'config-import')
  const to=button(t('导出','Export'),null,selectExport,'config-export')
  function mode(exporting:boolean) {
    from.setAttribute('aria-pressed',String(!exporting))
    to.setAttribute('aria-pressed',String(exporting))
    body.replaceChildren(el('div','segmented',from,to))
    body.scrollTop=0
  }
  function compose() {
    mode(false)
    const error=el('p','red')
    error.role='alert'
    error.hidden=true
    function preview() {
      const result=parseConfig(input.value)
      if ('error' in result) {
        const prefix=t('第 '+result.line+' 行，','Line '+result.line+'. ')
        error.textContent=result.error==='large'?
          t('每次最多 256 台、256 KiB。请分批导入。','Split into batches of up to 256 hosts and 256 KiB.'):
          result.error==='empty'?t('请粘贴 SSH 配置。','Paste an SSH config.'):
          result.error==='user'?prefix+t('此主机缺少 User。','This host needs a User.'):
          prefix+t('字段或主机名重复，或存在不支持的格式。未导入任何主机。','Duplicate name, repeated field or unsupported syntax. Nothing imported.')
        error.hidden=false
        error.scrollIntoView({block:'nearest'})
        return
      }
      const rows=additions(result.hosts,prefs.hosts)
      select(rows,result.hosts.length-rows.length,false)
    }
    input.oninput=()=>{error.hidden=true}
    body.append(el('p','muted',t('粘贴直连主机配置。每段一个 Host 别名，必须有 User，可选 HostName、Port。不支持跳板、通配符或其他指令。请勿粘贴凭据。',
      'Paste direct hosts only. Each block needs one Host alias and User. HostName and Port are optional. Omit credentials. Jump hosts, patterns and other directives are unsupported.')),
      input,error)
    foot.replaceChildren(button(t('预览','Preview'),null,preview,'primary config-preview'))
  }

  function selectExport() {
    const rows=exportable(prefs.hosts)
    select(rows,prefs.hosts.length-rows.length,true)
  }

  function select(rows:ConfigHost[],skipped:number,exporting:boolean) {
    mode(exporting)
    const selectAll=button('',null,()=>{
      const checked=checks.some(box=>!box.checked)
      for (const box of checks) box.checked=checked
      update()
    },'subtle config-all')
    const status=el('span','')
    const list=el('div','config-rows')
    const checks=rows.map(row=>{
      const check=el('input')
      check.type='checkbox'
      check.checked=!exporting
      check.onchange=update
      list.append(el('label','',check,el('span','',
        el('strong','',row.label),el('bdi','',row.username+'@'+endpoint(row)))))
      return check
    })
    const next=button('',null,async()=>{
      const selected=rows.filter((_,i)=>checks[i].checked)
      if (!selected.length || !dialog.open || next.disabled) return
      if (exporting) return showText(selected)
      next.disabled=from.disabled=to.disabled=true
      selectAll.disabled=true
      for (const check of checks) check.disabled=true
      const back=foot.querySelector<HTMLButtonElement>('.config-edit')
      if (back) back.disabled=true
      let added=0
      const ok=await edit(p=>{
        // Another edit may have committed since the preview. Never overwrite.
        for (const {label,host,port,username} of additions(selected,p.hosts)) {
          p.hosts.push({id:identifier(),label,host,port,username,group:'',favorite:false})
          added++
        }
      })
      from.disabled=to.disabled=false
      if (ok) {
        close()
        imported?.()
        toast(t('已添加 '+added+' 台主机','Added '+added+' hosts'))
      } else {
        if (back) back.disabled=false
        selectAll.disabled=false
        for (const check of checks) check.disabled=false
        update()
      }
    },'primary config-confirm')
    function update() {
      const count=checks.filter(box=>box.checked).length
      selectAll.textContent=count===rows.length?t('清空选择','Clear all'):t('全选','Select all')
      status.textContent=t('已选 ','Selected ')+count+' / '+rows.length
      next.textContent=(exporting?t('查看配置','View config'):t('确认导入','Import'))+' ('+count+')'
      next.disabled=!count || count>256 || from.disabled
    }
    update()
    const message=exporting?
      t('仅包含别名、地址、用户名和端口。已排除 '+skipped+' 台跳板目标、同名或格式不兼容的主机。',
        'Only aliases, addresses, users and ports. Excluded '+skipped+' routed, duplicate or unsupported hosts.'):
      t('已跳过 '+skipped+' 条重复记录。首次连接时请核对主机指纹。',
        'Duplicates skipped · '+skipped+'. Verify the host key on first connection.')
    body.append(el('p','muted',message))
    if (rows.length>256) body.append(el('p','muted',t('每次最多选择 256 台。','Select up to 256 hosts at once.')))
    if (rows.length) body.append(el('div','config-summary',status,selectAll),list)
    else body.append(el('strong','',exporting?t('没有可导出的主机','No hosts to export'):t('没有可添加的主机','No new hosts')))
    foot.replaceChildren()
    if (!exporting) foot.append(button(t('返回编辑','Edit'),null,compose,'subtle config-edit'))
    foot.append(next)
  }

  function showText(rows:ConfigHost[]) {
    const output=el('textarea','config-text')
    output.readOnly=true
    output.setAttribute('aria-label',t('导出的 SSH 配置','Exported SSH config'))
    output.value=formatConfig(rows)
    const copy=button(t('复制','Copy'),Copy,()=>{
      output.focus()
      output.select()
      try {
        if (document.execCommand('copy')) return toast(t('配置已复制','Config copied'))
      } catch { /* Some mobile browsers only allow copying from the selection menu. */ }
      toast(t('请长按文本，选择复制。','Long press the text and choose Copy.'))
    },'primary config-copy')
    body.replaceChildren(el('p','muted',t('可粘贴到另一台设备的「导入 SSH 配置」。文本会暴露主机和用户名，请仅通过可信渠道传输。',
      'Paste into Import SSH config on another device. This reveals hostnames and users. Transfer only through a trusted channel.')),output)
    body.scrollTop=0
    foot.replaceChildren(button(t('重新选择','Reselect'),null,selectExport,'subtle'),copy)
  }
  compose()
}
