/// <reference types="vite/client" />
import { createElement, X } from 'lucide'

export let zh = true
export const t = (chinese: string, english: string) => zh ? chinese : english
export function language(value: string) {
  zh = value === 'zh' || (value === 'system' && navigator.language.startsWith('zh'))
  document.documentElement.lang = zh ? 'zh-CN' : 'en'
}

type Icon = Parameters<typeof createElement>[0]
export function icon(name: Icon, size=20) {
  return createElement(name, { width:size, height:size, 'aria-hidden':'true', 'stroke-width':1.8 })
}

export function el<T extends keyof HTMLElementTagNameMap>(tag:T, cls='', ...nodes:(Node|string)[]) {
  const node = document.createElement(tag)
  node.className = cls
  node.append(...nodes)
  return node
}

export function button(label:string, glyph:Icon|null, run:()=>void, cls='') {
  const b=el('button',cls)
  b.type='button'
  if (glyph) b.append(icon(glyph))
  if (b.classList.contains('solo')) {
    b.setAttribute('aria-label',label)
    b.title=label
  } else b.append(label)
  b.onclick=run
  return b
}

export function field(placeholder:string, value='', length=96, type='text') {
  const input = el('input')
  input.type=type
  input.value=value
  input.placeholder=placeholder
  input.maxLength=length
  input.autocomplete='off'
  input.autocapitalize='off'
  input.spellcheck=false
  input.setAttribute('autocorrect','off')
  return input
}

export function sheet(title:string, cls='',inline?:HTMLElement) {
  const dialog=el('dialog',cls)
  dialog.setAttribute('aria-label',title)
  const body=el('div','sheet-body')
  const foot=el('footer','sheet-foot')
  const close=()=>dialog.close()
  dialog.append(el('header','sheet-head',el('h2','cut',title),
    button(t('关闭','Close'),X,close,'solo')),body,foot)
  dialog.addEventListener('close',()=>dialog.remove())
  if (inline) { inline.append(dialog);dialog.show() }
  else { document.body.append(dialog);dialog.showModal() }
  return {dialog,body,foot,close}
}

export function confirmAction(title:string, message:string, label:string, run:()=>void) {
  const {body,foot,close}=sheet(title,'alert')
  body.append(el('p','muted',message))
  foot.append(button(t('取消','Cancel'),null,close,'subtle'),
    button(label,null,()=>{ close();run() },'danger'))
}

let toastTimer:number|undefined
export function toast(message:string) {
  clearTimeout(toastTimer)
  document.querySelector('.toast')?.remove()
  const notice=el('div','toast',message)
  const lifetime=3500
  notice.style.setProperty('--lifetime',lifetime+'ms')
  notice.role='alert'
  const dialogs=document.querySelectorAll('dialog[open]')
  const parent=dialogs.item(dialogs.length-1) ?? document.body
  parent.append(notice)
  toastTimer=window.setTimeout(()=>notice.remove(),lifetime)
}
