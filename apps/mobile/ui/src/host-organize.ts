import { Check, ChevronRight, Folder, FolderMinus, FolderPlus, Plus, Search, Tag, X } from 'lucide'
import { type Host, hostTagLength, hostTagLimit, validTag } from './model'
import { picker } from './host-panel'
import { account, hostMetadata, inCloud, prefs } from './store'
import { button, el, field, icon, t, toast } from './ui'
import './host-organize.css'

type Group={id?:string;label:string}

function searchInput(name:string,hint:string,max:number) {
  const search=field(hint,'',max,'search')
  search.className=name
  search.setAttribute('aria-label',hint)
  return search
}

function groupField(h:Host,initialGroupId?:string) {
  const groups=new Map<string,Group[]>()
  for (const group of inCloud?account?.groups ?? []:[]) {
    const rows=groups.get(group.label)
    if (rows) rows.push(group)
    else groups.set(group.label,[group])
  }
  for (const {group} of prefs.hosts) if (group && !groups.has(group)) groups.set(group,[{label:group}])
  const choices=[...groups.values()].flat()
  choices.sort((a,b)=>a.label.localeCompare(b.label))
  const matches=(name:string)=>groups.get(name) ?? []
  const label=t('分组','Group')
  const none=t('未分组','Ungrouped')
  const input=field(none,h.group,64)
  input.className='edit-group'
  const original=matches(h.group)
  let picked=original.find(g=>g.id===initialGroupId) ?? original.find(g=>g.id===hostMetadata(h).groupId)
  input.oninput=()=>{picked=undefined}

  // A display label alone cannot disambiguate two desktop groups. Preserve
  // exact spelling and ID when opening the editor or choosing a folder.
  function value() {
    const group=picked?.label ?? input.value.trim()
    const rows=matches(group)
    return {group,groupId:!group?'':picked?.id ?? (rows.length===1?rows[0].id:undefined)}
  }
  function validate() {
    const {group,groupId}=value()
    if (group && !validTag(group)) {
      input.focus()
      toast(t('请输入有效分组名称','Enter a valid group name.'))
      return false
    }
    if (!groupId && matches(group).length>1) {
      show()
      toast(t('有多个同名分组，请选择一个。','Several groups have this name. Choose one.'))
      return false
    }
    return true
  }
  const open=button(t('选择分组','Choose group'),ChevronRight,show,'solo pick-group')
  const row=el('div','organize-group',el('label','',el('span','',label),input),open)
  function show() {
    const {body,close}=picker(t('选择分组','Choose group'),open)
    const search=searchInput('group-search',t('搜索或新建分组','Find or create group'),64)
    const list=el('div','organize-list')
    const current=value()
    function choose(group:Group) {
      picked=group
      input.value=group.label
      close()
    }
    function render() {
      list.replaceChildren()
      const text=search.value.trim()
      const results=choices.filter(g=>g.label.toLowerCase().includes(text.toLowerCase()))
      if (!text) results.unshift({label:''})
      if (text && validTag(text) && !groups.has(text)) {
        const create=button('',FolderPlus,()=>choose({label:text}),'group-create')
        create.append(el('bdi','cut',t('新建「'+text+'」','Create “'+text+'”')))
        list.append(create)
      }
      for (const g of results) {
        const item=button('',g.label?Folder:FolderMinus,()=>choose(g),'group-option')
        item.dataset.id=g.id ?? ''
        item.dataset.name=g.label
        item.append(el('bdi','',g.label || none))
        if (g.id && matches(g.label).length>1) item.append(el('small','',g.id.slice(-6)))
        const selected=current.group===g.label && (current.groupId ?? '')===(g.id ?? '')
        item.setAttribute('aria-pressed',String(selected))
        if (selected) item.append(icon(Check,18))
        list.append(item)
      }
    }
    search.oninput=render
    body.append(el('div','organize-query',icon(Search,18),search),list)
    render()
  }
  return {row,value,validate}
}

function tagField(h:Host) {
  const meta=hostMetadata(h)
  let tags=[...meta.tags ?? []]
  const label=t('标签','Tags')
  const summary=el('span','tag-summary')
  const open=button('',null,show,'pick-tags')
  open.append(el('span','',label),summary,icon(ChevronRight,18))
  function paint() {
    if (meta.tagsLocked) {
      open.disabled=true
      summary.textContent=t('只读，请在桌面编辑','Read-only · edit on desktop')
      return
    }
    summary.replaceChildren(...tags.slice(0,2).map(tag=>el('bdi','host-tag cut',tag)))
    if (!tags.length) summary.textContent=t('添加标签','Add tags')
    if (tags.length>2) summary.append(el('small','','+'+(tags.length-2)))
  }
  function show() {
    const {body,close}=picker(label,open)
    // The second page owns a separate draft. Back cancels it. Preserve the
    // exact order (including any duplicates) in existing desktop records.
    let draft=[...tags]
    const pool=new Set(prefs.hosts.flatMap(host=>hostMetadata(host).tags ?? []))
    const choices=[...pool].sort((a,b)=>a.localeCompare(b))
    const search=searchInput('tag-search',t('搜索或添加标签','Find or add tag'),hostTagLength)
    const apply=button(t('完成','Done'),null,()=>{tags=draft;paint();close()},'tags-apply')
    const selected=el('div','tag-selected')
    const list=el('div','organize-list')
    function add(tag:string) {
      if (draft.length>=hostTagLimit) return toast(t('最多可选 64 个标签。','Choose up to 64 tags.'))
      if (!validTag(tag)) return toast(t('请输入有效标签。','Enter a valid tag.'))
      if (!pool.has(tag)) {pool.add(tag);choices.unshift(tag)}
      if (!draft.includes(tag)) draft.push(tag)
      search.value=''
      render()
    }
    function render() {
      const text=search.value.trim()
      selected.replaceChildren()
      // Keep matching options within reach when many tags are already set.
      if (!text) for (const [i,tag] of draft.entries()) {
        const remove=button('',null,()=>{draft.splice(i,1);render()},'tag-remove')
        remove.dataset.tag=tag
        remove.setAttribute('aria-label',t('移除标签 ','Remove tag ')+tag)
        remove.append(el('span','host-tag',el('bdi','cut',tag),icon(X,15)))
        selected.append(remove)
      }
      list.replaceChildren()
      if (text && !pool.has(text)) {
        const create=button('',Plus,()=>add(text),'tag-add')
        create.append(el('bdi','cut',t('添加「'+text+'」','Add “'+text+'”')))
        list.append(create)
      }
      for (const tag of choices) {
        if (!tag.toLowerCase().includes(text.toLowerCase())) continue
        const picked=draft.includes(tag)
        const item=button('',Tag,()=>{
          if (!picked) return add(tag)
          draft=draft.filter(t=>t!==tag)
          render()
        },'tag-option')
        item.dataset.tag=tag
        item.setAttribute('aria-pressed',String(picked))
        item.append(el('bdi','',tag))
        if (picked) item.append(icon(Check,18))
        list.append(item)
      }
      if (!list.childElementCount && !draft.length)
        list.append(el('p','muted',t('输入标签名称，点加号添加。','Type a name and tap + to add a tag.')))
    }
    search.oninput=()=>{body.scrollTop=0;render()}
    search.onkeydown=e=>{
      if (e.key!=='Enter' || e.isComposing || e.keyCode===229) return
      e.preventDefault()
      if (search.value.trim()) add(search.value.trim())
    }
    body.append(el('div','organize-query',icon(Search,18),search,apply),selected,list)
    render()
  }
  paint()
  return {row:open,value:()=>[...tags]}
}

export function organize(h:Host,initialGroupId?:string) {
  const group=groupField(h,initialGroupId)
  const tags=tagField(h)
  return {
    groupRow:group.row,tagsRow:tags.row,
    values:()=>({...group.value(),tags:tags.value()}),
    validate:group.validate,
  }
}
