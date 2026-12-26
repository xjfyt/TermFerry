import { ArrowUp, Download, ListChecks, RefreshCw, Search, Square, SquareCheck } from 'lucide'
import { fileSize, limit, message, validName, type Entry } from './file-meta'
import { button, el, field, icon, t } from './ui'

export type QueueStep={
  position:string
  stopped:boolean
  complete:(reason:string|undefined,released:boolean)=>void
}

type Start=(entry:Entry,step:QueueStep)=>void
type Outcome={entry:Entry;reason?:string}

// The next transfer only starts once both Rust and the native staging slot
// for the previous token are finished. No local paths or file bytes here.
function download(body:HTMLElement,files:Entry[],start:Start,refresh:()=>void) {
  const results:Outcome[]=[]
  function next() {
    const entry=files[results.length]
    const step:QueueStep={
      position:(results.length+1)+' / '+files.length,
      stopped:false,
      complete(reason,released) {
        results.push({entry,reason})
        if (released && !step.stopped && results.length<files.length) return next()
        for (const skipped of files.slice(results.length)) results.push({entry:skipped,reason:'cancelled'})
        const saved=results.filter(v=>!v.reason).length
        const failed=results.filter(v=>v.reason && v.reason!=='cancelled')
        const skipped=results.length-saved-failed.length
        const summary=el('strong','batch-summary',t(
          '已保存 '+saved+' · 失败 '+failed.length+' · 已跳过 '+skipped,
          'Saved '+saved+' · Failed '+failed.length+' · Skipped '+skipped))
        summary.role='status'
        const items=el('div','entries batch-results')
        for (const {entry,reason} of results) {
          const status=reason==='cancelled'?'skipped':reason?'failed':'saved'
          const text=reason==='cancelled'?t('已跳过','Skipped'):reason?message(reason):t('已保存','Saved')
          items.append(el('div','batch-item '+status,el('bdi','',entry.name),el('small','',text)))
        }
        const actions=el('div','transfer-actions',button(t('返回目录','Back to folder'),ArrowUp,refresh,'subtle back-files'))
        if (released && failed.length) actions.append(button(t('重试失败项','Retry failed'),RefreshCw,
          ()=>download(body,failed.map(v=>v.entry),start,refresh),'primary retry-failed'))
        body.replaceChildren(summary)
        if (!released) body.append(el('p','transfer-error',
          t('无法确认临时文件已释放，队列已停止。','Could not confirm file cleanup. The queue has stopped.')))
        body.append(items,actions)
        body.scrollTop=0
      }
    }
    start(entry,step)
  }
  next()
}

export function batchButton(body:HTMLElement,dir:string,entries:Entry[],filter:HTMLInputElement,start:Start,refresh:()=>void) {
  const candidates=new Map<string,Entry>()
  for (const file of entries) {
    if (file.kind==='file' && file.size<=limit && validName(dir,file.name)) candidates.set(file.name,file)
  }
  const open=button(t('批量下载','Batch download'),ListChecks,select,'solo batch-open')
  open.disabled=candidates.size===0
  function select() {
    const previous=Array.from(body.childNodes)
    const back=button(t('取消','Cancel'),null,()=>body.replaceChildren(...previous),'subtle batch-back')
    const input=field(t('筛选文件','Filter files'),filter.value)
    input.setAttribute('aria-label',input.placeholder)
    const files=el('div','entries')
    const selected=new Set<Entry>()
    const submit=button('',Download,()=>download(body,Array.from(selected),start,refresh),'primary batch-start')
    const visible=new Map<Entry,HTMLButtonElement>()
    const toggle=button('',null,()=>{
      const clear=allSelected()
      for (const file of visible.keys()) {
        if (clear) selected.delete(file)
        else selected.add(file)
      }
      update()
    },'subtle batch-visible')
    function allSelected() {
      return visible.size>0 && Array.from(visible.keys()).every(file=>selected.has(file))
    }
    function update() {
      toggle.textContent=allSelected()?t('取消全选','Deselect all'):t('全选','Select all')
      toggle.disabled=!visible.size
      submit.disabled=!selected.size
      submit.replaceChildren(icon(Download),t('下载','Download')+' ('+selected.size+')')
      for (const [file,item] of visible) {
        const checked=selected.has(file)
        if (item.getAttribute('aria-checked')===String(checked)) continue
        item.setAttribute('aria-checked',String(checked))
        item.firstElementChild!.replaceWith(icon(checked?SquareCheck:Square))
      }
    }
    function render() {
      files.replaceChildren()
      visible.clear()
      const query=input.value.trim().toLowerCase()
      for (const file of candidates.values()) {
        if (!file.name.toLowerCase().includes(query)) continue
        const item=button('',Square,()=>{
          if (selected.has(file)) selected.delete(file)
          else selected.add(file)
          update()
        },'entry batch-entry')
        item.setAttribute('role','checkbox')
        item.append(el('bdi','',file.name),el('small','',fileSize(file.size)))
        visible.set(file,item)
        files.append(el('div','entry-row',item))
      }
      if (!visible.size) files.append(el('p','muted',t('没有匹配项','No matches')))
      files.scrollTop=0
      update()
    }
    input.oninput=render
    render()
    body.replaceChildren(el('div','row',back,el('bdi','file-path',dir),toggle),
      el('div','file-actions',el('div','quick',icon(Search),input),submit),files,
      el('p','muted',t('只列出不超过 128 MiB 的普通文件。逐个选择保存位置。全选仅作用于筛选结果。',
        'Regular files up to 128 MiB. Choose a save location for each file. Select all applies to filtered results.')))
    body.scrollTop=0
  }
  return open
}
