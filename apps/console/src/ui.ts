import { createElement } from 'lucide'

const language = () => {
  try { return localStorage.getItem('termferry.locale') } catch { return null }
}

export let locale = language() || (navigator.language.startsWith('zh') ? 'zh-CN' : 'en')
document.documentElement.lang = locale
export function toggleLanguage() {
  locale = locale === 'en' ? 'zh-CN' : 'en'
  document.documentElement.lang = locale
  try { localStorage.setItem('termferry.locale', locale) } catch { /* private browsing */ }
}

export const t = (zh: string, en: string) => locale === 'en' ? en : zh
export type Icon = Parameters<typeof createElement>[0]
export function icon(node: Icon, size = 18) {
  return createElement(node, { width: size, height: size, 'aria-hidden': 'true', 'stroke-width': 1.8 })
}

// Text from hosts, devices and the audit stream must never become markup.
export function el<K extends keyof HTMLElementTagNameMap>(
  tag: K, cls = '', ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag)
  element.className = cls
  element.append(...children)
  return element
}

export function button(label: string, node: Icon | null, onClick: () => void, cls = '') {
  const b = el('button', cls)
  b.type = 'button'
  if (node) b.append(icon(node))
  if (cls.split(' ').includes('solo')) {
    b.title = label
    b.setAttribute('aria-label', label)
  } else {
    b.append(label)
  }
  b.onclick = onClick
  return b
}

export function wordmark() {
  const mark = el('img')
  mark.src = '/mark.svg'
  mark.alt = ''
  mark.width = mark.height = 31
  return el('div', 'wordmark', mark, 'TermFerry')
}

export function date(epoch: number | null) {
  if (!epoch) return '—'
  return new Date(epoch * 1000).toLocaleString(locale, { dateStyle: 'medium', timeStyle: 'short' })
}

export function eventLabel(code: string) {
  const names: Record<string, string> = {
    published: t('主机已同步', 'Host synced'), revoked: t('已关闭网页访问', 'Web access disabled'),
    issued: t('已签发连接票据', 'Ticket issued'), connecting: t('正在连接', 'Connecting'),
    opened: t('已连接', 'Connected'), expired: t('登录或授权已过期', 'Session expired'),
    denied: t('网关拒绝访问', 'Gateway denied access'), closed: t('已断开', 'Disconnected'),
    ssh_failed: t('SSH 连接失败', 'SSH connection failed'), idle: t('空闲超时', 'Idle timeout'),
    timeout: t('连接超时', 'Connection timed out'), transport_error: t('网络中断', 'Network disconnected'),
    fingerprint: t('主机指纹不匹配', 'Host fingerprint mismatch'),
    target_changed: t('主机已更新，请刷新', 'Host changed. Refresh to review.'),
    verifying: t('等待核验指纹', 'Verify host key'),
    missing_identity: t('缺少可用的登录凭据', 'Missing credentials'),
    host_key_changed: t('主机指纹已变更，连接已阻止', 'Host key changed. Connection blocked.'),
    host_key_rejected: t('未信任主机指纹', 'Host key not accepted'),
    address_denied: t('网关不允许访问该地址', 'Address blocked by gateway'),
    unreachable: t('主机不可达', 'Host unreachable'),
    auth_failed: t('SSH 身份验证失败', 'SSH authentication failed'),
    invalid_key: t('无法读取登录密钥', 'Invalid login key'),
    busy: t('会话过多，请稍后再试', 'Session limit reached'),
    unavailable: t('网关暂时不可用', 'Gateway unavailable'),
  }
  return Object.hasOwn(names, code) ? names[code] : t('未知事件', 'Unknown event')
}

export function showDialog(title: string, body: Node, confirm?: string, run?: () => Promise<void>, dangerous = false) {
  const dialog = el('dialog')
  const cancel = button(t('取消', 'Cancel'), null, () => dialog.close(), 'muted-btn')
  cancel.autofocus = dangerous
  const actions = el('div', 'actions')
  const error = el('div', 'error')
  error.role = 'alert'
  if (run && confirm) {
    const submit = button(confirm, null, () => {}, dangerous ? 'danger' : 'primary')
    submit.type = 'submit'
    actions.append(cancel, submit)
    dialog.onsubmit = async e => {
      e.preventDefault()
      submit.disabled = cancel.disabled = true
      dialog.oncancel = e => e.preventDefault()
      try {
        await run()
        dialog.close()
      } catch (err) {
        error.textContent = err instanceof Error ? err.message : t('操作失败', 'Action failed')
      } finally {
        submit.disabled = cancel.disabled = false
        dialog.oncancel = null
      }
    }
  } else {
    actions.append(button(t('关闭', 'Close'), null, () => dialog.close(), 'muted-btn'))
  }
  dialog.append(el('form', '', el('h2', '', title), body, error, actions))
  dialog.setAttribute('aria-label', title)
  dialog.onclose = () => dialog.remove()
  document.body.append(dialog)
  dialog.showModal()
}
