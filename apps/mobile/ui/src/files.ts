import { ArrowUp, ChevronRight, File, FileText, Folder, House, RefreshCw, Search } from 'lucide'
import { identifier, request } from './bridge'
import { button, el, field, icon, sheet, t } from './ui'

type Entry = { name:string; kind:'dir'|'file'|'other'; size:number }
type Result = { id:string; token:string } & (
  | { type:'directory'; path:string; entries:Entry[]; truncated:boolean }
  | { type:'preview'; path:string; text:string; truncated:boolean }
  | { type:'fileError'; reason:string }
)
export type FileResult=Result

function fileSize(n:number) {
  if (n<1024) return n+' B'
  if (n<1024*1024) return (n/1024).toFixed(1)+' KiB'
  return (n/(1024*1024)).toFixed(1)+' MiB'
}

// Never interpolate an entry into a shell command. Only a user-selected
// regular file can be requested for display as plain text.
export class Files {
  private dir='.'
  private token=''
  private show?:(result:Result)=>void
  private dialog?:HTMLDialogElement
  private readonly id:string

  constructor(id:string) { this.id=id }

  close() {
    this.token=''
    this.show=undefined
    this.dialog?.close()
    this.dialog=undefined
  }

  handle(frame:Result) {
    if (this.dialog?.open && this.token===frame.token && this.id===frame.id) {
      this.token=''
      this.show?.(frame)
    }
  }

  open(title:string) {
    if (this.dialog?.open) return
    this.close() // Invalidate a prior dialog before its asynchronous close event.
    const {body,dialog}=sheet('SFTP · '+title,'files')
    this.dialog=dialog
    dialog.onclose=()=>{ if (this.dialog===dialog) this.close() }
    const load=(path:string,preview=false)=>{
      if (this.token) return
      const token=this.token=identifier()
      const op=preview?'preview':'list'
      body.replaceChildren(el('div','working',el('span','spinner'),t('正在读取…','Loading…')))
      void request(op,{id:this.id,token,path}).catch(()=>this.handle({
        type:'fileError',id:this.id,token,reason:'busy'
      }))
    }
    const home=()=>load('.')
    const refresh=()=>load(this.dir)
    const here=()=>button(t('返回目录','Back to folder'),ArrowUp,refresh,'subtle')
    this.show=result=>{
      if (result.type==='fileError') {
        const message=result.reason==='binary'?t('无法预览二进制文件或非 UTF-8 文本。','Preview requires a UTF-8 text file.'):
          result.reason==='timeout'?t('读取超时','Request timed out'):
          result.reason==='unsupported'?t('服务器或文件类型不支持此操作。','The server or file type does not support this operation.'):
          result.reason==='busy'?t('正在处理其他文件请求，请重试。','File request in progress. Try again.'):
          t('无法读取。请检查文件类型或访问权限。','Check the file type and permissions.')
        body.replaceChildren(el('p','muted',message),el('div','row',here(),
          button(t('主目录','Home'),House,home,'subtle')))
        return
      }
      if (result.type==='preview') {
        body.replaceChildren(el('div','row',here(),el('bdi','cut',result.path)))
        if (result.truncated) body.append(el('p','muted',t('仅显示开头的文本，最多 64 KiB。','Showing the beginning of this file, up to 64 KiB.')))
        body.append(el('pre','file-preview',result.text || t('空文件','Empty file')))
        return
      }
      this.dir=result.path
      const parent=button(t('上级目录','Parent folder'),ArrowUp,()=>{
        load(this.dir.slice(0,this.dir.lastIndexOf('/')) || '/')
      },'solo')
      parent.disabled=this.dir==='/'
      const heading=el('div','row',parent,el('bdi','file-path',this.dir),
        button(t('主目录','Home'),House,home,'solo'),
        button(t('刷新','Refresh'),RefreshCw,refresh,'solo'))
      const input=field(t('筛选文件','Filter files'))
      input.setAttribute('aria-label',input.placeholder)
      const entries=el('div','entries')
      const sorted=result.entries.sort((a,b)=>Number(b.kind==='dir')-Number(a.kind==='dir') ||
        a.name.localeCompare(b.name))
      const render=()=>{
        entries.replaceChildren()
        for (const {name,kind,size} of sorted) {
          if (!name.toLowerCase().includes(input.value.trim().toLowerCase())) continue
          const folder=kind==='dir'
          const path=(this.dir==='/'?'':this.dir)+'/'+name
          const item=button('',null,()=>load(path,!folder),'entry')
          item.disabled=kind==='other'
          item.append(icon(folder?Folder:kind==='file'?FileText:File),
            el('bdi','',name),folder?icon(ChevronRight):el('small','',kind==='file'?fileSize(size):'—'))
          entries.append(item)
        }
        if (!entries.childElementCount) entries.append(el('p','muted',
          input.value?t('没有匹配项','No matches'):t('空目录','Empty directory')))
      }
      input.oninput=render
      render()
      body.replaceChildren(heading,el('div','quick',icon(Search),input),entries,
        el('p','muted',result.truncated?t('仅显示部分目录项。','Only some entries are shown.'):
          t('只读浏览 · 点按文件预览文本','Read-only · Tap a file to preview text')))
    }
    refresh()
  }
}
