import { Braces, Pencil, Plus, Search, Trash2 } from 'lucide'
import { identifier } from './bridge'
import { type Snippet, validCommand } from './model'
import { prefs, edit, inCloud } from './store'
import { button, confirmAction, el, field, icon, sheet, t, toast } from './ui'
import './snippets.css'

function editor(refresh:()=>void, existing?:Snippet) {
  const {body,foot,close,dialog}=sheet(existing?t('编辑片段','Edit snippet'):t('新建片段','New snippet'),'snippet-editor')
  const name=field(t('例如，查看磁盘空间','For example, Disk space'),existing?.name)
  const command=el('textarea','command')
  command.value=existing?.command ?? ''
  command.placeholder='df -h'
  command.rows=3
  command.maxLength=4096
  command.spellcheck=false
  command.autocapitalize='off'
  command.autocomplete='off'
  command.setAttribute('autocorrect','off')
  const form=el('form','fields',el('label','',t('名称','Name'),name),
    el('label','',t('单行命令','Single-line command'),command),
    el('p','muted',inCloud?t('此命令会同步到账号。请勿填写密码、密钥或令牌。','This command will sync. Omit passwords, keys and tokens.'):t('片段以明文保存在本机。请勿填写密码、密钥或令牌。',
      'Snippets are stored as plain text on this device. Omit passwords, keys and tokens.')))
  body.append(form)
  const save=button(t('保存','Save'),null,()=>form.requestSubmit(),'primary')
  form.onsubmit=async e=>{
    e.preventDefault()
    if (!dialog.open || save.disabled) return
    if (!name.value.trim()) return name.focus()
    if (!validCommand(command.value)) {
      command.focus()
      return toast(t('请填写一行命令，去掉换行和控制字符。','Enter one command without line breaks or control characters.'))
    }
    const item={id:existing?.id ?? identifier(),name:name.value.trim(),command:command.value}
    save.disabled=true
    const ok=await edit(p=>{
      const index=p.snippets.findIndex(v=>v.id===item.id)
      if (index<0) p.snippets.unshift(item)
      else p.snippets[index]=item
    })
    save.disabled=false
    if (ok) {close();refresh()}
  }
  if (existing) foot.append(button(t('删除片段','Delete snippet'),Trash2,()=>{
    confirmAction(t('删除片段？','Delete snippet?'),existing.name+(inCloud?t(' · 将从所有同步设备移除。',' · Removes this snippet on all synced devices.'):''),
        t('删除','Delete'),async()=>{
      if (await edit(p=>{p.snippets=p.snippets.filter(v=>v.id!==existing.id)})) {close();refresh()}
    })
  },'solo red push'))
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),save)
}

function library(parent:HTMLElement,insert?:(command:string)=>void) {
  const list=el('div','snippet-list')
  const input=field(t('搜索名称或命令','Search names or commands'),'',256,'search')
  input.setAttribute('aria-label',input.placeholder)
  const filter=el('div','quick',icon(Search),input)
  const add=button(t('新建片段','New snippet'),Plus,()=>editor(()=>{input.value='';render()}),'primary')
  if (insert) {
    parent.append(el('p','muted',t('点按命令插入当前终端，不会附加回车。','Tap to insert into this terminal without pressing Enter.')),filter,list,add)
  } else {
    parent.replaceChildren(el('header','title',el('h1','',t('片段','Snippets')),add),filter,list)
  }
  function render() {
    filter.hidden=!prefs.snippets.length
    const q=input.value.trim().toLowerCase()
    list.replaceChildren()
    for (const item of prefs.snippets) {
      if (q && ![item.name,item.command].some(s=>s.toLowerCase().includes(q))) continue
      const open=()=>editor(render,item)
      const action=button('',null,insert?()=>insert(item.command):open,'snippet-action')
      action.append(el('strong','cut',item.name),el('code','',item.command))
      const row=el('article','snippet',action)
      if (!insert) row.append(button(t('编辑','Edit')+' '+item.name,Pencil,open,'solo'))
      list.append(row)
    }
    if (!list.childElementCount) list.append(el('div','snippet-empty',icon(Braces,30),el('p','muted',
      q?t('没有匹配的片段','No matching snippets'):t('保存常用命令，连接后即可从终端插入。','Save commands here to insert them in a terminal.'))))
  }
  input.oninput=render
  render()
}

export function snippetPage(main:HTMLElement) {library(main)}
export function pickSnippet(insert:(command:string)=>void) {
  const {body,close}=sheet(t('插入片段','Insert snippet'),'snippet-picker')
  library(body,command=>{close();insert(command)})
}
