import { badge } from './artwork'
import { enrollment, nextStep } from './enrollment'
import { directory, groupKey, detail, type Availability } from './directory'
import { ArrowDownAZ, ArrowUpAZ, ChevronRight, Tags, Ellipsis, Info, LayoutGrid, Link2Off, List, Monitor, Pencil, RefreshCw, Search, Server, ShieldCheck, ShieldOff, X } from 'lucide'
import { remote, request, targetPath, type Account, type Audit, type Device, type Target } from './api'
import { button, date, el, eventLabel, icon, showDialog, t, type Icon } from './ui'

export type Page = 'hosts' | 'devices' | 'logs' | 'account'
export function pageTitle(page: Page) {
  return { hosts: t('主机', 'Hosts'), devices: t('登录设备', 'Devices'), logs: t('连接日志', 'Activity'),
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

type SyncSummary = { records: number, last_sync: number | null }

export class HostsView {
  private search = ''
  private group = ''
  private tag = ''
  private list = false
  private descending = false
  private availability: Availability = 'all'
  private targets: Target[] = []
  private rows = el('div', 'rows')
  private input = el('input')
  private matches: Target[] = []
  private launch = button(t('连接', 'Connect'), null, () => this.launchFirst(), 'primary')
  private filter = el('div', 'filters')

  constructor(private readonly open: (target: Target) => void, private readonly removed: (target: Target) => void) {}

  reset() {
    this.targets = this.matches = []
    this.availability = 'all'
    this.tag = this.group = this.search = this.input.value = ''
    this.rows.replaceChildren()
    this.filter.replaceChildren()
  }

  focus() { this.input.focus(); this.input.select() }

  private launchFirst() {
    if (!this.search.trim()) return
    if (this.matches.length === 1) this.launchTarget(this.matches[0])
    else this.rows.querySelector<HTMLButtonElement>('.connect')?.focus()
  }

  mount(container: HTMLElement, targets: Target[], refresh: () => void, showDevices: () => void) {
    this.targets = targets
    if (!targets.some(x => x.tags?.includes(this.tag))) this.tag = ''
    if (!targets.some(x => groupKey(x) === this.group)) this.group = ''
    this.input = el('input')
    this.input.type = 'search'
    this.input.autocomplete = 'off'
    this.input.spellcheck = false
    this.input.value = this.search
    this.input.placeholder = t('搜索名称、地址或分组', 'Search hosts, addresses or groups')
    this.input.setAttribute('aria-label', this.input.placeholder)
    this.input.oninput = () => { this.search = this.input.value; this.draw() }
    this.input.onkeydown = e => {
      if (e.key === 'Escape' && !e.isComposing && !this.search && this.group) {
        this.group = ''
        this.draw()
        return
      }
      if (e.isComposing) return
      if (e.key === 'Enter') {
        e.preventDefault()
        this.launchFirst()
      }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault()
        const hosts = this.rows.querySelectorAll<HTMLButtonElement>('.connect')
        hosts[e.key === 'ArrowDown' ? 0 : hosts.length - 1]?.focus()
      }
    }
    this.launch = button(t('连接', 'Connect'), null, () => this.launchFirst(), 'primary')
    this.filter = el('div', 'filters')
    const searchbar = el('div', 'search', icon(Search, 16), this.input, this.launch)
    this.rows = el('div', 'rows')
    this.rows.onkeydown = e => {
      if (e.isComposing || !(e.target instanceof HTMLButtonElement)) return
      if (e.key === 'Escape') {
        e.preventDefault()
        this.focus()
        return
      }
      if (!e.target.classList.contains('connect') || !['ArrowUp', 'ArrowDown'].includes(e.key)) return
      const cards = [...this.rows.querySelectorAll<HTMLButtonElement>('.connect')]
      const index = cards.indexOf(e.target)
      e.preventDefault()
      cards[(index + (e.key === 'ArrowUp' ? -1 : 1) + cards.length) % cards.length]?.focus()
    }
    const summary = button(t('主机 ', 'Hosts ') + targets.length, Server, showDevices, 'sync-info')
    const count = targets.filter(host => host.available).length
    summary.title = t('已有凭据 ', 'With credentials ') + count
    void request<SyncSummary>('sync-summary').then(info => {
      summary.title += t(' · 同步记录 ', ' · Records ') + info.records
      if (info.last_sync) summary.title += t(' · 上次同步 ', ' · Last sync ') + date(info.last_sync)
    }).catch(() => {})
    const tools = el('div', 'directory-tools', summary,
      button(t('刷新', 'Refresh'), RefreshCw, refresh, 'solo'), this.filter)
    container.replaceChildren(searchbar, tools, this.rows)
    this.draw()
  }

  private launchTarget(target: Target) {
    if (target.available !== false || target.can_prompt) return this.open(target)
    showDialog(t('无法建立连接', 'Cannot connect'),
      el('p', '', t('请在桌面端检查主机指纹和跳板机配置。同步完成后刷新主机列表。', 'Check the host key and jump host for this host in the desktop app. Refresh this list after syncing.'),
        el('strong', 'subject', target.label)))
  }

  private draw() {
    const changeGroup = (group: string) => {
      this.group = group
      this.search = this.input.value = ''
      this.draw()
      this.input.focus()
    }
    const toggle = button(this.list ? t('卡片视图', 'Grid view') : t('列表视图', 'List view'),
      this.list ? LayoutGrid : List, () => { this.list = !this.list; this.draw() }, 'solo')
    const sort = button(this.descending ? t('按名称升序', 'Sort A–Z') : t('按名称降序', 'Sort Z–A'),
      this.descending ? ArrowUpAZ : ArrowDownAZ, () => { this.descending = !this.descending; this.draw() }, 'solo')
    const filter = el('select', 'availability')
    filter.setAttribute('aria-label', t('筛选主机', 'Filter hosts'))
    filter.add(new Option(t('全部主机', 'All hosts'), 'all'))
    filter.add(new Option(t('已有凭据', 'With credentials'), 'ready'))
    filter.add(new Option(t('缺少凭据', 'Missing credentials'), 'missing'))
    filter.value = this.availability
    filter.onchange = () => { this.availability = filter.value as Availability; this.draw() }
    const tags = el('select')
    tags.setAttribute('aria-label', t('标签', 'Tags'))
    tags.add(new Option(t('全部标签', 'All tags'), ''))
    for (const label of new Set(this.targets.flatMap(h => h.tags ?? []))) tags.add(new Option(label, label))
    tags.value = this.tag
    tags.onchange = () => { this.tag = tags.value; this.draw() }
    const tagButton = el('label', 'tag-filter', icon(Tags,16), tags)
    tagButton.title = this.tag || t('标签', 'Tags')
    const { matches, groups } = directory(this.targets, this.group, this.search, this.availability, this.descending, this.tag)
    this.matches = matches
    this.launch.disabled = !this.search.trim() || !matches.length
    this.filter.replaceChildren(filter, toggle, ...(tags.length > 1 ? [tagButton] : []), sort)
    this.rows.replaceChildren()
    this.rows.scrollTop = 0
    this.rows.classList.toggle('list', this.list)
    if (this.group) {
      const selected = this.targets.find(h => groupKey(h) === this.group)
      this.rows.append(el('div', 'breadcrumb', button(t('全部主机', 'All hosts'), Server, () => changeGroup('')),
        icon(ChevronRight, 15), el('bdi', 'truncate', selected?.group ?? '')))
    }
    if (this.tag) this.rows.append(button(this.tag, X, () => { this.tag = ''; this.draw() }, 'muted-btn'))
    if (!this.targets.length) {
      this.rows.append(empty(Server, t('暂无主机', 'No hosts yet'),
        t('在桌面端添加主机并同步，然后刷新此页面。', 'Add a host in the desktop app, sync, then refresh this page.')))
      return
    }
    if (!matches.length && !groups.length) {
      const msg = empty(Search, t('没有匹配的主机', 'No results found'),
        t('试试其他搜索词或筛选条件。', 'Try another search or filter.'))
      msg.append(button(t('清除筛选', 'Clear filters'), X, () => { this.availability = 'all'; this.tag = ''; changeGroup('') }, 'muted-btn'))
      this.rows.append(msg)
      return
    }
    const section = (title:string, count:number) =>
      el('h2', 'section-label', title, ...(this.list ? [el('span', 'count', String(count))] : []))
    if (groups.length) {
      const folders = el('div', 'host-grid')
      for (const [id, { name, count }] of groups) {
        const folder = button('', null, () => changeGroup(id), 'folder')
        folder.title = name
        folder.append(badge('group'), el('span','name',el('bdi','truncate',name),
          el('span','hint', count + t(' 台主机',' hosts'))))
        folders.append(folder)
      }
      this.rows.append(section(t('分组','Groups'),groups.length), folders)
    }
    if (matches.length) this.rows.append(section(t('主机','Hosts'),matches.length),
      el('div', 'host-grid', ...matches.map(x => this.card(x))))
  }

  private card(target: Target) {
    const missing = target.available === false
    const connect = button('', null, () => this.launchTarget(target), 'connect')
    connect.title = target.label + ' · ' + remote(target)
    const name = el('bdi', 'truncate', target.label)
    const text = detail(target, this.list) + (missing ? (target.can_prompt ? t(' · 连接时输入',' · Sign in on connect') : t(' · 检查配置',' · Check settings')) : '')
    connect.append(badge(target.icon), el('span', 'name', name, el('bdi', 'hint truncate', text)))
    const more = button(t('主机详情', 'Host details'), Ellipsis, () => {
      const details = el('div', 'pairs',
        pair(t('名称', 'Name'), target.label), pair(t('目标', 'Target'), remote(target)),
        pair(t('分组', 'Group'), target.group || '—'),
        pair(t('登录凭据', 'Credentials'), target.can_prompt ? t('仅本次连接', 'Session only') : missing ? t('不可用', 'Unavailable') : t('已配置', 'Configured')),
        pair(t('主机指纹', 'Fingerprint'), target.fingerprint || t('首次连接时核验', 'Verify on first connection')))
      const revoke = button(t('关闭网页访问', 'Disable web access'), Link2Off, () => {
        revoke.closest('dialog')?.close()
        showDialog(t('关闭网页访问？', 'Disable web access?'),
          el('p', '', target.managed
            ? t('网页会话将断开。可在桌面端重新开启这台主机的网页访问，桌面连接不受影响。', 'Browser sessions will close. Restore web access from the desktop app. Desktop connections are unaffected.')
            : t('网页会话将断开，桌面连接不受影响。', 'Browser sessions will close. Desktop access is unaffected.'),
            el('strong', 'subject', target.label)), t('撤销', 'Revoke'), async () => {
              await request(targetPath(target), 'DELETE')
              this.removed(target)
            }, true)
      }, 'subtle-danger')
      showDialog(t('主机详情', 'Host details'), el('div', '', details, revoke))
    }, 'solo')
    return el('article', missing ? 'host missing' : 'host', connect, more)
  }
}

function enrollmentControls(device: Device, refresh: () => void) {
  const mode = enrollment(device)
  if (mode === 'desktop') return el('p', 'intro', t(
    '请在持有恢复码的可信桌面端核对配对码并批准新设备。网页无法代为发放主密钥。',
    'Compare pairing codes and approve on a trusted desktop with the recovery key. The web console cannot issue a master key.'))
  if (mode === 'legacy') return el('p', 'intro', t(
    '新设备登录后自动同步。升级服务端以管理自动授权。', 'New devices sync on sign-in. Upgrade the server to manage automatic approval.'))
  const automatic = mode === 'automatic'
  const enable = t('开启自动授权', 'Enable automatic approval')
  const disable = t('关闭自动授权', 'Disable automatic approval')
  const control = button(automatic ? disable : enable, null, () => {
    showDialog(automatic ? disable : enable, el('p', '', automatic
      ? t('新设备需在此页逐台批准。已信任的设备继续同步。', 'New devices will need approval here. Trusted devices will continue to sync.')
      : t('登录本账户的新设备将能同步主机和凭据。已撤销的设备仍被阻止。', 'New devices signing into your account can sync hosts and credentials. Revoked devices stay blocked.')),
    t('确认', 'Confirm'), async () => {
      await request('devices/enrollment', 'POST', { auto_enroll: !automatic })
      refresh()
    })
  }, 'muted-btn')
  return el('div', 'enrollment', el('div', '',
    el('h2', '', automatic ? t('登录后自动授权', 'Automatic approval') : t('逐台批准新设备', 'Manual approval')),
    el('p', 'intro', automatic
      ? t('新设备登录后自动同步主机和凭据。请撤销不再使用的设备。', 'New devices sync hosts and credentials on sign-in. Revoke devices you no longer use.')
      : t('登录后 15 分钟内核对配对码并批准。已信任的设备继续同步。', 'Check the pairing code and approve within 15 minutes of sign-in. Trusted devices continue to sync.'))), control)
}

function approval(item: Device, path: string, refresh: () => void) {
  const action = nextStep(item)
  if (!action || action === 'desktop') return
  const signIn = t('请使用 0.3.2 或更高版本的桌面端重新登录。', 'Sign in again with desktop version 0.3.2 or later.')
  if (action === 'sign-in') return el('p', 'hint', signIn)
  if (action === 'expired') return el('p', 'hint', t('申请已过期。', 'Request expired. ') + signIn)
  if (action === 'approved') return el('p', 'hint', t('已批准。请在批准后 15 分钟内用新版桌面端重新登录。', 'Approved. Sign in again on the updated desktop app within 15 minutes of approval.'))
  return button(t('批准同步', 'Approve sync'), ShieldCheck, () => {
    const code = el('input')
    code.required = code.autofocus = true
    code.autocomplete = 'off'
    code.placeholder = t('16 位配对码', '16-digit pairing code')
    code.setAttribute('aria-label', code.placeholder)
    code.pattern = '[0-9a-fA-F]{16}'
    code.maxLength = 16
    showDialog(t('批准设备同步', 'Approve device sync'), el('div', '',
      el('bdi', '', item.name), el('p', 'intro', t(
        '输入该设备「账户与同步」页显示的配对码。批准后 15 分钟内用 0.3.2 或更高版本重新登录，即可同步主机和凭据。',
        'Enter the code shown under Account & sync on this device. To sync hosts and credentials, sign in again with version 0.3.2 or later within 15 minutes of approval.')), code),
    t('批准', 'Approve'), async () => {
      await request(path + '/authorize', 'POST', { pairing_code: code.value })
      refresh()
    })
  }, 'muted-btn')
}

export function devices(container: HTMLElement, items: Device[], refresh: () => void) {
  const labels = { trusted: t('已信任', 'Trusted'), pending: t('待批准', 'Pending'), revoked: t('已撤销', 'Revoked') }
  const list = el('div', 'items')
  container.replaceChildren(heading('devices', refresh))
  if (items.length) container.append(enrollmentControls(items[0], refresh))
  container.append(list)
  for (const item of items) {
    const path = 'devices/' + encodeURIComponent(item.id)
    const action = nextStep(item)
    const state = action === 'approved' || action === 'sign-in' ? t('待重登', 'Sign in again')
      : action === 'expired' ? t('已过期', 'Expired') : labels[item.status]
    const row = el('article', 'device item',
      el('span', 'server', icon(Monitor, 21)),
      el('div', 'name', el('bdi', 'truncate', item.name),
        el('div', 'hint', [item.platform, item.arch, item.version].join(' · '))),
      el('div', 'stamps',
        el('span', '', t('最近活跃 ', 'Last seen ') + date(item.last_active)),
        el('span', '', t('上次同步 ', 'Last sync ') + date(item.last_sync))),
      el('span', 'state ' + item.status, state))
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
    const step = approval(item, path, refresh)
    if (step) row.append(el('div', 'device-step', step))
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
      const problem = ['denied', 'ssh_failed', 'timeout', 'transport_error', 'fingerprint', 'host_key_changed', 'host_key_rejected', 'address_denied', 'unreachable', 'auth_failed', 'missing_identity', 'invalid_key'].includes(item.event)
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
      el('p', 'intro', t('托管账户在「登录设备」管理自动授权和逐台批准。其他账户请在可信桌面端批准。离线恢复码仅在桌面端使用。', 'Manage automatic or manual approval under Devices for managed accounts. Other accounts require a trusted desktop. Only use recovery codes in the desktop app.')),
      notices))
}
