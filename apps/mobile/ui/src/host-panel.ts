import { ArrowLeft, ChevronLeft, Cloud, Smartphone } from 'lucide'
import { button, el, icon, sheet, t } from './ui'
import { inCloud } from './store'
import './host-panel.css'

let current:{dialog:HTMLDialogElement;dismiss:(next?:()=>void)=>void}|undefined
let child:(()=>void)|undefined

// Nested choices live inside the side panel. Never replace the original
// form, scroll offset or browser selection on a size class change.
export function picker(title:string,from:HTMLButtonElement) {
  const dialog=from.closest<HTMLDialogElement>('dialog.editor')!
  child?.()
  const body=el('div','picker-body')
  const base=Array.from(dialog.children) as HTMLElement[]
  const close=()=>{
    if (child!==close) return
    child=undefined
    for (const n of base) n.inert=false
    page.remove()
    if (dialog.open) from.focus({preventScroll:true})
  }
  const back=button(t('返回','Back'),ChevronLeft,close,'solo picker-back')
  const page=el('section','editor-picker',el('header','sheet-head',back,el('h2','cut',title)),body)
  page.setAttribute('aria-label',title)
  for (const n of base) n.inert=true
  dialog.append(page)
  child=close
  back.focus({preventScroll:true})
  return {body,close}
}

export function leaveEditor(next?:()=>void) {
  if (current?.dialog.open) current.dismiss(next)
  else next?.()
}

export function editorPanel(title:string,onClose:()=>void) {
  const root=document.getElementById('app')!
  const previous=document.activeElement
  const {body,foot,dialog}=sheet(title,'editor',root)
  const head=dialog.querySelector('header')!
  const back=button(t('关闭','Close'),ArrowLeft,()=>dismiss(),'solo editor-close')
  head.replaceChildren(back,el('h2','cut',title),
    el('span','editor-library',icon(inCloud?Cloud:Smartphone,15),inCloud?t('账号资料','Account'):t('本机资料','Device')))
  let changed=()=>false
  const narrow=matchMedia('(max-width:759px)')
  const others=Array.from(root.children).filter(n=>n!==dialog) as HTMLElement[]
  const resize=()=>{
    for (const n of others) n.inert=narrow.matches
    if (narrow.matches && !dialog.contains(document.activeElement)) back.focus({preventScroll:true})
  }
  function release() {
    if (current?.dialog!==dialog) return
    current=undefined
    child?.()
    narrow.removeEventListener('change',resize)
    root.removeEventListener('click',navigate,true)
    root.removeAttribute('data-editor')
    for (const n of others) n.inert=false
    onClose()
    if (previous instanceof HTMLElement && previous.isConnected) previous.focus({preventScroll:true})
  }
  function close() {
    if (!dialog.open) return
    dialog.close()
    dialog.remove()
    release()
  }
  function dismiss(next?:()=>void) {
    if (!dialog.open || dialog.getAttribute('aria-busy')==='true') return
    if (child && !next) return child()
    const finish=()=>{
      if (!dialog.open) return
      close()
      next?.()
    }
    if (!changed() && !child) return finish()
    if (document.querySelector('.editor-discard[open]')) return
    const confirm=sheet(t('放弃更改？','Discard changes?'),'alert editor-discard')
    confirm.body.append(el('p','muted',t('这台主机的更改尚未保存。','This host has unsaved changes.')))
    confirm.foot.append(button(t('继续编辑','Keep editing'),null,confirm.close,'subtle'),
      button(t('放弃','Discard'),null,()=>{confirm.close();finish()},'danger'))
  }
  // On a tablet the directory stays usable. Guard real navigation, including
  // switching to a terminal, so the next click cannot submit a hidden draft.
  function navigate(e:MouseEvent) {
    if (!(e.target instanceof Element) || dialog.contains(e.target)) return
    const link=e.target.closest<HTMLElement>('.nav button,.term-head button')
    if (!link) return
    e.stopPropagation()
    e.preventDefault()
    dismiss(()=>{if (link.isConnected) link.click()})
  }
  current={dialog,dismiss}
  root.dataset.editor=''
  root.addEventListener('click',navigate,true)
  dialog.addEventListener('cancel',e=>{e.preventDefault();dismiss()})
  dialog.addEventListener('close',release,{once:true})
  narrow.addEventListener('change',resize)
  resize()
  back.focus({preventScroll:true})
  return {dialog,body,foot,close,track:(dirty:()=>boolean)=>{changed=dirty}}
}
