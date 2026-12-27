import { ArrowRightLeft, ChevronRight, FolderOpen, Globe, Search } from 'lucide'
import { badge } from '../../../console/src/artwork'
import { endpoint, matchHost, type Host } from './model'
import { hostMetadata, prefs } from './store'
import { openHostTool, openSessionTool, sessions, type HostTool, type Session } from './sessions'
import { button, el, field, icon, t, toast } from './ui'
import './tool-directory.css'

export class ToolDirectory {
  private list=el('div','tool-list')
  private search=field('')
  private mode:HostTool='files'

  mount(main:HTMLElement,mode:HostTool,manage:()=>void) {
    this.mode=mode
    const [label,graphic,description]=({
      files:['SFTP',FolderOpen,t('浏览远端目录，上传或下载文件。','Browse remote folders, upload and download files.')],
      forwards:[t('端口转发','Port forwarding'),ArrowRightLeft,t('管理本地、远程和动态转发。','Manage local, remote and dynamic forwards.')],
      browser:[t('浏览器','Browser'),Globe,t('选择 SSH 主机，打开它可以访问的网页。','Choose an SSH host to open a page it can reach.')],
    } as const)[mode]
    const hint=t('搜索主机、地址、分组或标签','Hosts, addresses, groups or tags')
    const input=this.search=field(hint,'',255,'search')
    input.setAttribute('aria-label',hint)
    input.oninput=()=>this.render(true)
    input.onkeydown=e=>{
      if (e.key!=='Enter' || e.isComposing || e.keyCode===229) return
      e.preventDefault()
      const matches=this.list.querySelectorAll<HTMLButtonElement>('.tool-session,.tool-host')
      if (input.value.trim() && matches.length===1) matches[0].click()
      else toast(t('请选择一个会话或主机','Choose a session or host'))
    }
    const intro=el('header','tool-head',el('h1','',icon(graphic,22),label),
      el('label','tool-search',icon(Search,17),input))
    const caption=el('p','tool-intro',description)
    this.list=el('div','tool-list')
    main.replaceChildren(intro,caption,this.list)
    if (!prefs.hosts.length && !sessions.length) this.list.append(
      el('div','empty',icon(graphic,34),el('h2','',t('先添加一台 SSH 主机','Add an SSH host first')),
        button(t('连接管理','Connections'),null,manage,'primary')))
    else this.render(true)
  }

  render(reset=false) {
    if (!this.list.isConnected || (!prefs.hosts.length && !sessions.length && this.list.querySelector('.empty'))) return
    const q=this.search.value.trim().toLowerCase()
    const matches=(h:Host,current=true)=>matchHost(h,q) ||
      (current && hostMetadata(h).tags?.some(tag=>tag.toLowerCase().includes(q)))
    // A still-open terminal may predate an endpoint change. Never attach the
    // replacement host's tags to an unrelated live connection with the same ID.
    const live=sessions.filter(s=>s.state==='live').map(session=>{
      const current=session.current()
      const host=current?prefs.hosts.find(h=>h.id===session.host.id) ?? session.host:session.host
      return {session,host,current}
    }).filter(({session,host,current})=>matches(host,current) || session.destination.toLowerCase().includes(q) ||
      session.title.toLowerCase().includes(q))
    const hosts=prefs.hosts.filter(h=>matches(h)).sort((a,b)=>(a.label || a.host).localeCompare(b.label || b.host))
    const content=document.createDocumentFragment()
    const section=(title:string,rows:HTMLButtonElement[])=>{
      if (rows.length) content.append(el('h2','',title,el('small','',String(rows.length))),el('div','tool-grid',...rows))
    }
    section(t('已连接','Connected'),live.map(({host,session,current})=>this.row(host,session,current)))
    section(t('选择主机','Choose a host'),hosts.map(h=>this.row(h)))
    if (!content.childNodes.length) content.append(el('p','muted',t('没有匹配的主机','No matching hosts')))
    this.list.replaceChildren(content)
    if (reset) this.list.scrollTop=0
  }

  private row(h:Host,s?:Session,current=true) {
    const tool=this.mode
    const start=button('',null,()=>{
      this.search.blur()
      if (s) openSessionTool(s,tool)
      else openHostTool(h,tool)
    },s?'tool-session':'tool-host')
    const target=s?.destination ?? (h.username?h.username+'@':'')+endpoint(h)
    const name=s?.title || h.label || h.host
    const meta=current?hostMetadata(h):{}
    const os=s?s.osIcon:meta.osIcon
    const info=el('span','lines',el('bdi','cut',name),el('bdi','cut',target))
    if (s && tool==='forwards') {
      const rules=s.tunnels.activeRules
      for (const rule of rules) {
        const label=rule.kind==='dynamic'?'SOCKS5':rule.kind==='remote'?t('远程','Remote'):t('本地','Local')
        info.append(el('small','cut',label+' · 127.0.0.1:'+rule.localPort+(rule.kind==='dynamic'?'':' → '+endpoint(rule))))
      }
      if (!rules.length) info.append(el('small','',t('新建转发','New forward')))
    } else {
      const subtitle=[h.group,...meta.tags ?? []].filter(Boolean).join(' · ')
      if (subtitle) info.append(el('small','cut',subtitle))
    }
    start.append(badge(os),info,icon(ChevronRight,16))
    start.title=name+' · '+target
    return start
  }
}
