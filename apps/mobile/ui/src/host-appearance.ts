import { Check, ChevronDown, ChevronRight } from 'lucide'
import { badge } from '../../../console/src/artwork'
import { picker } from './host-panel'
import { osChoices } from './model'
import { desktopTheme, getTerminalOptions, hostThemeChoices } from './terminal-options'
import { button, el, icon, t } from './ui'
import './host-appearance.css'

// An empty ID follows device preferences. The palette always comes from the
// same lookup as the terminal, including the mobile-only presets.
const palette=(id:string)=>getTerminalOptions(desktopTheme(id)).theme

function swatch(id:string) {
  const colors=palette(id)
  const strip=el('span','host-theme-swatch')
  strip.setAttribute('aria-hidden','true')
  strip.style.background=colors.background
  for (const shade of [colors.red,colors.yellow,colors.green,colors.blue,colors.magenta]) {
    const dot=el('i')
    dot.style.background=shade
    strip.append(dot)
  }
  return strip
}

function preview(id:string) {
  const colors=palette(id)
  const prompt=el('span','','dev')
  const directory=el('span','','~/app')
  const branch=el('span','','main')
  const cursor=el('i')
  prompt.style.color=colors.green
  directory.style.color=colors.blue
  branch.style.color=colors.magenta
  cursor.style.background=colors.cursor
  const sample=el('div','host-theme-sample',
    el('div','cut',prompt,' ',directory,' (',branch,')'),el('div','cut','$ git status ',cursor))
  sample.setAttribute('aria-hidden','true')
  sample.style.background=colors.background
  sample.style.color=colors.foreground
  return sample
}

export function appearance(initial:{osIcon?:string;manualIcon?:string;theme?:string}) {
  // A detected OS is only a display hint. Saving other changes must never
  // turn that detection into a persistent override.
  const detected=initial.manualIcon?'':initial.osIcon
  let osIcon=initial.manualIcon ?? ''
  let theme=initial.theme ?? ''
  const auto=t('自动','Auto')
  const follow=t('跟随设置','Use app theme')
  const iconTitle=t('主机图标','Host icon')
  const themeTitle=t('终端配色','Terminal theme')
  const iconButton=button('',null,chooseIcon,'host-icon-picker')
  const themeRow=button('',null,chooseTheme,'host-theme-picker')

  function paint() {
    const name=osChoices.find(([id])=>id===osIcon)?.[1] ?? auto
    iconButton.setAttribute('aria-label',iconTitle+' · '+name)
    iconButton.replaceChildren(badge(osIcon || detected),el('span','host-icon-arrow',icon(ChevronDown,13)))
    const label=hostThemeChoices.find(([id])=>id===theme)?.[1] ?? follow
    themeRow.replaceChildren(el('span','',themeTitle),swatch(theme),
      el('span','cut',label),icon(ChevronRight,18))
  }

  function chooseIcon() {
    const {body,close}=picker(iconTitle,iconButton)
    const grid=el('div','host-icon-grid')
    for (const [id,label] of [['',auto],...osChoices]) {
      const item=button('',null,()=>{
        osIcon=id
        paint()
        close()
        iconButton.dispatchEvent(new Event('input',{bubbles:true}))
      },'host-icon-choice')
      item.dataset.icon=id
      item.setAttribute('aria-pressed',String(id===osIcon))
      item.append(badge(id || detected),el('span','',label))
      if (id===osIcon) item.append(icon(Check,15))
      grid.append(item)
    }
    body.append(grid)
  }

  function chooseTheme() {
    const {body,close}=picker(themeTitle,themeRow)
    let draft=theme
    const title=el('span','cut')
    title.role='status'
    const apply=button(t('使用','Apply'),null,()=>{
      theme=draft
      paint()
      close()
      themeRow.dispatchEvent(new Event('input',{bubbles:true}))
    },'host-theme-apply')
    const heading=el('div','host-theme-heading',title,apply)
    const header=el('div','host-theme-preview',heading)
    const list=el('div','host-theme-list')
    function select(id:string,label:string) {
      draft=id
      title.textContent=label
      header.replaceChildren(heading,preview(draft))
      for (const choice of list.querySelectorAll('button'))
        choice.setAttribute('aria-pressed',String(choice.dataset.theme===draft))
    }
    for (const [id,label] of [['',follow],...hostThemeChoices]) {
      const item=button('',null,()=>select(id,label),'host-theme-choice')
      item.dataset.theme=id
      item.append(swatch(id),el('span','cut',label),icon(Check,18))
      list.append(item)
    }
    body.append(header,list)
    select(theme,hostThemeChoices.find(([id])=>id===theme)?.[1] ?? follow)
  }

  paint()
  return {iconButton,themeRow,values:()=>({osIcon,theme})}
}
