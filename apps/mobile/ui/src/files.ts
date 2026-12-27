import { ArrowUp, ChevronRight, Download, Ellipsis, File, FileText, Folder, FolderPlus, House, Pencil, RefreshCw, Search, Trash2, Upload } from 'lucide'
import { identifier, request } from './bridge'
import { button, el, field, icon, sheet, t, toast } from './ui'
import { batchButton, type QueueStep } from './download-queue'
import { child, fileSize, limit, message, validName, type Entry } from './file-meta'
import { directoryPath } from './model'
import './files.css'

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

type Change={action:'mkdir'|'rename'|'remove';path:string;kind:'dir'|'file';name?:string}

function goToFolder(dir:string,load:(path:string)=>void) {
  const {body,foot,close,dialog}=sheet(t('前往目录','Go to folder'),'file-editor file-location')
  const input=field('/var/log',dir,8192)
  input.enterKeyHint='go'
  input.dir='ltr'
  const error=el('p','transfer-error')
  error.role='alert'
  const form=el('form','fields',el('label','',t('远端绝对路径','Absolute remote path'),input),error)
  form.onsubmit=e=>{
    e.preventDefault()
    if (!dialog.open) return
    const path=directoryPath(input.value)
    if (!path) {
      error.textContent=t('请输入以 / 开头的完整路径，不含 . 或 .. 路径段。','Start with / and omit . and .. path segments.')
      return input.focus()
    }
    close()
    load(path)
  }
  input.oninput=()=>{error.textContent=''}
  body.append(form)
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),
    button(t('前往','Go'),null,()=>form.requestSubmit(),'primary'))
  input.focus()
  input.select()
  return dialog
}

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
  private cancelRequested=false
  private progress=el('progress')
  private bytes=el('span','muted')
  private name=''

  constructor(id:string,dialog:HTMLDialogElement,body:HTMLElement,refresh:()=>void,private readonly batch?:QueueStep) {
    this.id=id
    this.dialog=dialog
    this.body=body
    this.refresh=refresh
  }

  private get active() { return this.dialog.open && current===this }
  private get uploading() { return this.uploadTo!==undefined }
  private uploadTo?:{dir:string; entries:Entry[]}

  begin(dir:string,entries:Entry[],download?:Entry) {
    if (current) {
      if (this.batch) {
        this.batch.stopped=true
        return this.batch.complete('busy',true)
      }
      return toast(message('busy'))
    }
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
    const batch=this.batch
    const cancel=button(batch?t('跳过','Skip'):t('取消传输','Cancel transfer'),
      null,()=>this.cancel(),'subtle cancel-transfer')
    const controls=el('div','transfer-actions',cancel)
    if (batch) controls.append(button(t('停止队列','Stop queue'),null,()=>{
      batch.stopped=true
      this.cancel()
    },'red batch-stop'))
    this.body.scrollTop=0
    this.body.replaceChildren(el('div','transfer-status',
      el('strong','',batch?label+' · '+batch.position:label),el('bdi','',name),this.progress,this.bytes,
      el('span','muted',t('关闭文件面板将取消传输。','Closing this panel cancels the transfer.')),controls))
    this.send(this.uploading?'upload':'download',{id:this.id,path:child(dir,name)})
  }

  private cancel() {
    if (this.phase!=='copy') return
    // If the cancellation request itself is rejected, the transfer may
    // still finish before a retry. Do not show a save dialog after Skip.
    this.cancelRequested=true
    this.phase='cancel'
    this.wait(t('正在取消…','Cancelling…'))
    this.requestCancellation(2)
  }

  private requestCancellation(retries:number) {
    if (this.phase!=='cancel') return
    void request('cancel',{id:this.id,token:this.token}).catch(error=>{
      if (this.phase!=='cancel') return
      if (error.message==='closed') {
        if (this.active) this.finish('cancelled')
        else void this.release()
        return
      }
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
    if (this.cancelRequested) return this.finish('cancelled')
    this.phase='export'
    this.wait(t('请选择保存位置…','Choose a save location…'))
    const batch=this.batch
    if (batch) {
      const stop=button(t('本项结束后停止','Stop after this file'),null,()=>{
        batch.stopped=true
        stop.disabled=true
      },'subtle batch-stop')
      this.body.append(el('bdi','batch-export',batch.position+' · '+this.name),stop)
    }
    this.send('exportDownload',{name:this.name})
  }

  private finish(reason?:string) {
    if (!this.active) return
    const released=this.release()
    if (this.batch) {
      void released.then(ok=>{
        if (this.dialog.open) this.batch?.complete(reason,ok)
      })
      return
    }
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
    if (current!==this) return Promise.resolve(false)
    current=undefined
    this.phase='done'
    return request('discardFile',{token:this.token}).then(()=>true,()=>false)
  }
}

// The file workspace occupies the content row. Keep the tab strip usable
// without letting a click through to the terminal behind the file list.
let fileRoot:HTMLElement
let panelChanged:(visible:boolean)=>void
export function initFilePanel(root:HTMLElement,header:HTMLElement,changed:typeof panelChanged) {
  fileRoot=root
  panelChanged=changed
  header.addEventListener('click',event=>{
    const panel=root.querySelector<HTMLDialogElement>('dialog.files[open]')
    if (!panel || !(event.target instanceof Element) || !event.target.closest('button')) return
    if (current) {
      event.stopImmediatePropagation()
      toast(t('请先完成或取消文件传输。','Finish or cancel the transfer first.'))
      return
    }
    // The session picker and a cancelled close confirmation are temporary.
    // Only actual navigation away from this workspace dismisses the panel.
  },true)
}

export class Files {
  private dir:string
  private token=''
  private show?:(result:FileResult)=>void
  private dialog?:HTMLDialogElement
  private editor?:HTMLDialogElement
  private readonly id:string

  constructor(id:string,initialPath?:string) {
    this.id=id
    // The saved path is only the first SFTP listing. Later visits to the
    // same session remember the last folder the server actually returned.
    this.dir=initialPath && directoryPath(initialPath) || '.'
  }

  leave() {
    this.dialog?.close()
  }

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
    const {body,dialog}=sheet('SFTP · '+title,'files',fileRoot)
    this.dialog=dialog
    panelChanged(true)
    dialog.onclose=()=>{
      if (this.dialog===dialog) this.dismiss()
      if (!fileRoot.querySelector('dialog.files[open]')) panelChanged(false)
    }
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
      const path=button('',null,()=>{
        if (dialog.open && !this.editor?.open) this.editor=goToFolder(this.dir,load)
      },'file-path')
      path.title=t('前往目录','Go to folder')
      path.setAttribute('aria-label',path.title+' · '+this.dir)
      path.append(el('bdi','cut',this.dir))
      const heading=el('div','row',parent,path,
        button(t('主目录','Home'),House,home,'solo'),
        button(t('刷新','Refresh'),RefreshCw,refresh,'solo'))
      const input=field(t('筛选文件','Filter files'))
      input.setAttribute('aria-label',input.placeholder)
      const entries=el('div','entries')
      const sorted=result.entries.sort((a,b)=>Number(b.kind==='dir')-Number(a.kind==='dir') ||
        a.name.localeCompare(b.name))
      heading.append(batchButton(body,this.dir,sorted,input,(entry,step)=>{
        new Transfer(this.id,dialog,body,refresh,step).begin(result.path,result.entries,entry)
      },refresh))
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
