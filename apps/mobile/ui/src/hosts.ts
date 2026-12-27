import {
  ArrowDownAZ, ArrowUpAZ, ArrowRightLeft, Check, ChevronDown, ChevronRight, Clock, Copy, FileUp, FolderOpen, Globe,
  FolderPlus, KeyRound, LayoutGrid, List, LockKeyhole, ListChecks, Pencil, Plus, Search, Server, SquareTerminal, Tags, Terminal, X,
} from 'lucide'
import { badge } from '../../../console/src/artwork'
import { openConfig } from './config'
import { type Host, endpoint, matchHost, parseTarget } from './model'
import { jumpFor } from './routes'
import { choose, connect, openHostTool, sessions } from './sessions'
import { exportable, formatConfig } from './ssh-config'
import { account, edit, hostMetadata, hostView, inCloud, prefs, setHostView, type ReadOnlyHost } from './store'
import { readOnlyReason, showReadOnly, syncButton } from './sync'
import { button, el, field, icon, sheet, t, toast } from './ui'
import { HostSelection } from './host-selection'
import { enterPage } from './motion'
import './hosts.css'

type Group={id:string;label:string}
// These keys only identify selection in the directory. A read-only summary
// has no login identity and must never be written back as a mobile Host.
type Entry=Host | {id:string;summary:ReadOnlyHost}
type Target=NonNullable<ReturnType<typeof parseTarget>>
type Option=[Parameters<typeof icon>[0],string,()=>void,boolean?]
const title=(h:Entry)=>'summary' in h?h.summary.label || h.summary.host || t('只读主机','Read-only host'):h.label || h.host
const address=(h:Host)=>(h.username?h.username+'@':'')+endpoint(h)
const metadata=hostMetadata
const tags=(h:Host)=>metadata(h)?.tags ?? []
const liveSessions=()=>sessions.filter(s=>s.state==='live' && s.current())

// Rust compares valid UTF-8 lexically. Compare Unicode scalar values so the
// order of Chinese labels and supplementary characters matches on every OS.
function compareNames(a:string,b:string) {
  const left=a.toLowerCase(),right=b.toLowerCase()
  let index=0
  while (index<left.length && index<right.length) {
    const l=left.codePointAt(index)!,r=right.codePointAt(index)!
    if (l!==r) return l-r
    index+=l>0xffff?2:1
  }
  return left.length-right.length
}

// A desktop group is identified by its UUID. Use a separate namespace for
// older mobile profiles, where only the host's group label is available.
function groups() {
  const groups=new Map<string,Group & {count:number}>()
  const byName=new Map<string,string>()
  const members=new Map<string,string>()
  for (const g of inCloud?account?.groups ?? []:[]) {
    groups.set(g.id,{...g,count:0})
    byName.set(g.label,byName.has(g.label)?'':g.id)
  }
  for (const h of prefs.hosts) {
    const id=metadata(h)?.groupId
    const key=id && groups.has(id)?id:h.group?byName.get(h.group) || 'label:'+h.group:''
    if (!key) continue
    if (!groups.has(key)) groups.set(key,{id:key,label:h.group,count:0})
    groups.get(key)!.count++
    members.set(h.id,key)
  }
  const summaries=(inCloud?account?.readOnlyHosts ?? []:[]).map((summary,i)=>{
    const id='summary:'+i
    const group=summary.groupId?groups.get(summary.groupId):undefined
    if (group) {
      group.count++
      members.set(id,group.id)
    }
    return {id,summary}
  })
  return {groups,members,summaries}
}

function options(name:string,choices:Option[],host?:{address:string;tools:Option[]}) {
  const {body,close}=sheet(name,'host-options')
  function item([glyph,label,run,active]:Option) {
    const action=button('',glyph,()=>{close();run()},'host-option')
    action.append(el('bdi','cut',label))
    if (active) action.append(icon(Check,17))
    if (active!==undefined) action.setAttribute('aria-pressed',String(active))
    return action
  }
  if (host) body.append(el('bdi','host-option-address',host.address),
    el('div','host-shortcuts',...host.tools.map(item)))
  body.append(...choices.map(item))
}

function copyText(label:string,value:string) {
  const {body,foot,close}=sheet(label,'host-copy')
  const text=el('textarea','config-text')
  text.value=value
  text.readOnly=true
  text.setAttribute('aria-label',label)
  body.append(text)
  function copy() {
    text.focus()
    text.select()
    try {
      if (document.execCommand('copy')) {close();return toast(t('已复制','Copied'))}
    } catch { /* Some hosts only support the selection menu. */ }
    toast(t('请长按文本，选择复制。','Long press the text and choose Copy.'))
  }
  foot.append(button(t('复制','Copy'),Copy,copy,'primary'))
  copy()
}

function labels(name:string,detail:string) {
  return el('span','host-label',el('strong','cut',name),el('bdi','cut',detail))
}

function art(first:boolean) {
  const scene=el('div','host-art',el('span','',icon(FolderOpen,21)),el('i'),
    el('span','host-shell',icon(first?Terminal:Search,32)),el('i'),el('span','',icon(Server,21)))
  scene.setAttribute('aria-hidden','true')
  return scene
}

export class HostDirectory {
  private selection=new HostSelection(h=>this.editor(h),()=>this.render(),()=>{this.selected=undefined})
  private group?:Group
  private tag?:string
  private selected?:string
  private rows:Entry[]=[]
  private matchingGroups:Group[]=[]
  private list=el('div','listing')
  private tools=el('div','host-tools')
  private search!:HTMLInputElement
  private launch!:HTMLButtonElement
  query=''

  constructor(private editor:(h?:Host,group?:string,groupId?:string)=>void,private quick:(target:Target)=>void) {
    const phone=matchMedia('(max-width:480px)')
    phone.addEventListener('change',()=>{if (this.search) this.search.placeholder=this.hint()})
    matchMedia('(max-height:330px)').addEventListener('change',()=>this.align())
  }

  // In very short windows the toolbar and cards share one scroll area.
  // Keep the breadcrumb and first result visible after entering a folder.
  private align() {
    const main=this.list.parentElement
    if (main) main.scrollTop=(this.group || this.tag) &&
      document.activeElement!==this.search?this.list.offsetTop:0
  }

  editing?:string

  setEditor(id?:string) {
    this.editing=id
    this.search.placeholder=this.hint()
    this.render()
    if (id) this.list.querySelector('.editing-host')?.scrollIntoView({block:'nearest'})
  }

  private hint() {
    if (this.editing) return t('查找要编辑的主机','Find a host to edit')
    return matchMedia('(max-width:480px)').matches?t('搜索或输入地址','Search or connect'):
      t('搜索主机或输入 user@host:port','Search or type user@host:port')
  }

  focus() {
    this.selection.clear()
    this.search.focus()
    this.search.select()
  }

  groupNames() {
    return new Set([...groups().groups.values()].map(g=>g.label))
  }

  get selecting() {return this.selection.active}

  reselect() {
    this.selection.select()
    toast(t('资料库已切换，请重新选择主机。','Library switched. Select hosts again.'))
  }

  private position={main:0,list:0}

  leave() {
    this.selection.clear()
    if (!this.list.isConnected) return
    this.position={main:this.list.parentElement?.scrollTop ?? 0,list:this.list.scrollTop}
  }

  restorePosition() {
    const main=this.list.parentElement
    if (!main) return
    main.scrollTop=this.position.main
    this.list.scrollTop=this.position.list
  }

  reset(host?:Host) {
    this.selection.clear()
    this.position={main:0,list:0}
    const index=groups()
    this.group=host?index.groups.get(index.members.get(host.id) ?? ''):undefined
    this.tag=this.selected=undefined
    this.query=''
  }

  private openGroup(folder:Group) {
    this.reset()
    this.search.value=''
    this.search.blur()
    this.group=folder
    this.render(true)
    enterPage(this.list)
  }

  back() {
    if (this.selection.active) { this.selection.clear(true);return true }
    const folder=this.group && !this.selected && !this.query
    if (this.selected) this.selected=undefined
    else if (this.query) this.query=this.search.value=''
    else if (this.tag || this.group) this.reset()
    else return false
    this.render(true)
    if (folder) enterPage(this.list,true)
    return true
  }

  mount(main:HTMLElement) {
    const search=this.search=field(this.hint(),this.query,410,'search')
    search.setAttribute('aria-label',t('搜索或快速连接','Search or quick connect'))
    search.enterKeyHint='go'
    search.oninput=()=>{this.query=search.value;this.selected=undefined;this.render(true)}
    search.onkeydown=e=>{
      if (this.selection.active || e.isComposing || !this.rows.length) return
      const idx=this.rows.findIndex(h=>h.id===this.selected)
      if (e.key==='F2' && idx>=0) {
        e.preventDefault()
        const row=this.rows[idx]
        return 'summary' in row?showReadOnly(row.summary):this.editor(row)
      }
      if (e.key!=='ArrowUp' && e.key!=='ArrowDown') return
      e.preventDefault()
      const n=this.rows.length
      const next=e.key==='ArrowDown'?(idx+1)%n:idx<=0?n-1:idx-1
      this.selected=this.rows[next].id
      this.render()
      this.list.querySelector('.host-card.selected')?.scrollIntoView({block:'nearest'})
    }
    const form=el('form','quick',icon(Search,17),search)
    this.launch=button(t('快速连接','Quick connect'),null,()=>form.requestSubmit(),'solo host-connect')
    this.launch.append(el('span','',t('连接','Connect')))
    form.append(this.launch)
    form.onsubmit=e=>{
      e.preventDefault()
      if (this.selection.active) return
      const input=this.query.trim()
      const selected=this.rows.find(h=>h.id===this.selected)
      if (this.editing) {
        if (!selected && this.matchingGroups.length===1) return this.openGroup(this.matchingGroups[0])
        const row=selected ?? (this.rows.length===1 ? this.rows[0]:undefined)
        if (row && !('summary' in row)) this.editor(row)
        return
      }
      if (selected) return 'summary' in selected?showReadOnly(selected.summary):connect(selected)
      if (!input) return
      // A group label can look like a DNS name, even for an empty folder.
      // Never send a group's name to the resolver when navigating by search.
      if (this.matchingGroups.length===1) return this.openGroup(this.matchingGroups[0])
      if (this.matchingGroups.length>1) return toast(t('请选择要打开的分组','Select a group to open'))
      // Never reinterpret a matching read-only label as a network address,
      // even when a desktop label happens to contain an account and '@'.
      if (this.rows.some(h=>'summary' in h)) {
        const first=this.rows[0]
        if (this.rows.length===1 && 'summary' in first) return showReadOnly(first.summary)
        return toast(t('请选择要查看或连接的主机','Select a host to view or connect'))
      }
      // An explicitly typed account is always a one-time connection. It
      // must not implicitly opt into a stored password or bypass a jump.
      if (!input.includes('@') && this.rows.length) {
        const first=this.rows[0]
        if (this.rows.length===1 && !('summary' in first)) return connect(first)
        return toast(t('请选择一台主机，或输入 user@host:port','Select a host or type user@host:port'))
      }
      const target=parseTarget(input)
      if (target) return this.quick(target)
      search.focus()
      toast(t('请输入主机名或 user@host:port','Enter a hostname or user@host:port'))
    }
    this.list.scrollTop=0
    main.replaceChildren(el('header','host-heading',form,syncButton(true)),this.tools,this.selection.bar,this.list)
  }

  private create=()=>this.editor(undefined,this.group?.label,this.group?.id)
  private import=()=>openConfig(()=>{this.reset();this.search.value='';this.render(true)})

  private newGroup=()=>{
    // Both libraries use the group label on a host for writes. Never
    // display a newly created empty group that cannot survive a restart.
    const {body,foot,close,dialog}=sheet(t('新建组','New group'),'host-group')
    const name=field(t('分组名称','Group name'),'',64)
    body.append(el('label','fields',t('分组名称','Group name'),name),
      el('p','muted',t('选择要移入的主机，或继续添加新主机。保存主机时创建分组。',
        'Select hosts to move or add a new host. The group is created when the hosts are saved.')))
    const selected=new Set<string>()
    const original=prefs
    const next=button('',null,async()=>{
      const label=name.value.trim()
      if (!label) return name.focus()
      if (prefs!==original) return toast(t('主机已变化，请重新选择。','Hosts changed. Reopen to select again.'))
      if (this.groupNames().has(label)) return toast(t('分组已存在','Group already exists'))
      if (!selected.size) {close();return this.editor(undefined,label)}
      const moving=new Set(selected)
      next.disabled=name.disabled=true
      for (const box of items.querySelectorAll('input')) box.disabled=true
      const ok=await edit(p=>{
        if (prefs!==original) throw Error('stale')
        for (const h of p.hosts) if (moving.has(h.id)) h.group=label
      })
      next.disabled=name.disabled=false
      for (const box of items.querySelectorAll('input')) box.disabled=false
      if (ok && dialog.open) {
        close()
        this.reset(prefs.hosts.find(h=>moving.has(h.id)))
        this.search.value=''
        this.render(true)
      }
    },'primary')
    function update() {
      next.textContent=selected.size?t('移入新组','Move to group')+' ('+selected.size+')':t('添加主机','Add host')
    }
    const items=el('div','group-choices')
    for (const h of prefs.hosts) {
      const input=el('input')
      input.type='checkbox'
      input.onchange=()=>{if (input.checked) selected.add(h.id);else selected.delete(h.id);update()}
      items.append(el('label','row',input,labels(title(h),[address(h),h.group].filter(Boolean).join(' · '))))
    }
    if (prefs.hosts.length) body.append(items)
    update()
    foot.append(next)
  }

  private filters=()=>{
    const select=(tag?:string)=>{
      this.group=this.selected=undefined
      this.tag=tag
      this.render(true)
    }
    const choices:Option[]=[
      [Server,t('全部主机','All hosts'),()=>select(),!this.tag],
    ]
    for (const tag of [...new Set(prefs.hosts.flatMap(tags))].sort())
      choices.push([Tags,tag,()=>select(tag),this.tag===tag])
    options(t('筛选主机','Filter hosts'),choices)
  }

  private async view(list:boolean,sort:typeof hostView.sort) {
    if (await setHostView({list,sort})) this.render(true)
  }

  private toolbar() {
    const {list,sort}=hostView
    const add=t('新建主机','New host')
    const group=t('新建组','New group')
    const more=t('导入或更多操作','Import and more')
    const sortBy=t('排序方式','Sort by')
    const importLabel=t('导入配置','Import')
    const create=button(add,Plus,this.create,'new-host')
    create.lastChild?.replaceWith(el('span','',add))
    create.setAttribute('aria-label',add)
    const popup=()=>{
      const items:Option[]=[[Plus,add,this.create],[FolderPlus,group,this.newGroup],[FileUp,importLabel,this.import]]
      if (this.selection.available) items.push([ListChecks,t('选择主机','Select hosts'),()=>this.selection.select()])
      options(more,items)
    }
    const sortMenu=()=>options(sortBy,[
      [ArrowDownAZ,t('名称升序','Name · A to Z'),()=>this.view(list,'asc'),sort==='asc'],
      [ArrowUpAZ,t('名称降序','Name · Z to A'),()=>this.view(list,'desc'),sort==='desc'],
      [Clock,t('最近连接','Recently connected'),()=>this.view(list,'recent'),sort==='recent'],
    ])
    const filter=button(t('筛选主机','Filter hosts'),Tags,this.filters,'solo host-filter')
    filter.hidden=!prefs.hosts.some(h=>tags(h).length)
    filter.setAttribute('aria-pressed',String(!!this.tag))
    this.tools.replaceChildren(create,button(more,ChevronDown,popup,'solo host-more'),
      button(group,FolderPlus,this.newGroup,'new-group'),button(importLabel,FileUp,this.import,'host-import'),
      button(list?t('卡片视图','Grid view'):t('列表视图','List view'),list?LayoutGrid:List,
        ()=>this.view(!list,sort),'solo host-layout'),filter,
      button(sortBy,sort==='recent'?Clock:sort==='desc'?ArrowUpAZ:ArrowDownAZ,sortMenu,'solo host-sort'))
  }

  private actions(h:Host) {
    const original=prefs
    const check=(run:()=>void)=>()=>{
      if (prefs!==original) return toast(t('主机已变化，请重新打开。','Hosts changed. Open the menu again.'))
      run()
    }
    const addr=t('复制主机地址','Copy host address')
    const tools:Option[]=[
      [Pencil,t('编辑主机','Edit host'),check(()=>this.editor(h))],
      [FolderOpen,'SFTP',check(()=>openHostTool(h,'files'))],
      [ArrowRightLeft,t('端口转发','Port forwarding'),check(()=>openHostTool(h,'forwards'))],
      [Globe,t('浏览器','Browser'),check(()=>openHostTool(h,'browser'))],
    ]
    const choices:Option[]=[
      [SquareTerminal,t('在新标签中连接','Open in new tab'),check(()=>connect(h))],
      [KeyRound,t('选择登录方式','Choose sign-in method'),check(()=>connect(h,undefined,undefined,true))],
      [Copy,addr,check(()=>copyText(addr,h.host))],
    ]
    const active=liveSessions().reverse().find(s=>s.host.id===h.id)
    if (active) choices.unshift([Terminal,t('返回已连接的会话','Return to session'),check(()=>{
      if (liveSessions().includes(active)) choose(active)
      else toast(t('会话已断开','Session ended'))
    })])
    if (exportable([h]).length) {
      const label=t('复制 SSH 配置','Copy SSH config')
      choices.push([Copy,label,check(()=>copyText(label,formatConfig([h])))])
    }
    options(title(h),choices,{address:address(h),tools})
  }

  private card(h:Entry,live:boolean) {
    const name=title(h)
    if ('summary' in h) {
      const details=button('',null,()=>showReadOnly(h.summary),'host-link')
      const reason=readOnlyReason(h.summary.reason)
      details.append(el('span','badge',icon(LockKeyhole,17)),labels(name,t('只读','Read only')+' · '+reason),icon(ChevronRight,16))
      const card=el('article','host-card host-readonly',details)
      card.classList.toggle('selected',h.id===this.selected)
      return card
    }
    const start=el('button','host-link')
    start.type='button'
    const symbol=badge(metadata(h)?.osIcon)
    if (live) symbol.append(el('span','dot live'))
    const detail=[h.port!==22?(h.username || 'ssh')+' · '+h.port:'ssh'+(h.username?', '+h.username:'')]
    if (h.jumpId) {
      const jump=jumpFor(h)
      detail.push(t('经由 ','via ')+(jump?.label || jump?.host || '…'))
    }
    if (this.query.trim() && h.group) detail.push(h.group)
    const text=labels(name,detail.join(' · '))
    if (h.jumpId) text.lastElementChild?.classList.add('route-hint')
    start.append(symbol,text)
    const status=live?t('已连接','Connected'):''
    const linked=inCloud && account?.identities?.[h.id]
    const login=linked==='key'?t('同步私钥','Synced key'):linked==='password'?t('同步密码','Synced password'):''
    if (hostView.list) {
      const extra=[h.group,...tags(h)].filter(Boolean).join(' · ')
      const line=el('span','host-column',el('bdi','cut',endpoint(h)),el('bdi','cut',extra))
      const info=el('span','host-column host-status',el('span','cut',status),el('span','cut',login))
      start.append(line,info)
      if (!h.jumpId) {
        // Preserve the port even when a long address is truncated.
        const destination=h.host.includes(':')?'['+h.host+']':h.host
        const compact=el('bdi','compact-address',el('span','cut',(h.username?h.username+'@':'')+destination))
        if (h.port!==22) compact.append(el('span','',':'+h.port))
        text.append(compact)
      }
    }
    start.title=address(h)
    start.setAttribute('aria-label',[name,address(h),status,login,detail.join(' · ')].filter(Boolean).join(' · '))
    start.setAttribute('aria-keyshortcuts','F2 Shift+F10 Shift+Space')
    start.setAttribute('aria-description',t('点图标或长按选择主机','Tap the icon or hold to select'))
    const card=el('article','host-card',start)
    card.classList.toggle('selected',h.id===this.selected)
    if (this.editing) {
      // While a draft is visible the directory switches editors, never logs in.
      card.classList.toggle('editing-host',this.editing===h.id)
      start.setAttribute('aria-description',t('编辑主机','Edit host'))
      start.removeAttribute('aria-keyshortcuts')
      start.onclick=()=>this.editor(h)
      start.onkeydown=e=>{if (e.key==='F2') {e.preventDefault();this.editor(h)}}
    } else this.selection.bind(card,start,[h],()=>connect(h),()=>this.actions(h))
    return card
  }

  render(resetScroll=false) {
    if (!this.list.isConnected) return
    const {groups:all,members,summaries}=groups()
    if (this.group) this.group=all.get(this.group.id)
    if (this.tag && !prefs.hosts.some(h=>tags(h).includes(this.tag!))) this.tag=undefined
    const search=this.query.trim().toLowerCase()
    const filtered=this.tag
    const folders=(this.group && !search) || filtered?[]:[...all.values()].filter(g=>g.label.toLowerCase().includes(search))
    this.matchingGroups=search?folders.filter(g=>g.label.toLowerCase()===search):[]
    const {list,sort}=hostView
    const compare=(a:string,b:string)=>compareNames(a,b)*(sort==='desc'?-1:1)
    folders.sort((a,b)=>compare(a.label,b.label))
    const rank=(h:Entry)=>{const i=prefs.resume.indexOf(h.id);return i<0?Infinity:i}
    const rows=this.rows=[...prefs.hosts,...summaries].filter(h=>{
      if ('summary' in h) {
        if (filtered) return false
        if (!search) return members.get(h.id)===this.group?.id
        const {groupId,host,port}=h.summary
        const addr=host && port?endpoint({host,port}):host
        return [title(h),addr,groupId && all.get(groupId)?.label].filter(Boolean)
          .join(' ').toLowerCase().includes(search)
      }
      if (filtered && !tags(h).includes(filtered)) return false
      if (search) return matchHost(h,search) || tags(h).some(tag=>tag.toLowerCase().includes(search))
      return filtered || members.get(h.id)===this.group?.id
    }).sort((a,b)=>(sort==='recent'?rank(a)-rank(b):0) || compare(title(a),title(b)))
    // In a folder or a search, Select all applies only to those results.
    // At the root every editable host is represented, including group tiles.
    const scope=!this.group && !search && !filtered?prefs.hosts:rows.filter((h):h is Host=>!('summary' in h))
    this.selection.resetRows(scope)
    const selected=rows.find(h=>h.id===this.selected)
    if (!selected) this.selected=undefined
    this.launch.disabled=!search && !this.selected
    const candidate=selected ?? (search && rows.length===1?rows[0]:undefined)
    const locked=candidate && 'summary' in candidate
    const folder=!selected && this.matchingGroups.length
    this.launch.firstElementChild!.textContent=folder?t('打开','Open'):locked?t('查看','Details'):t('连接','Connect')
    this.launch.title=folder?t('打开分组','Open group'):locked?t('查看只读原因','View read-only details'):t('快速连接','Quick connect')
    this.launch.setAttribute('aria-label',this.launch.title)
    this.toolbar()
    const content=document.createDocumentFragment()
    const reset=()=>{this.reset();this.search.value='';this.render(true);enterPage(this.list,true)}
    if (this.group && !search) content.append(el('div','row host-path',
      button(t('全部主机','All hosts'),Server,reset,'host-home'),icon(ChevronRight,16),el('bdi','cut',this.group.label)))
    if (filtered) content.append(button(filtered,X,reset,'host-clear'))
    const section=(label:string,count:number)=>{
      const heading=el('h2','host-caption',label)
      heading.append(el('small','',String(count)))
      const grid=el('div','host-grid')
      content.append(heading,grid)
      return grid
    }
    const live=new Set(liveSessions().map(s=>s.host.id))
    if (folders.length) {
      const grid=section(t('分组','Groups'),folders.length)
      const contained=new Map<string,Host[]>()
      for (const host of scope) {
        const id=members.get(host.id)
        if (id) {
          if (!contained.has(id)) contained.set(id,[])
          contained.get(id)!.push(host)
        }
      }
      const connected=new Map<string,number>()
      for (const id of live) {
        const group=members.get(id)
        if (group) connected.set(group,(connected.get(group) ?? 0)+1)
      }
      for (const folder of folders) {
        const open=el('button','group-link')
        open.type='button'
        const symbol=badge('group')
        const count=connected.get(folder.id)
        let detail=String(folder.count)+t(' 台主机',folder.count===1?' host':' hosts')
        if (count) {
          symbol.append(el('span','dot live'))
          detail+=' · '+t('已连接 '+count+' 台',count+' connected')
        }
        open.append(symbol,labels(folder.label,detail),icon(ChevronRight,16))
        const card=el('article','group-card',open)
        if (this.editing) open.onclick=()=>this.openGroup(folder)
        else this.selection.bind(card,open,contained.get(folder.id) ?? [],()=>this.openGroup(folder))
        grid.append(card)
      }
    }
    if (rows.length) {
      const grid=section(t('主机','Hosts'),rows.length)
      grid.classList.add('hosts')
      for (const h of rows) grid.append(this.card(h,live.has(h.id)))
    } else if (!folders.length) {
      const first=!filtered && !search
      const empty=el('section','welcome',art(first),el('h2','',first && this.group?t('此组还没有主机','No hosts in this group'):first?
        t('添加第一台主机','Add your first host'):t('未找到主机','No results found')),
        el('p','muted',first && this.group?t('新建主机时会自动选择当前分组。','New hosts will use this group.'):first?
          t('新建 SSH 连接，或导入已有的 SSH 配置。','Save an SSH connection or import an existing configuration.'):
          t('调整搜索条件，或直接输入 SSH 地址。','Adjust your search or enter an SSH address.')))
      if (first) {
        const actions=el('div','row',button(t('新建主机','New host'),Plus,this.create,'primary'))
        if (!this.group) actions.append(button(t('导入配置','Import'),FileUp,this.import,'subtle'))
        empty.append(actions)
      } else empty.append(button(t('清除筛选','Clear filters'),X,reset,'subtle'))
      content.append(empty)
    }
    this.list.classList.toggle('list',list)
    this.list.replaceChildren(content)
    this.selection.paint()
    if (this.editing) {
      this.launch.firstElementChild!.textContent=folder?t('打开','Open'):t('编辑','Edit')
      this.launch.title=folder?t('打开分组','Open group'):t('编辑主机','Edit host')
      this.launch.setAttribute('aria-label',this.launch.title)
      this.launch.disabled=!folder && (!candidate || !!locked)
      for (const row of this.list.querySelectorAll<HTMLButtonElement>('.host-readonly button')) row.disabled=true
    }
    if (resetScroll) {
      this.list.scrollTop=0
      this.align()
    }
  }
}
