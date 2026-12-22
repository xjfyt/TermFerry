import { ArrowRight, CloudOff, Languages, LogOut, MonitorSmartphone, Plus, RefreshCw, ScrollText, Server, ShieldCheck, SquareTerminal, X } from 'lucide'
import { ApiError, authenticate, request, type Account, type Audit, type Device, type Target } from './api'
import { badge, mask } from './artwork'
import { Session } from './session'
import { button, el, icon, showDialog, t, toggleLanguage, wordmark } from './ui'
import { accountView, activity, devices, empty, heading, HostsView, pageTitle, type Page } from './views'
import './style.css'
import './desktop.css'

const app = document.querySelector<HTMLElement>('#app')!
const tabs = el('div', 'tabs')
const side = el('aside')
const pageBody = el('main', 'body')
const shell = el('div', 'workspace', side, pageBody)
const sessions = new Set<Session>()
const hosts = new HostsView(connect, target => {
  for (const s of sessions) if (s.target.id === target.id) closeTab(s)
  void load()
})
const topBar = el('header', '', tabs)
let account: Account | null = null
let active: Session | null = null
let page: Page = 'hosts'
let generation = 0
let signInKind: 'normal' | 'expired' | 'failed' = 'normal'

function language() {
  return button(t('English', '简体中文'), Languages, () => {
    toggleLanguage()
    if (!account) return signIn(signInKind)
    for (const session of sessions) session.render()
    renderTabs()
    void load()
  }, 'language')
}

function signIn(kind: typeof signInKind = 'normal') {
  signInKind = kind
  clear()
  const anchor = el('a', 'primary login-action', t('登录', 'Sign in'), icon(ArrowRight, 19))
  anchor.href = '/v1/auth/login'
  const content = el('div', 'login',
    wordmark(), el('h1', '', t('连接你的主机', 'Connect to your hosts')),
    el('p', 'intro', t('在浏览器中访问同步的主机和分组，直接打开 SSH 终端。', 'Find your synced hosts and groups, then open an SSH session in your browser.')))
  if (kind === 'failed') {
    content.append(el('p', 'error', t('无法访问登录服务。', 'The sign-in service is unavailable.')),
      button(t('重试', 'Retry'), RefreshCw, () => void bootstrap(), 'primary'))
  } else {
    if (kind === 'expired') content.append(el('p', 'error', t('会话已失效，请重新登录。', 'Session expired. Sign in again.')))
    content.append(anchor)
  }
  const hero = el('div', 'illustration', el('div', 'sun'), el('div', 'sea'), el('div', 'sail'))
  hero.setAttribute('aria-hidden', 'true')
  app.replaceChildren(el('div', 'splash', el('div', 'login-panel', hero, content), language()))
}

function clear() {
  generation++
  account = null
  active = null
  page = 'hosts'
  authenticate('')
  for (const session of sessions) session.dispose()
  sessions.clear()
  hosts.reset()
  side.replaceChildren()
  pageBody.replaceChildren()
  tabs.replaceChildren()
  shell.hidden = false
  for (const dialog of document.querySelectorAll('dialog')) dialog.remove()
  app.replaceChildren()
}

function logout() {
  showDialog(t('退出登录？', 'Sign out?'),
    el('p', '', t('此浏览器中的终端会话也将断开。', 'Terminal sessions in this browser will disconnect.')),
    t('退出登录', 'Sign out'), async () => {
      await request('logout', 'POST')
      signIn()
      channel?.postMessage('signed-out')
    }, true)
}

function openPage(next: Page) {
  activate(null)
  page = next
  void load()
}

function renderTabs() {
  const home = button(t('连接管理', 'Connections'), null, () => activate(null), 'tab' + (!active ? ' current' : ''))
  home.prepend(mask('connections'))
  tabs.replaceChildren(home)
  for (const s of sessions) {
    const tab = button('', null, () => activate(s))
    tab.title = s.target.label
    tab.append(badge(s.target.icon), el('bdi', 'truncate', s.target.label))
    tabs.append(el('div', s === active ? 'tab current' : 'tab', tab,
      button(t('关闭', 'Close') + ' ' + s.target.label, X, () => confirmClose(s), 'solo close-tab')))
  }
  tabs.append(button(t('新建连接', 'New connection'), Plus, () => { openPage('hosts') }, 'solo'))
}

function activate(next: Session | null) {
  active = next
  shell.hidden = !!next
  for (const s of sessions) s.show(s === next)
  renderTabs()
  tabs.querySelector('.current')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
}

function closeTab(s: Session) {
  s.dispose()
  sessions.delete(s)
  if (active === s) activate(Array.from(sessions).at(-1) ?? null)
  else renderTabs()
}

function confirmClose(s: Session) {
  if (s.state === 'closed') return closeTab(s)
  showDialog(t('断开连接？', 'Disconnect?'),
    el('p', '', t('此终端的会话将结束。', 'This terminal session will end.'), el('strong', 'subject', s.target.label)),
    t('断开', 'Disconnect'), async () => closeTab(s), true)
}

function connect(target: Target) {
  if (!account) return
  const session = new Session(target, renderTabs, () => confirmClose(session), refresh => {
    closeTab(session)
    if (refresh) openPage('hosts')
    else if (!target.managed) connect(target)
    else {
      // Accepting a new host key changes the catalog version for the next ticket.
      const owner = account
      void request<Target[]>('web-targets').then(items => {
        if (!owner || account !== owner) return
        const updated = items.find(t => t.id === target.id)
        if (updated && updated.host === target.host && updated.port === target.port &&
          updated.username === target.username && (!target.fingerprint || target.fingerprint === updated.fingerprint)) connect(updated)
        else openPage('hosts')
      }).catch(() => { if (owner && account === owner) openPage('hosts') })
    }
  }, () => { if (page === 'hosts') void load() })
  sessions.add(session)
  app.append(session.panel)
  shell.hidden = true
  activate(session)
  void session.start()
}

async function load() {
  if (!account) return
  const requestID = ++generation
  const nav = el('nav')
  for (const [key, glyph] of [['hosts', Server], ['devices', MonitorSmartphone], ['logs', ScrollText], ['account', ShieldCheck]] as const) {
    const btn = button(pageTitle(key), glyph, () => openPage(key), page === key ? 'chosen' : '')
    if (key === page) btn.setAttribute('aria-current', 'page')
    nav.append(btn)
  }
  side.replaceChildren(nav, el('div', 'side-tools', language(),
    button(t('退出登录', 'Sign out'), LogOut, logout, 'solo')))
  const refresh = () => void load()
  pageBody.classList.toggle('directory', page === 'hosts')
  if (page === 'account') return accountView(pageBody, account, logout)
  pageBody.replaceChildren(heading(page), el('p', 'hint loading', t('正在加载…', 'Loading…')))
  try {
    if (page === 'hosts') {
      const targets = await request<Target[]>('web-targets')
      if (generation !== requestID) return
      hosts.mount(pageBody, targets, refresh, () => openPage('devices'))
    } else if (page === 'devices') {
      const devicesList = await request<Device[]>('devices')
      if (generation !== requestID) return
      devices(pageBody, devicesList, refresh)
    } else {
      const logs = await request<Audit[]>('web-events')
      if (generation !== requestID) return
      activity(pageBody, logs, refresh)
    }
  } catch (err) {
    if (requestID !== generation) return
    const msg = empty(CloudOff, t('无法加载', 'Could not load'), err instanceof ApiError ? err.message : t('数据格式错误', 'Unexpected data format'))
    msg.append(button(t('重试', 'Retry'), RefreshCw, refresh, 'muted-btn'))
    pageBody.replaceChildren(heading(page), msg)
  }
}

async function bootstrap() {
  clear()
  app.append(el('div', 'splash', icon(SquareTerminal, 30), 'TermFerry'))
  const id = generation
  try {
    const user = await request<Account>('me')
    if (generation !== id) return
    if (!user.csrf || user.kind !== 'web') return signIn('failed')
    account = user
    authenticate(user.csrf)
    app.replaceChildren(topBar, shell)
    renderTabs()
    await load()
  } catch (err) {
    if (generation === id) signIn(err instanceof ApiError && err.status === 401 ? 'normal' : 'failed')
  }
}

const channel = 'BroadcastChannel' in window ? new BroadcastChannel('termferry-session') : null
channel?.addEventListener('message', event => { if (event.data === 'signed-out') signIn() })
window.addEventListener('termferry-expired', () => signIn('expired'))
window.addEventListener('pagehide', clear)
window.addEventListener('pageshow', e => { if (e.persisted) void bootstrap() })
window.addEventListener('beforeunload', event => {
  if (Array.from(sessions).some(x => x.state !== 'closed')) {
    event.preventDefault()
    event.returnValue = true
  }
})
window.addEventListener('keydown', e => {
  if (!account || active || e.isComposing || document.querySelector('dialog[open]')) return
  if (e.key === '/' && page === 'hosts' && !(e.target instanceof HTMLInputElement)) {
    e.preventDefault()
    hosts.focus()
  }
})

// Check cookie expiry even if no requests are made while the user is in a terminal.
async function checkSession() {
  const previous = account
  if (!previous) return
  try {
    const user = await request<Account>('me')
    if (account === previous && (user.subject !== previous.subject || user.csrf !== previous.csrf)) signIn('expired')
  } catch { /* 401 dispatches the expiry event. A temporary network issue doesn't imply logout. */ }
}
window.setInterval(checkSession, 60000)
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') void checkSession()
})
void bootstrap()
