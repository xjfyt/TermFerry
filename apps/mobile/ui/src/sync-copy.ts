import { CloudUpload } from 'lucide'
import { identifier } from './bridge'
import { endpoint, type Profile } from './model'
import { edit, inCloud, prefs } from './store'
import { copyPlan } from './sync-plan'
import { button, el, sheet, t, toast } from './ui'
import './sync-copy.css'

export function copyLocal(local:Profile,done:()=>void) {
  if (!inCloud) return
  const original=prefs
  const plan=copyPlan(local,original,identifier)
  const {body,foot,close,dialog}=sheet(t('从本机复制','Copy local records'),'sync-copy')
  const rows=new Map<string,HTMLInputElement>()
  const chosen=new Set<string>()
  const all=button(t('全选','Select all'),null,()=>{
    const checked=[...rows.values()].some(box=>!box.checked)
    chosen.clear()
    if (checked) rows.forEach((_,id)=>chosen.add(id))
    update()
  },'subtle copy-select-all')
  const count=el('strong')
  const submit=button(t('复制到账号','Copy to account'),CloudUpload,async()=>{
    if (!inCloud || dialog.dataset.stale || prefs!==original) {
      return toast(t('资料已更新，请重新预览。','Records changed. Reopen the preview.'))
    }
    submit.disabled=true
    const hosts=plan.hosts.filter(v=>selected(v.copy.id)).map(v=>v.copy)
    const snippets=plan.snippets.filter(v=>selected(v.copy.id)).map(v=>v.copy)
    const saved=await edit(next=>{
      if (prefs!==original) throw Error('stale')
      next.hosts.push(...hosts)
      next.snippets.push(...snippets)
    })
    if (saved) {close();done()}
    else update()
  },'primary copy-submit')
  body.append(el('p','muted',t('只上传勾选的资料和所需跳板。请勿复制含密码、私钥或令牌的片段。',
    'Only selected records and required jump hosts will sync. Omit snippets containing passwords, keys or tokens.')))
  if (plan.hosts.some(({source})=>source.options)) body.append(el('p','muted',t(
    '主机只复制基本连接信息和分组。备注、标签、图标、登录偏好、终端设置和 SFTP 起始目录仍保留在本机。',
    'Only basic connection details and groups are copied. Notes, tags, icons, sign-in preferences, terminal settings and SFTP start folders stay on this device.')))
  if (plan.duplicates) body.append(el('p','muted',t('跳过重复项 · ','Duplicates skipped · ')+plan.duplicates))
  body.append(el('div','copy-controls',count,all))
  function selected(id:string) {return rows.get(id)?.checked}
  function update() {
    const required=new Set(plan.hosts.filter(v=>v.requires && chosen.has(v.copy.id)).map(v=>v.requires!))
    rows.forEach((box,id)=>{
      box.disabled=required.has(id)
      box.checked=box.disabled || chosen.has(id)
    })
    const n=[...rows.values()].filter(box=>box.checked).length
    count.textContent=t('已选择 ','Selected · ')+n+' / '+rows.size
    submit.disabled=!n
    all.disabled=!rows.size
    all.textContent=n===rows.size && n?t('取消全选','Deselect all'):t('全选','Select all')
  }
  function row(id:string,cls:string,name:string,detail:string) {
    const box=el('input')
    box.type='checkbox'
    box.onchange=()=>{
      if (box.checked) chosen.add(id)
      else chosen.delete(id)
      update()
    }
    rows.set(id,box)
    body.append(el('label','copy-row '+cls,box,el('span','lines',el('strong','',name),el('bdi','',detail))))
  }
  if (plan.hosts.length) body.append(el('h3','',t('主机','Hosts')))
  for (const {source:h,copy} of plan.hosts) {
    const via=local.hosts.find(g=>g.id===h.jumpId)
    const jump=via?t('经由 ','via ')+via.username+'@'+endpoint(via):''
    row(copy.id,'copy-host',h.label || h.host,[h.username+'@'+endpoint(h),h.group,jump].filter(Boolean).join(' · '))
  }
  if (plan.snippets.length) body.append(el('h3','',t('片段','Snippets')))
  for (const {copy:s} of plan.snippets) row(s.id,'copy-snippet',s.name,s.command)
  if (!rows.size) body.append(el('p','muted',t('没有需要复制的新资料。','No new records to copy.')))
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),submit)
  update()
}
