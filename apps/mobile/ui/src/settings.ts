import {
  ArrowLeft, Check, ChevronRight, Copy, FileText, Fingerprint, HardDrive, Info, KeyRound,
  LayoutGrid, List, Minus, Plus, Search, Settings2, SquareTerminal, Trash2,
  UserRound,
} from 'lucide'
import { configAction } from './config'
import { forget } from './credentials'
import { endpoint, pinKey } from './model'
import { enterPage } from './motion'
import { describePin } from './routes'
import { sessions } from './sessions'
import {
  account, changePin, edit, editTerminalPrefs, hostView, inCloud, prefs, setHostView,
} from './store'
import { syncButton } from './sync'
import {
  desktopChoices, desktopTheme, getTerminalOptions, terminalPrefs, type TerminalPrefs,
} from './terminal-options'
import { button, confirmAction, el, field, icon, language, sheet, t, toast } from './ui'
import { version } from '../package.json'
import searchLicense from '../node_modules/@xterm/addon-search/LICENSE?raw'
import notices from '../../../console/public/notices.txt?raw'
import fontNotice from '../../../../assets/LICENSE-SourceCodePro?raw'
import logo from '../../../../assets/TermFerry.png'
import './settings.css'

type Page='terminal'|'general'|'trusted'|'about'
type Glyph=Parameters<typeof icon>[0]
const heading=(title:string)=>el('h3','prefs-caption',title)
const block=(...items:Node[])=>el('div','prefs-block',...items)
const hint=(text:string)=>el('p','prefs-hint',text)

function select<T extends string>(name:string,choices:[T,string][],value:T) {
  const input=el('select')
  for (const [id,title] of choices) input.append(new Option(title,id))
  input.value=value
  input.setAttribute('aria-label',name)
  return input
}

function pref(label:string,control:HTMLElement) {
  return el('div','prefs-row',el('span','',label),control)
}

function serverAddress() {
  const address=account?.server || account?.defaultServer
  if (address) {
    try {
      const url=new URL(address)
      if (url.protocol==='https:' || url.protocol==='http:') return url.origin+url.pathname.replace(/\/$/,'')
    } catch { /* A malformed saved address can be corrected in Account & sync. */ }
  }
  return ''
}

// syncChanged replaces the button contents on every status change. The
// device caption and service address live outside that replaceable subtree.
function accountEntry() {
  const avatar=el('span','prefs-avatar',icon(inCloud?UserRound:HardDrive,23))
  return el('div','prefs-account',avatar,el('strong','cut'),el('bdi','cut'),syncButton())
}

function terminalPage() {
  const preview=el('pre','preview')
  const sample=(text:string,color:string)=>{
    const span=el('span','',text)
    span.style.color=color
    return span
  }
  const value=el('output')
  const minus=button(t('缩小','Smaller'),Minus,()=>void zoom(-1),'solo')
  const plus=button(t('放大','Larger'),Plus,()=>void zoom(1),'solo')
  const stepper=el('div','stepper',minus,value,plus)
  const desktopLabel=t('桌面配色','Desktop theme')
  const hasOverrides=inCloud && Object.values(account?.hostMeta ?? {}).some(host=>desktopTheme(host.theme))
  const desktop=select<string>(desktopLabel,desktopChoices,terminalPrefs.theme)
  desktop.className='prefs-desktop-theme'
  desktop.options[0].text+=t('（默认）',' (default)')
  const other=new Option(t('已选移动配色','Mobile theme active'),'')
  other.disabled=true
  desktop.append(other)
  desktop.onchange=()=>void update({theme:desktop.value as TerminalPrefs['theme']})
  const themes=el('div','prefs-themes')
  themes.setAttribute('role','group')
  themes.setAttribute('aria-label',t('移动配色','Mobile themes'))
  const choices:[TerminalPrefs['theme'],string][]=[
    ['ocean',t('深海','Ocean')],['black',t('纯黑','Black')],
    ['dusk',t('暮色','Dusk')],['paper',t('纸白','Paper')],
  ]
  for (const [key,name] of choices) {
    const palette=getTerminalOptions(key).theme
    const pick=button('',null,()=>void update({theme:key}),'prefs-swatch')
    pick.dataset.theme=key
    pick.style.background=palette.background
    pick.style.color=palette.foreground
    pick.append(el('span','',name),icon(Check,16))
    const colors=el('span','prefs-colors')
    for (const color of [palette.red,palette.yellow,palette.green,palette.blue,palette.magenta]) {
      const dot=el('i')
      dot.style.background=color
      colors.append(dot)
    }
    pick.append(colors)
    themes.append(pick)
  }
  const shape=t('光标形状','Cursor shape')
  const cursor=select<TerminalPrefs['cursor']>(shape,[
    ['block',t('方块','Block')],['bar',t('竖线','Bar')],['underline',t('下划线','Underline')],
  ],terminalPrefs.cursor)
  cursor.onchange=()=>void update({cursor:cursor.value as TerminalPrefs['cursor']})
  const blink=t('光标闪烁','Blinking cursor')
  const toggle=button(blink,null,()=>void update({blink:!terminalPrefs.blink}),'solo prefs-switch')
  toggle.setAttribute('role','switch')
  const history=t('回滚行数','Scrollback')
  const buffer=select(history,[1000,3000,5000,10000].map(n=>[String(n),n+t(' 行',' lines')]),String(terminalPrefs.scrollback))
  buffer.onchange=()=>void update({scrollback:Number(buffer.value) as TerminalPrefs['scrollback']})
  const keyboard=t('优先显示','Show first')
  const toolbar=select<TerminalPrefs['toolbar']>(keyboard,[
    ['standard',t('常用键','Shortcuts')],['shell',t('常用符号','Symbols')],
    ['navigation',t('导航键','Navigation')],['function','F1 – F12'],
  ],terminalPrefs.toolbar)
  toolbar.onchange=()=>void update({toolbar:toolbar.value as TerminalPrefs['toolbar']})
  function draw() {
    const {theme,cursorStyle,cursorBlink,scrollback}=getTerminalOptions()
    desktop.value=desktopChoices.some(([id])=>id===terminalPrefs.theme)?terminalPrefs.theme:''
    cursor.value=cursorStyle
    toggle.setAttribute('aria-checked',String(cursorBlink))
    buffer.value=String(scrollback)
    toolbar.value=terminalPrefs.toolbar
    for (const b of themes.querySelectorAll('button'))
      b.setAttribute('aria-pressed',String(b.dataset.theme===terminalPrefs.theme))
    value.textContent=String(prefs.font)
    minus.disabled=prefs.font<=10
    plus.disabled=prefs.font>=28
    preview.style.fontSize=prefs.font+'px'
    preview.style.background=theme.background
    preview.style.color=theme.foreground
    const caret=el('span','prefs-cursor '+cursorStyle+(cursorBlink?' blink':''))
    caret.style.background=theme.cursor
    preview.replaceChildren(sample('~',theme.green),' $ ls\n',sample('src/',theme.blue),
      '  README.md\n',sample('~',theme.green),' $ ',caret)
  }
  async function zoom(delta:number) {
    if (await edit(p=>{p.font=Math.min(28,Math.max(10,p.font+delta))})) {
      for (const s of sessions) s.term.setFontSize(s.font=prefs.font)
      draw()
    }
  }
  async function update(change:Partial<TerminalPrefs>) {
    await editTerminalPrefs(change)
    draw()
  }
  draw()
  return [
    preview,heading(t('配色','Color scheme')),block(pref(desktopLabel,desktop)),themes,
    ...(hasOverrides?[hint(t('已在桌面端单独设置配色的主机优先使用该配色。',
      'A theme set for a specific host on desktop takes priority here.'))]:[]),
    heading(t('文字与光标','Text & cursor')),
    block(pref(t('终端字号','Font size'),stepper),pref(shape,cursor),pref(blink,toggle)),
    heading(t('键盘辅助栏','Keyboard toolbar')),block(pref(keyboard,toolbar)),
    hint(t('左右滑动辅助栏可使用其他按键。','Swipe the toolbar sideways to access the other keys.')),
    heading(t('输出历史','Output history')),block(pref(history,buffer)),
    hint(t('每个会话保留最近的输出。减少行数会立即移除更早的内容。',
      'Each session keeps its own output. Reducing the limit discards older lines immediately.')),
  ]
}

function generalPage(refresh:()=>void) {
  const lang=t('语言','Language')
  const languageSelect=select<typeof prefs.language>(lang,[
    ['system',t('跟随系统','System')],['zh','简体中文'],['en','English'],
  ],prefs.language)
  languageSelect.onchange=async()=>{
    const choice=languageSelect.value as typeof prefs.language
    if (await edit(p=>{p.language=choice})) {
      language(prefs.language)
      refresh()
    } else languageSelect.value=prefs.language
  }
  const view=el('div','prefs-layout')
  const cards=button(t('卡片','Cards'),LayoutGrid,()=>void layout(false),'solo')
  const list=button(t('列表','List'),List,()=>void layout(true),'solo')
  view.append(cards,list)
  const order=t('排序方式','Sort by')
  const sort=select<typeof hostView.sort>(order,[
    ['asc',t('名称升序','Name A–Z')],['desc',t('名称降序','Name Z–A')],['recent',t('最近连接','Recent')],
  ],hostView.sort)
  sort.onchange=()=>void layout(hostView.list,sort.value as typeof hostView.sort)
  async function layout(list:boolean,sort=hostView.sort) {
    await setHostView({list,sort})
    state()
  }
  function state() {
    cards.setAttribute('aria-pressed',String(!hostView.list))
    list.setAttribute('aria-pressed',String(hostView.list))
    sort.value=hostView.sort
  }
  state()
  const clear=button(t('清除上次打开记录','Clear recent sessions'),Trash2,()=>{
    confirmAction(t('清除上次打开记录？','Clear recent sessions?'),
      t('仅清除这台设备上当前资料库的记录。已打开的会话会保留。',
        'Clears the current library’s history on this device. Open sessions stay connected.'),
      t('清除','Clear'),async()=>{
        if (await edit(p=>{p.resume=[]})) refresh()
      })
  },'prefs-clear red')
  clear.disabled=!prefs.resume.length
  return [
    heading(t('界面','Interface')),block(pref(lang,languageSelect)),
    heading(t('主机目录','Host directory')),block(pref(t('默认视图','Default view'),view),pref(order,sort)),
    hint(t('与主机页共用，在这台设备上生效。','These settings also update Hosts on this device.')),
    heading(t('会话','Sessions')),block(pref(t('上次打开','Previously open'),el('span','',String(prefs.resume.length))),clear),
  ]
}

function copyFingerprint(code:HTMLElement) {
  const selection=window.getSelection()
  if (selection) {
    const range=document.createRange()
    range.selectNodeContents(code)
    selection.removeAllRanges()
    selection.addRange(range)
    try {
      if (document.execCommand('copy')) {
        selection.removeAllRanges()
        return toast(t('指纹已复制','Fingerprint copied'))
      }
    } catch { /* Native text selection remains available. */ }
  }
  toast(t('长按指纹并选择复制。','Long press the fingerprint to copy it.'))
}

function trustedPage(refresh:()=>void) {
  const label=t('搜索主机或指纹','Search hosts or fingerprints')
  const search=field(label,'',255,'search')
  search.setAttribute('aria-label',label)
  const results=el('div','prefs-results')
  const device=Object.entries(prefs.pins)
  const synced=inCloud?account?.knownHosts ?? []:[]
  const conflicts=new Set(inCloud?account?.pinConflicts:[])
  const unreadable=new Set(conflicts)
  for (const key of synced) unreadable.delete(endpoint(key))
  const order=new Intl.Collator(undefined,{numeric:true})
  const byAddress=(a:string,b:string)=>order.compare(a,b)
  const accountRows=[...synced].sort((a,b)=>byAddress(endpoint(a),endpoint(b)))
  device.sort(([a],[b])=>byAddress(a,b))
  const cloud=inCloud
  const aliases=new Map<string,string[]>()
  for (const h of prefs.hosts) if (h.label) {
    const key=pinKey(h)
    const names=aliases.get(key) ?? []
    if (!names.includes(h.label)) names.push(h.label)
    aliases.set(key,names)
  }
  function removeLocal(key:string,fp:string) {
    const conflict=conflicts.has(key)
    const warning=!cloud?t('会一并移除此地址和端口下所有用户的本机凭据。',
      'All saved logins for this address and port will also be removed.'):conflict?
      t('移除后将使用账号中无冲突的指纹，请先核对服务器密钥。',
        'An unambiguous account fingerprint may take effect. Verify the server key first.'):
      t('将移除本机的信任记录，账号指纹保持不变。','Removes device trust only. Account fingerprints are unchanged.')
    confirmAction(t('移除本机指纹？','Forget device key?'),describePin(key)+' · '+warning,t('移除','Forget'),async()=>{
      if (cloud!==inCloud || prefs.pins[key]!==fp) return
      if (await edit(p=>{delete p.pins[key]},async()=>{
        for (const h of prefs.hosts) if (pinKey(h)===key && !await forget(h)) return false
        return true
      })) refresh()
    })
  }
  function removeAccount(row:typeof synced[number]) {
    const generation=account?.generation
    confirmAction(t('移除账号指纹？','Forget account key?'),endpoint(row)+' · '+
      t('这会从所有同步设备移除该指纹。请先确认服务器确实更换了密钥。',
        'All synced devices will forget this key. Verify that the server key has changed first.'),
      t('移除','Forget'),async()=>{
        if (!inCloud || generation!==account?.generation)
          return toast(t('账号资料已更改，请重新核对指纹。','Account records changed. Check the key again.'))
        if (await changePin('forgetPin',row.host,row.port,row.fingerprint)) refresh()
      })
  }
  function render() {
    const query=search.value.trim().toLowerCase()
    const row=(key:string,fp:string,conflict:boolean,remove?:()=>void)=>{
      const addr=describePin(key)
      const names=aliases.get(key)?.join(' · ')
      if (![addr,names,fp].some(s=>s?.toLowerCase().includes(query))) return []
      const address=el('div','prefs-address',el('bdi','',addr))
      if (names) address.append(el('bdi','cut',names))
      if (conflict) address.append(el('small','red',t('指纹冲突','Key conflict')))
      const code=el('code','fingerprint',fp)
      const tools=el('div','row',button(t('复制指纹','Copy fingerprint')+' '+addr,Copy,()=>copyFingerprint(code),'solo'))
      if (remove) tools.append(button(t('移除指纹','Forget key')+' '+addr,Trash2,remove,'solo red'))
      return [el('div','pin',address,tools,code)]
    }
    const remote=accountRows.flatMap(r=>{
      const key=endpoint(r)
      const blocked=r.conflict || conflicts.has(key)
      return row(key,r.fingerprint,blocked,blocked?undefined:()=>removeAccount(r))
    })
    const local=device.flatMap(([key,fp])=>row(key,fp,conflicts.has(key),()=>removeLocal(key,fp)))
    const missing=[...unreadable].filter(key=>key.toLowerCase().includes(query))
    results.replaceChildren()
    if (missing.length) results.append(heading(t('无法读取指纹','Unreadable host keys')),
      block(...missing.map(key=>el('bdi','prefs-row red endpoint',key))))
    if (remote.length) results.append(heading(t('账号指纹','Account keys')+' · '+remote.length),block(...remote))
    if (local.length) results.append(heading(t('本机指纹','Device keys')+' · '+local.length),block(...local))
    if (!remote.length && !local.length && !missing.length) results.append(hint(query?t('没有匹配的指纹','No matching keys'):
      t('尚未保存主机指纹。','No saved fingerprints.')))
  }
  search.oninput=render
  render()
  const conflict=conflicts.size || synced.some(r=>r.conflict)
  return [el('label','prefs-search',icon(Search,18),search),hint(conflict?
    t('有指纹冲突。请核对服务器密钥，在桌面端或同步冲突中处理账号记录。',
      'Keys conflict. Verify the server key and review account records on desktop or in sync conflicts.'):
    t('只在核实服务器更换密钥后移除旧指纹。','Only forget an old key after verifying a server key rotation.')),results]
}

function aboutPage() {
  const image=el('img')
  image.src=logo
  image.alt=''
  const licenses=button(t('开源许可','Open source licenses'),FileText,()=>{
    const {body}=sheet(t('开源许可','Open source licenses'))
    body.append(el('pre','licenses',notices+'\n@xterm/addon-search\n'+searchLicense+'\n'+fontNotice))
  },'pref')
  licenses.append(icon(ChevronRight))
  return [
    el('div','prefs-brand',image,el('h3','','TermFerry'),el('small','',version)),
    heading(t('资料存储','Data storage')),
    hint(inCloud?t('主机、身份、账号指纹与片段会同步。设备密钥、跳板路径下的指纹和会话历史只保存在本机。',
      'Hosts, identities, account keys and snippets sync. Device keys, fingerprints for jump routes and recent sessions stay on this device.'):
      t('当前使用本机资料。保存的凭据由系统保护。主机、指纹与片段保存在应用私有目录中。',
        'Local library in use. The system protects saved credentials. Hosts, fingerprints and snippets stay in private app storage.')),
    heading(t('许可','Licenses')),block(licenses),
  ]
}

export class SettingsPage {
  private page?:Page
  private main!:HTMLElement
  private accountLibrary=false

  constructor(private refresh:()=>void,private keys:()=>void) {}

  statusChanged() {
    const card=this.main?.querySelector('.prefs-account')
    if (!card) return
    const title=card.querySelector('strong')!
    const addr=card.querySelector('bdi')!
    title.textContent=account?.loggedIn && account.name ? account.name : t('本机资料','Local library')
    addr.textContent=serverAddress() || t('登录或更改服务地址','Sign in or change server')
    addr.title=addr.textContent
  }

  mount(main:HTMLElement) {
    this.main=main
    const previous=main.querySelector<HTMLElement>('.settings')
    const same=!!previous && this.accountLibrary===inCloud
    this.accountLibrary=inCloud
    if (!same) this.page=undefined
    const active=this.page ?? 'terminal'
    const titles={
      terminal:t('终端','Terminal'),general:t('通用','General'),
      trusted:t('已信任的主机','Trusted hosts'),about:t('关于 TermFerry','About TermFerry'),
    }
    const detail=el('section','prefs-detail')
    const nav=el('div','prefs-menu')
    const count=Object.keys(prefs.pins).length+(inCloud?account?.knownHosts?.length ?? 0:0)
    const entry=(id:Page,glyph:Glyph,summary?:string)=>{
      const b=button('',glyph,()=>{
        this.page=id
        this.mount(main)
        main.querySelector<HTMLElement>('.prefs-detail h2')?.focus({preventScroll:true})
      },'pref prefs-link')
      b.dataset.section=id
      if (active===id) b.setAttribute('aria-current','page')
      const line=el('span','prefs-name',titles[id])
      if (summary) line.append(el('small','',summary))
      b.append(line)
      if (id==='trusted') b.append(el('small','prefs-total',String(count)))
      b.append(icon(ChevronRight))
      return b
    }
    const keys=button(t('密钥与身份','Keys & identities'),KeyRound,this.keys,'pref prefs-keys')
    keys.append(icon(ChevronRight))
    nav.append(el('h1','',t('设置','Settings')),accountEntry(),
      heading(t('偏好设置','Preferences')),block(
        entry('terminal',SquareTerminal,t('配色、字号与光标','Color scheme, font & cursor')),
        entry('general',Settings2,t('语言、主机与会话','Language, hosts & sessions'))),
      heading(t('连接','Connections')),block(keys,entry('trusted',Fingerprint),configAction()),
      heading(t('应用','App')),block(entry('about',Info)))
    const title=el('h2','',titles[active])
    title.tabIndex=-1
    const back=button(t('返回设置','Back to settings'),ArrowLeft,()=>this.back(),'solo prefs-back')
    const update=()=>{
      if (main.querySelector('.settings')) this.mount(main)
      this.refresh()
    }
    const content=active==='terminal'?terminalPage():active==='general'?generalPage(update):
      active==='trusted'?trustedPage(update):aboutPage()
    const panel=el('div','prefs-content',...content)
    detail.append(el('div','prefs-header',back,title),panel)
    const root=el('div','settings',nav,detail)
    root.dataset.section=active
    root.toggleAttribute('data-open',!!this.page)
    // Keep the visible panel when an active tablet page is dragged into a
    // phone-sized window, even if the user went straight to the preview.
    const keepPanel=()=>{
      this.page=active
      root.setAttribute('data-open','')
    }
    detail.addEventListener('pointerdown',keepPanel,{once:true})
    detail.addEventListener('focusin',keepPanel,{once:true})
    const oldPanel=previous?.querySelector('.prefs-content')
    const oldSearch=oldPanel?.querySelector<HTMLInputElement>('.prefs-search input')
    const editing=oldSearch && document.activeElement===oldSearch
    const top=previous?.querySelector('.prefs-menu')?.scrollTop ?? 0
    const scroll=oldPanel?.scrollTop ?? 0
    main.replaceChildren(root)
    this.statusChanged()
    if (same) nav.scrollTop=top
    if (same && previous?.dataset.section===active) {
      const search=panel.querySelector<HTMLInputElement>('.prefs-search input')
      if (search && oldSearch) {
        search.value=oldSearch.value
        search.dispatchEvent(new Event('input'))
        if (editing && !document.querySelector('dialog[open]')) search.focus({preventScroll:true})
      }
      panel.scrollTop=scroll
    }
    if (same && previous) {
      // Preserve stillness while editing a preference, opening the keyboard
      // or receiving fresh sync status for the panel already on screen.
      const narrow=matchMedia('(max-width:719px)').matches
      if (narrow && previous.hasAttribute('data-open')!==!!this.page) {
        if (this.page) enterPage(detail)
        else enterPage(nav,true)
      } else if (previous.dataset.section!==active) enterPage(detail)
    }
  }

  back() {
    if (!this.page) return false
    if (this.page==='terminal' && this.main.querySelector<HTMLElement>('.prefs-menu')?.offsetWidth) return false
    const prev=this.page
    this.page=undefined
    this.mount(this.main)
    this.main.querySelector<HTMLElement>('.prefs-menu [data-section='+prev+']')?.focus()
    return true
  }
}
