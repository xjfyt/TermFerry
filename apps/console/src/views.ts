import { Ellipsis, Folder, Info, LayoutGrid, Link2Off, List, Monitor, Pencil, RefreshCw, Search, Server, ShieldCheck, ShieldOff, SquareTerminal, X } from 'lucide'
import { remote, request, targetPath, type Account, type Audit, type Device, type Target } from './api'
import { button, date, el, eventLabel, icon, showDialog, t, type Icon } from './ui'

export type Page = 'hosts' | 'devices' | 'logs' | 'account'
export function pageTitle(page: Page) {
  return { hosts: t('我的主机', 'Hosts'), devices: t('登录设备', 'Devices'), logs: t('连接日志', 'Activity'),
    account: t('账户与安全', 'Account & security') }[page]
}

export function empty(glyph: Icon, title: string, body: string) {
  return el('div', 'empty', el('span', 'empty-icon', icon(glyph, 29)), el('h2', '', title), el('p', '', body))
}

export function heading(page: Page, refresh?: () => void) {
  const h = el('div', 'heading', el('h1', '', pageTitle(page)))
  if (refresh) h.append(button(t('刷新', 'Refresh'), RefreshCw, refresh, 'solo'))
  return h
}

function pair(name: string, value: string) {
  return el('div', 'pair', el('span', 'hint', name), el('bdi', 'value', value))
}

export class HostsView {
  private search = ''
  private group = ''
  private list = false
  private targets: Target[] = []
  private rows = el('div', 'rows')
  private input = el('input')
  private matches: Target[] = []
  private launch = button(t('连接', 'Connect'), null, () => this.launchFirst(), 'primary')
  private filter = el('div', 'filters')

  constructor(private readonly open: (target: Target) => void, private readonly removed: (target: Target) => void) {}

  reset() {
    this.targets = this.matches = []
    this.group = this.search = this.input.value = ''
    this.rows.replaceChildren()
    this.filter.replaceChildren()
  }

  focus() { this.input.focus(); this.input.select() }

  private launchFirst() {
    if (this.matches.length === 1) this.open(this.matches[0])
    else this.rows.querySelector<HTMLButtonElement>('.connect')?.focus()
  }

  mount(container: HTMLElement, targets: Target[], refresh: () => void) {
    this.targets = targets.sort((a, b) => a.label.localeCompare(b.label, undefined, { numeric: true }))
    if (!targets.some(x => x.group === this.group)) this.group = ''
    this.input = el('input')
    this.input.type = 'search'
    this.input.autocomplete = 'off'
    this.input.spellcheck = false
    this.input.value = this.search
    this.input.placeholder = t('搜索名称、地址或分组', 'Search hosts, addresses or groups')
    this.input.setAttribute('aria-label', this.input.placeholder)
    this.input.oninput = () => { this.search = this.input.value; this.draw() }
    this.input.onkeydown = e => {
      if (e.isComposing) return
      if (e.key === 'Enter') {
        e.preventDefault()
        this.launchFirst()
      }
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        this.rows.querySelector<HTMLButtonElement>('.connect')?.focus()
      }
    }
    this.launch = button(t('连接', 'Connect'), null, () => this.launchFirst(), 'primary')
    this.filter = el('div', 'filters')
    const searchbar = el('div', 'search', icon(Search, 19), this.input, el('kbd', '', '/'), this.launch)
    this.rows = el('div', 'rows')
    container.replaceChildren(heading('hosts', refresh), searchbar, this.filter, this.rows)
    this.draw()
  }

  private draw() {
    const changeGroup = (group: string) => { this.group = group; this.draw() }
    const toggle = button(this.list ? t('卡片视图', 'Grid view') : t('列表视图', 'List view'),
      this.list ? LayoutGrid : List, () => { this.list = !this.list; this.draw() }, 'solo')
    const groups = new Set(this.targets.map(x => x.group).filter(Boolean))
    this.filter.replaceChildren()
    if (groups.size) {
      const all = button(t('全部', 'All'), null, () => changeGroup(''), this.group ? '' : 'active')
      const groupButtons = el('div', 'group-buttons', all)
      for (const name of groups) {
        const btn = button(name, Folder, () => changeGroup(name), this.group === name ? 'active' : '')
        groupButtons.append(btn)
      }
      this.filter.append(groupButtons)
    }
    const needle = this.search.toLocaleLowerCase().trim()
    this.matches = this.targets.filter(target =>
      (!this.group || target.group === this.group) &&
      [target.label, target.group, remote(target)].some(v => v.toLocaleLowerCase().includes(needle)))
    const count = this.matches.length
    this.launch.disabled = !count
    this.filter.append(el('span', 'count', count + t(' 台主机', count === 1 ? ' host' : ' hosts')), toggle)
    if (!this.targets.length) {
      this.rows.replaceChildren(empty(Server, t('还没有授权的主机', 'No authorized hosts'),
        t('在桌面端打开主机设置，确认指纹并启用 Web SSH。', 'In the desktop app, verify the host fingerprint and enable Web SSH.')))
    } else if (!count) {
      this.rows.replaceChildren(empty(Search, t('没有匹配的主机', 'No results found'),
        t('试试其他搜索词或分组。', 'Try another search or group.')))
    } else {
      this.rows.replaceChildren(el('div', this.list ? 'host-list' : 'host-grid', ...this.matches.map(x => this.card(x))))
    }
  }

  private card(target: Target) {
    const connect = button('', null, () => this.open(target), 'connect')
    connect.title = t('连接到 ', 'Connect to ') + target.label
    const name = el('bdi', 'truncate', target.label)
    connect.append(el('span', 'server', icon(SquareTerminal, 22)),
      el('span', 'name', name, el('bdi', 'hint truncate', remote(target))),
      el('span', 'host-tail', target.group || 'SSH'))
    const more = button(t('主机详情', 'Host details'), Ellipsis, () => {
      const details = el('div', 'pairs',
        pair(t('名称', 'Name'), target.label), pair(t('目标', 'Target'), remote(target)),
        pair(t('分组', 'Group'), target.group || '—'),
        pair(t('网关身份', 'Gateway identity'), target.identity),
        pair(t('主机指纹', 'Fingerprint'), target.fingerprint))
      const revoke = button(t('撤销网页授权', 'Revoke web access'), Link2Off, () => {
        revoke.closest('dialog')?.close()
        showDialog(t('撤销网页授权？', 'Revoke web access?'),
          el('p', '', t('网页会话将断开，桌面连接不受影响。', 'Browser sessions will close. Desktop access is unaffected.'),
            el('strong', 'subject', target.label)), t('撤销', 'Revoke'), async () => {
              await request(targetPath(target), 'DELETE')
              this.removed(target)
            }, true)
      }, 'subtle-danger')
      showDialog(t('主机详情', 'Host details'), el('div', '', details, revoke))
    }, 'solo')
    return el('article', 'host', connect, more)
  }
}

export function devices(container: HTMLElement, items: Device[], refresh: () => void) {
  const labels = { trusted: t('已信任', 'Trusted'), pending: t('待批准', 'Pending'), revoked: t('已撤销', 'Revoked') }
  const list = el('div', 'items')
  container.replaceChildren(heading('devices', refresh),
    el('p', 'intro', t('这是同步账户的设备列表。请在已信任的桌面设备上批准新设备。', 'Approve new devices from a trusted desktop before they can sync.')), list)
  for (const item of items) {
    const path = 'devices/' + encodeURIComponent(item.id)
    const row = el('article', 'device item',
      el('span', 'server', icon(Monitor, 21)),
      el('div', 'name', el('bdi', 'truncate', item.name),
        el('div', 'hint', [item.platform, item.arch, item.version].join(' · '))),
      el('div', 'stamps',
        el('span', '', t('最近活跃 ', 'Last seen ') + date(item.last_active)),
        el('span', '', t('上次同步 ', 'Last sync ') + date(item.last_sync))),
      el('span', 'state ' + item.status, labels[item.status]))
    const actions = el('div', 'row-actions')
    if (item.status !== 'revoked') {
      actions.append(button(t('重命名', 'Rename'), Pencil, () => {
        const field = el('input')
        field.required = field.autofocus = true
        field.value = item.name
        field.maxLength = 64
        field.setAttribute('aria-label', t('设备名', 'Device name'))
        showDialog(t('重命名设备', 'Rename device'), field, t('保存', 'Save'), async () => {
          const name = field.value.trim()
          if (!name) throw new Error(t('请输入设备名。', 'Enter a device name.'))
          await request(path, 'PATCH', { name })
          refresh()
        })
      }, 'solo'), button(t('撤销设备', 'Revoke device'), ShieldOff, () => {
        showDialog(t('撤销设备？', 'Revoke device?'),
          el('p', '', t('此设备将无法继续同步。已保存到本地的数据不会自动删除。', 'Stops future sync. Data stored locally on this device will not be erased.'),
            el('strong', 'subject', item.name)),
          t('撤销', 'Revoke'), async () => {
            await request(path + '/revoke', 'POST', {})
            refresh()
          }, true)
      }, 'solo subtle-danger'))
    }
    row.append(actions)
    list.append(row)
  }
  if (!items.length) list.append(empty(Monitor, t('还没有登录设备', 'No devices yet'), t('在桌面端登录后，设备将显示在这里。', 'Sign in from the desktop app to see your devices.')))
}

export function activity(container: HTMLElement, items: Audit[], refresh: () => void) {
  const filter = el('select')
  filter.setAttribute('aria-label', t('事件类型', 'Event type'))
  filter.add(new Option(t('所有事件', 'All events'), ''))
  for (const code of new Set(items.map(x => x.event))) filter.add(new Option(eventLabel(code), code))
  const rows = el('div', 'items')
  const draw = () => {
    rows.replaceChildren()
    for (const item of items.filter(x => !filter.value || x.event === filter.value)) {
      const problem = ['denied', 'ssh_failed', 'timeout', 'transport_error', 'fingerprint'].includes(item.event)
      const label = el('div', 'log-target', item.target_id)
      label.title = t('主机 ID', 'Target ID')
      const ref = el('div', 'log-target', item.session_id || '—')
      ref.title = t('会话追踪 ID', 'Session trace ID')
      rows.append(el('article', 'log item',
        el('span', problem ? 'error' : '', eventLabel(item.event)), label, ref,
        el('span', 'hint', date(item.at))))
    }
    if (!rows.childElementCount) rows.append(empty(Info, t('暂无记录', 'No activity yet'), t('授权和连接事件将显示在这里。', 'Authorization and connection events will appear here.')))
  }
  filter.onchange = draw
  container.replaceChildren(heading('logs', refresh),
    el('div', 'log-caption', el('p', 'intro', t('最近 200 条事件 · 不含命令和终端输出', 'Last 200 events · Commands and terminal output excluded')), filter),
    el('div', 'log labels', ...[t('事件', 'Event'), t('主机 ID', 'Target ID'), t('追踪 ID', 'Trace ID'), t('时间', 'Time')].map(text => el('span', '', text))), rows)
  draw()
}

export function accountView(container: HTMLElement, user: Account, logout: () => void) {
  const notices = el('a', '', t('开源组件许可', 'Open source notices'))
  notices.href = '/notices.txt'
  notices.target = '_blank'
  notices.rel = 'noreferrer'
  container.replaceChildren(heading('account'),
    el('div', 'account-block',
      el('div', 'identity', icon(ShieldCheck, 24), el('h2', '', 'Casdoor SSO')),
      el('div', 'pairs', pair(t('账户标识', 'Account ID'), user.subject),
        pair(t('服务地址', 'Service'), location.origin)),
      el('p', 'intro', t('密码与多因素认证由 Casdoor 管理。如需切换账户，请退出后重新登录。', 'Casdoor manages passwords and MFA. To switch accounts, sign out and sign in again.')),
      button(t('退出登录', 'Sign out'), X, logout, 'subtle-danger')),
    el('div', 'account-block',
      el('h2', '', t('设备恢复', 'Device recovery')),
      el('p', 'intro', t('新设备需由已信任的桌面端批准，或在桌面端使用离线恢复凭据。网站不会索取你的恢复密钥。', 'Approve a new device from a trusted desktop or use its offline recovery option. This site will never ask for your recovery key.')),
      notices))
}
