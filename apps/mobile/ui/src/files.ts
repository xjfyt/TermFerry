import { ArrowUp, ChevronRight, Download, Ellipsis, File, FileText, Folder, FolderPlus, House, Pencil, RefreshCw, Search, Trash2, Upload } from 'lucide'
import { identifier, request } from './bridge'
import { button, el, field, icon, sheet, t, toast } from './ui'
import './files.css'

type Entry = { name:string; kind:'dir'|'file'|'other'; size:number }
export type FileResult = { id:string; token:string } & (
  | { type:'directory'; path:string; entries:Entry[]; truncated:boolean }
  | { type:'preview'; path:string; text:string; truncated:boolean }
  | { type:'managed' }
  | { type:'fileError'; reason:string }
  | { type:'progress'|'transferred'; bytes:number; total:number }
)
type NativeFile = { token:string; ok:boolean; name?:string; size?:number; error?:string }
declare global {
  interface Window { termferryFileResult?:(result:NativeFile)=>void }
}

// One native document picker and private staging slot across all sessions.
// Only native code sees the local path. Match both the session and request
// when an operation completes after the drawer has been closed or reopened.
let current:Transfer|undefined
window.termferryFileResult=result=>current?.picked(result)
const limit=128*1024*1024

function fileSize(n:number) {
  if (n<1024) return n+' B'
  if (n<1024*1024) return (n/1024).toFixed(1)+' KiB'
  return (n/(1024*1024)).toFixed(1)+' MiB'
}

function message(reason:string) {
  switch (reason) {
    case 'exists':return t('远端已存在同名项，未覆盖。请换一个名称。','That name already exists. Nothing was overwritten. Choose another name.')
    case 'limit':return t('单个文件不能超过 128 MiB。','Files must be 128 MiB or smaller.')
    case 'storage':return t('本机文件操作失败，请检查权限和剩余空间。','Check device permissions and free space.')
    case 'binary':return t('无法预览此文件。可返回目录后点下载图标。','No text preview. Return to the folder to download this file.')
    case 'timeout':return t('文件操作超时，请重试。','File operation timed out. Try again.')
    case 'unsupported':return t('服务器或文件类型不支持此操作。','The server or file type does not support this operation.')
    case 'busy':return t('正在处理其他文件请求，请重试。','File request in progress. Try again.')
    default:return t('文件操作失败。请检查路径和访问权限。','File operation failed. Check the path and permissions.')
  }
}

function child(dir:string,name:string) { return (dir==='/'?'':dir)+'/'+name }

function validName(dir:string,name:string) {
  const utf8=new TextEncoder()
  return !!name.trim() && name!=='.' && name!=='..' &&
    !/[\\/\x00-\x1f\x7f-\x9f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/u.test(name) &&
    utf8.encode(name).length<=255 && utf8.encode(child(dir,name)).length<=4096
}

type Change={action:'mkdir'|'rename'|'remove';path:string;kind:'dir'|'file';name?:string}

// The server rechecks the canonical path, type and destination on every
// change. The listing may be incomplete or stale when the user confirms.
function editEntry(dir:string,entries:Entry[],apply:(change:Change)=>void,item?:Entry) {
  const kind=item?.kind==='file'?'file':'dir'
  const path=item?child(dir,item.name):dir
  const {body,foot,close,dialog}=sheet(item?t('文件操作','File actions'):t('新建目录','New folder'),'file-editor')
  const location=el('bdi','target-path',path)
  const cancel=button(t('取消','Cancel'),null,close,'subtle')
  function rename() {
    const input=field(kind==='dir'?t('目录名','Folder name'):t('文件名','File name'),item?.name,255)
    input.className='entry-name'
    const error=el('p','transfer-error')
    error.role='alert'
    const form=el('form','fields',el('label','',input.placeholder,input),error)
    const submit=button(item?t('重命名','Rename'):t('创建','Create'),null,()=>form.requestSubmit(),'primary')
    form.onsubmit=event=>{
      event.preventDefault()
      if (!dialog.open) return
      const name=input.value
      if (!validName(dir,name)) error.textContent=t('请输入有效名称，最多 255 字节。','Enter a valid name up to 255 bytes.')
      else if (entries.some(v=>v.name===name)) error.textContent=message('exists')
      else {
        close()
        apply(item?{action:'rename',kind,path,name}:{action:'mkdir',kind,path:child(dir,name)})
      }
    }
    input.oninput=()=>{error.textContent=''}
    body.replaceChildren(location,form)
    foot.replaceChildren(cancel,submit)
  }
  function remove() {
    body.replaceChildren(location,el('p','muted',kind==='dir'?
      t('确定永久删除该目录？只可删除空目录。','Permanently delete this folder? Only empty folders can be removed.'):
      t('确定永久删除这个远端文件？此操作无法撤销。','Permanently delete this remote file? This cannot be undone.')))
    foot.replaceChildren(cancel,button(t('删除','Delete'),Trash2,()=>{
      if (!dialog.open) return
      close()
      apply({action:'remove',kind,path})
    },'danger'))
  }
  if (item) body.append(location,el('div','entry-actions',
    button(t('重命名','Rename'),Pencil,rename,'subtle rename-entry'),
    button(t('删除','Delete'),Trash2,remove,'red remove-entry')))
  else rename()
  return dialog
}

class Transfer {
  readonly token=identifier()
  readonly id:string
  private readonly dialog:HTMLDialogElement
  private readonly body:HTMLElement
  private readonly refresh:()=>void
  private phase:'pick'|'confirm'|'copy'|'cancel'|'export'|'done'='pick'
  private progress=el('progress')
  private bytes=el('span','muted')
  private name=''

  constructor(id:string,dialog:HTMLDialogElement,body:HTMLElement,refresh:()=>void) {
    this.id=id
    this.dialog=dialog
    this.body=body
    this.refresh=refresh
  }

  private get active() { return this.dialog.open && current===this }
  private get uploading() { return this.uploadTo!==undefined }
  private uploadTo?:{dir:string; entries:Entry[]}

  begin(dir:string,entries:Entry[],download?:Entry) {
    if (current) return toast(message('busy'))
    current=this
    if (download) {
      if (download.size>limit) return this.finish('limit')
      this.copy(dir,download.name,download.size)
    } else {
      this.uploadTo={dir,entries}
      this.wait(t('正在选择本机文件…','Selecting a file…'))
      this.send('pickUpload')
    }
  }

  private send(op:string,data:object={}) {
    const phase=this.phase
    void request(op,{token:this.token,...data}).catch(error=>{
      // The user can close the panel before WKWebView returns a rejection.
      // A rejected start will never have a terminal event from Rust.
      if (!this.active) return this.release()
      if (phase==='copy' && this.phase==='cancel') this.finish('cancelled')
      else if (this.phase===phase) this.finish(error.message)
    })
  }

  private wait(label:string) {
    this.body.replaceChildren(el('div','working',el('span','spinner'),label))
  }

  picked(result:NativeFile) {
    if (!this.active || result.token!==this.token || (this.phase!=='pick' && this.phase!=='export')) return
    if (!result.ok) return this.finish(result.error || 'storage')
    if (this.phase==='export') return this.finish()
    const {name,size}=result
    if (typeof name!=='string' || size===undefined || !Number.isSafeInteger(size) || size<0)
      return this.finish('storage')
    if (size>limit) return this.finish('limit')
    this.phase='confirm'
    const {dir,entries}=this.uploadTo!
    const filename=field(t('输入文件名','Enter a filename'),name,255)
    filename.className='upload-name'
    const error=el('p','transfer-error')
    error.role='alert'
    const submit=button(t('确认上传','Upload'),Upload,()=>{
      const dest=filename.value
      if (!validName(dir,dest)) {
        error.textContent=t('请填写有效的文件名。','Enter a valid filename.')
      } else if (entries.some(entry=>entry.name===dest)) error.textContent=message('exists')
      else this.copy(dir,dest,size)
    },'primary confirm-upload')
    filename.oninput=()=>{error.textContent=''}
    this.body.replaceChildren(
      el('div','transfer-target',el('strong','',t('上传到','Upload to')),el('bdi','',dir)),
      el('label','transfer-name',t('远端文件名','Remote filename')+' · '+fileSize(size),filename),
      error,el('p','transfer-note',t('不会覆盖远端同名文件。','Existing files will not be overwritten.')),
      el('div','transfer-actions',button(t('取消','Cancel'),null,()=>this.finish('cancelled'),'subtle cancel-transfer'),submit))
  }

  private copy(dir:string,name:string,size:number) {
    this.phase='copy'
    this.name=name
    const label=this.uploading?t('正在上传','Uploading'):t('正在下载','Downloading')
    this.progress.setAttribute('aria-label',label)
    this.update(0,size)
    const cancel=button(t('取消传输','Cancel transfer'),null,()=>this.cancel(),'subtle cancel-transfer')
    this.body.replaceChildren(el('div','transfer-status',
      el('strong','',label),el('bdi','',name),this.progress,this.bytes,
      el('span','muted',t('关闭文件面板将取消传输。','Closing this panel cancels the transfer.')),cancel))
    this.send(this.uploading?'upload':'download',{id:this.id,path:child(dir,name)})
  }

  private cancel() {
    if (this.phase!=='copy') return
    this.phase='cancel'
    this.wait(t('正在取消…','Cancelling…'))
    this.requestCancellation(2)
  }

  private requestCancellation(retries:number) {
    if (this.phase!=='cancel') return
    void request('cancel',{id:this.id,token:this.token}).catch(error=>{
      if (this.phase!=='cancel') return
      if (error.message==='closed') return this.active ? this.finish('cancelled') : this.release()
      if (error.message==='busy' && retries>0) {
        window.setTimeout(()=>this.requestCancellation(retries-1),150)
        return
      }
      // A rejected cancellation does not prove the write has stopped.
      if (!this.active) return
      this.phase='copy'
      this.body.replaceChildren(el('p','transfer-error',message('busy')),
        button(t('重试取消','Retry cancellation'),null,()=>this.cancel(),'subtle cancel-transfer'))
    })
  }

  private update(bytes:number,total:number) {
    this.progress.max=Math.max(total,1)
    this.progress.value=bytes
    this.bytes.textContent=fileSize(bytes)+' / '+fileSize(total)
  }

  handle(frame:FileResult) {
    if (frame.id!==this.id || frame.token!==this.token ||
        (this.phase!=='copy' && this.phase!=='cancel')) return
    if (!this.active) {
      if (frame.type==='transferred' || frame.type==='fileError') this.release()
      return
    }
    if (frame.type==='fileError') return this.finish(frame.reason)
    if (frame.type==='progress') this.update(frame.bytes,frame.total)
    if (frame.type!=='transferred') return
    if (this.uploading) return this.finish()
    if (this.phase==='cancel') return this.finish('cancelled')
    this.phase='export'
    this.wait(t('请选择保存位置…','Choose a save location…'))
    this.send('exportDownload',{name:this.name})
  }

  private finish(reason?:string) {
    if (!this.active) return
    this.release()
    if (reason && reason!=='cancelled') {
      this.body.replaceChildren(el('p','transfer-error',message(reason)),
        button(t('返回目录','Back to folder'),ArrowUp,this.refresh,'subtle back-files'))
    } else {
      this.refresh()
      if (!reason) toast(this.uploading?t('上传完成','Upload complete'):t('已保存文件','File saved'))
    }
  }

  dismiss(dialog:HTMLDialogElement) {
    if (dialog!==this.dialog) return
    // Keep the staged payload until Rust has acknowledged cancellation.
    if (this.phase==='copy') this.cancel()
    else if (this.phase!=='cancel') this.release()
  }

  release() {
    if (current!==this) return
    current=undefined
    this.phase='done'
    void request('discardFile',{token:this.token}).catch(()=>{})
  }
}

export class Files {
  private dir='.'
  private token=''
  private show?:(result:FileResult)=>void
  private dialog?:HTMLDialogElement
  private editor?:HTMLDialogElement
  private readonly id:string

  constructor(id:string) { this.id=id }

  private dismiss() {
    this.token=''
    this.show=undefined
    this.editor?.close()
    this.editor=undefined
    if (this.dialog) {
      current?.dismiss(this.dialog)
      this.dialog.close()
      this.dialog=undefined
    }
  }

  close() {
    // Session teardown also stops Rust's jobs, so no more frames will arrive.
    this.dismiss()
    if (current?.id===this.id) current.release()
  }

  handle(frame:FileResult) {
    if (current?.token===frame.token) return current.handle(frame)
    if (this.dialog?.open && this.token===frame.token && this.id===frame.id) {
      this.token=''
      this.show?.(frame)
    }
  }

  open(title:string) {
    if (this.dialog?.open) return
    this.dismiss()
    const {body,dialog}=sheet('SFTP · '+title,'files')
    this.dialog=dialog
    dialog.onclose=()=>{ if (this.dialog===dialog) this.dismiss() }
    let editing=false
    const send=(op:'manage'|'list'|'preview',params:{path:string}|Change)=>{
      if (this.token || !dialog.open || this.dialog!==dialog) return
      editing=op==='manage'
      const token=this.token=identifier()
      body.replaceChildren(el('div','working',el('span','spinner'),
        editing?t('正在更新远端目录…','Updating remote folder…'):t('正在读取…','Loading…')))
      void request(op,{id:this.id,token,...params}).catch(error=>this.handle({
        type:'fileError',id:this.id,token,reason:error.message
      }))
    }
    const load=(path:string,preview=false)=>send(preview?'preview':'list',{path})
    const home=()=>load('.')
    const refresh=()=>load(this.dir)
    const here=()=>button(t('返回目录','Back to folder'),ArrowUp,refresh,'subtle back-files')
    this.show=result=>{
      if (result.type==='managed') {
        refresh()
        toast(t('远端目录已更新','Remote folder updated'))
        return
      }
      if (result.type==='fileError') {
        const explanation=editing && result.reason==='timeout'?
          t('操作结果未知，请刷新目录并核对后再继续。','Result unknown. Refresh and verify the folder before continuing.'):
          message(result.reason)
        body.replaceChildren(el('p','transfer-error',explanation),el('div','row',here(),
          button(t('主目录','Home'),House,home,'subtle')))
        return
      }
      if (result.type==='preview') {
        body.replaceChildren(el('div','row',here(),el('bdi','cut',result.path)))
        if (result.truncated) body.append(el('p','muted',t('仅显示开头的文本，最多 64 KiB。','Showing the beginning of this file, up to 64 KiB.')))
        body.append(el('pre','file-preview',result.text || t('空文件','Empty file')))
        return
      }
      if (result.type!=='directory') return
      this.dir=result.path
      const edit=(file?:Entry)=>{
        if (!dialog.open || this.editor?.open) return
        this.editor=editEntry(result.path,result.entries,change=>send('manage',change),file)
      }
      const transfer=(file?:Entry)=>new Transfer(this.id,dialog,body,refresh).begin(this.dir,result.entries,file)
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
        for (const file of sorted) {
          const {name,kind,size}=file
          if (!name.toLowerCase().includes(input.value.trim().toLowerCase())) continue
          const folder=kind==='dir'
          const item=button('',null,()=>load(child(this.dir,name),!folder),'entry')
          item.disabled=kind==='other'
          item.append(icon(folder?Folder:kind==='file'?FileText:File),
            el('bdi','',name),folder?icon(ChevronRight):el('small','',kind==='file'?fileSize(size):'—'))
          const row=el('div','entry-row',item)
          if (kind==='file') row.append(button(t('下载','Download')+' '+name,Download,()=>transfer(file),'solo download'))
          if (kind!=='other') row.append(button(t('更多操作','More actions')+' '+name,Ellipsis,()=>edit(file),'solo manage-entry'))
          entries.append(row)
        }
        if (!entries.childElementCount) entries.append(el('p','muted',
          input.value?t('没有匹配项','No matches'):t('空目录','Empty directory')))
      }
      input.oninput=render
      render()
      const tools=el('div','file-actions',el('div','quick',icon(Search),input),
        button(t('新建目录','New folder'),FolderPlus,()=>edit(),'solo new-folder'),
        button(t('上传','Upload'),Upload,()=>transfer(),'primary upload'))
      body.replaceChildren(heading,tools,entries,
        el('p','muted',result.truncated?t('仅显示部分目录项。','Only some entries are shown.'):
          t('点按文件预览文本 · 单个文件最多传输 128 MiB','Tap to preview text · Transfer up to 128 MiB per file')))
    }
    refresh()
  }
}
