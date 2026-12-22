import { dimensions, inputChunks, parseControl, socketURL, trustFrame, type HostKey, type Login } from './protocol'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { CircleStop, RotateCw, ZoomIn, ZoomOut, ShieldCheck } from 'lucide'
import '@xterm/xterm/css/xterm.css'
import { ApiError, remote, request, targetPath, type Target } from './api'
import { button, el, eventLabel, icon, showDialog, t } from './ui'

type State = 'opening' | 'verifying' | 'live' | 'closed'

export class Session {
  readonly panel = el('section', 'terminal')
  private readonly viewport = el('div', 'viewport')
  private readonly toolbar = el('div', 'term-toolbar')
  private readonly fit = new FitAddon()
  private readonly motion = window.matchMedia('(prefers-reduced-motion: reduce)')
  private readonly term = new Terminal({
    fontFamily: 'ui-monospace, "SFMono-Regular", Menlo, Consolas, monospace',
    fontSize: 15, lineHeight: 1.12, cursorBlink: !this.motion.matches,
    scrollback: 5000, disableStdin: true,
    theme: { background: '#151821', foreground: '#e8edf7', cursor: '#69dcca', selectionBackground: '#44588b' },
    linkHandler: { activate() {} }
  })
  private readonly updateMotion = () => { this.term.options.cursorBlink = !this.motion.matches }
  private readonly observer = new ResizeObserver(() => this.resize())
  private readonly encoder = new TextEncoder()
  private socket?: WebSocket
  private timeout?: number
  private readonly prompt = el('div', 'host-verification')
  private pending?: HostKey | Login
  private trusted = false
  private status: State = 'opening'
  private reason = ''
  private queued = 0
  private disposed = false

  constructor(readonly target: Target, private readonly changed: () => void,
    private readonly close: () => void, private readonly retry: (refresh: boolean) => void,
    private readonly refreshTargets: () => void) {
    this.motion.addEventListener('change', this.updateMotion)
    this.prompt.hidden = true
    this.prompt.role = 'region'
    this.prompt.onkeydown = event => {
      if (event.key === 'Escape') this.finish('host_key_rejected')
    }
    this.panel.append(this.toolbar, this.prompt, this.viewport)
    this.term.loadAddon(this.fit)
    this.term.parser.registerOscHandler(52, () => true)
    this.term.parser.registerOscHandler(8, () => true)
    this.term.attachCustomKeyEventHandler(event => {
      // Keep Ctrl+C for SIGINT and leave IME processing to xterm.
      if (event.isComposing || !event.ctrlKey || !event.shiftKey || event.altKey || event.metaKey) return true
      if (event.code === 'KeyV') return false
      if (event.code === 'KeyC' && this.term.hasSelection() && navigator.clipboard) {
        event.preventDefault()
        if (event.type === 'keydown') {
          void navigator.clipboard.writeText(this.term.getSelection()).catch(() => {
            if (!this.disposed) showDialog(t('无法复制', 'Copy unavailable'),
              el('p', '', t('请检查本站的剪贴板权限。', 'Check clipboard permissions for this site.')))
          })
        }
        return false
      }
      return true
    })
    this.term.onData(text => this.send(this.encoder.encode(text)))
    this.term.onBinary(text => this.send(Uint8Array.from(text, c => c.charCodeAt(0))))
    this.term.onResize(() => {
      if (this.live && this.socket?.readyState === WebSocket.OPEN)
        this.socket.send(JSON.stringify({ type: 'resize', ...this.size() }))
    })
    this.viewport.addEventListener('paste', event => {
      const text = event.clipboardData?.getData('text/plain')
      if (!text || !this.live || !/[\x00-\x1f\x7f]/.test(text)) return
      event.preventDefault()
      event.stopImmediatePropagation()
      showDialog(t('粘贴到远程终端？', 'Paste into terminal?'),
        el('p', '', t('剪贴板包含换行或控制字符。粘贴可能执行命令。', 'Line breaks or control characters can execute commands.')),
        t('粘贴', 'Paste'), async () => { if (!this.disposed && this.live) this.term.paste(text) }, true)
    }, true)
    this.render()
  }

  get live() { return this.status === 'live' }
  get state() { return this.status }

  private size() { return { cols: this.term.cols, rows: this.term.rows } }

  private resize() {
    if (this.disposed || this.viewport.clientWidth < 40 || !this.viewport.clientHeight) return
    const size = this.fit.proposeDimensions()
    if (size) {
      const { cols, rows } = dimensions(size.cols, size.rows)
      this.term.resize(cols, rows)
    }
  }

  show(active: boolean) {
    this.panel.hidden = !active
    if (active) {
      this.resize()
      if (this.pending) this.prompt.querySelector<HTMLElement>('input:not([readonly]), button')?.focus()
      else this.term.focus()
    } else {
      this.term.blur()
    }
  }

  private send(data: Uint8Array) {
    const socket = this.socket
    if (!this.live || socket?.readyState !== WebSocket.OPEN) return
    if (socket.bufferedAmount + data.length > 1024 * 1024) {
      this.finish('transport_error')
      return
    }
    for (const chunk of inputChunks(data)) socket.send(chunk)
  }

  private armTimeout(ms: number) {
    clearTimeout(this.timeout)
    this.timeout = window.setTimeout(() => this.finish('timeout'), ms)
  }

  private challenge(key: HostKey | Login) {
    if (this.status !== 'opening') return this.finish('transport_error')
    this.status = 'verifying'
    this.pending = key
    this.term.blur()
    // The gateway allows 60 seconds per hop, independently of SSH setup time.
    this.armTimeout(key.type === 'login' ? 95000 : 65000)
    this.render()
    this.changed()
    if (!this.panel.hidden) this.prompt.querySelector<HTMLElement>('input:not([readonly]), button')?.focus()
  }

  private renderLogin(request: Login) {
    const name = el('input')
    name.value = request.username
    name.readOnly = !!request.username
    name.required = true
    name.maxLength = 128
    name.autocomplete = 'off'
    const password = el('input')
    password.type = 'password'
    password.autocomplete = 'off'
    password.required = true
    const title = t('登录 SSH 主机', 'Sign in to SSH host')
    this.prompt.setAttribute('aria-label', title)
    const endpoint = (request.host.includes(':') ? '[' + request.host + ']' : request.host) + ':' + request.port
    const form = el('form', 'verify-card',
      el('h2', '', title), el('bdi', 'verify-endpoint', endpoint),
      el('p', 'intro', t('仅用于本次连接，不保存到账号。', 'Used for this connection only. Not saved to your account.')),
      el('label', 'hint', t('用户名', 'Username'), name))
    if (request.passwordNeeded) form.append(el('label', 'hint', t('密码', 'Password'), password))
    const cancel = button(t('取消', 'Cancel'), null, () => this.finish('closed'), 'muted-btn')
    const submit = el('button', 'primary', t('连接', 'Connect'))
    submit.type = 'submit'
    form.append(el('div', 'actions', cancel, submit))
    form.onsubmit = event => {
      event.preventDefault()
      if (this.disposed || this.pending !== request || this.status !== 'verifying') return
      if (this.socket?.readyState !== WebSocket.OPEN) return this.finish('transport_error')
      if (!name.value.trim()) return name.focus()
      this.socket.send(JSON.stringify({ type: 'login', username: name.value.trim(), password: password.value }))
      password.value = ''
      this.pending = undefined
      this.status = 'opening'
      this.armTimeout(45000)
      this.render()
      this.changed()
    }
    this.prompt.replaceChildren(form)
  }

  private renderChallenge(key: HostKey) {
    const decline = button(t('取消连接', 'Cancel connection'), null, () => this.finish('host_key_rejected'), 'muted-btn')
    const trust = button(t('信任并继续', 'Trust and continue'), null, () => {
      if (this.disposed || this.pending !== key || this.status !== 'verifying') return
      if (this.socket?.readyState !== WebSocket.OPEN) return this.finish('transport_error')
      this.socket.send(trustFrame(key))
      this.trusted = true
      this.pending = undefined
      this.status = 'opening'
      this.armTimeout(45000)
      this.render()
      this.changed()
    }, 'primary')
    const endpoint = (key.host.includes(':') ? '[' + key.host + ']' : key.host) + ':' + key.port
    const title = t('核验 SSH 主机指纹', 'Verify SSH host key')
    this.prompt.setAttribute('aria-label', title)
    this.prompt.replaceChildren(el('article', 'verify-card',
      el('div', 'identity', icon(ShieldCheck, 24), el('h2', '', title)),
      el('p', 'intro', t('首次连接此主机，请通过可信渠道核对以下指纹。如果无法确认，请取消连接。', 'Verify this fingerprint with a trusted source before connecting for the first time. Cancel if you are unsure.')),
      el('span', 'hint', t('本次连接节点', 'Current SSH hop')), el('bdi', 'verify-endpoint', endpoint),
      el('span', 'hint', t('主机指纹', 'Host key fingerprint')), el('code', 'verify-print', key.fingerprint),
      el('div', 'actions', decline, trust)))
  }

  private finish(reason: string) {
    if (this.disposed || this.status === 'closed') return
    this.pending = undefined
    if (this.trusted) this.refreshTargets()
    this.status = 'closed'
    this.reason = reason
    clearTimeout(this.timeout)
    this.socket?.close()
    this.term.options.disableStdin = true
    if (['expired', 'revoked', 'denied'].includes(reason)) this.term.reset()
    this.render()
    this.changed()
  }

  render() {
    this.prompt.hidden = !this.pending
    if (this.pending?.type === 'login') this.renderLogin(this.pending)
    else if (this.pending) this.renderChallenge(this.pending)
    else this.prompt.replaceChildren()
    const label = this.live ? eventLabel('opened') : this.pending ? eventLabel('verifying')
      : this.status === 'opening' ? eventLabel('connecting') : eventLabel(this.reason)
    const details = el('span', 'endpoint truncate', remote(this.target))
    details.title = remote(this.target)
    const zoom = (delta: number) => {
      this.term.options.fontSize = Math.min(26, Math.max(10, (this.term.options.fontSize ?? 15) + delta))
      this.resize()
      this.term.focus()
    }
    this.toolbar.replaceChildren(
      el('span', 'state ' + this.status, label), details,
      button(t('缩小', 'Zoom out'), ZoomOut, () => zoom(-1), 'solo'),
      button(t('放大', 'Zoom in'), ZoomIn, () => zoom(1), 'solo'),
      this.status === 'closed'
        ? button(this.reason === 'target_changed' ? t('刷新主机', 'Refresh hosts') : t('重新连接', 'Reconnect'),
          RotateCw, () => this.retry(this.reason === 'target_changed'), 'muted-btn')
        : button(t('断开', 'Disconnect'), CircleStop, this.close, 'subtle-danger')
    )
  }

  async start() {
    this.term.open(this.viewport)
    this.observer.observe(this.viewport)
    this.show(true)
    this.armTimeout(45000)
    try {
      if (!this.target.version) return this.finish('target_changed')
      const ticket = await request<{ ticket: string }>(targetPath(this.target) + '/tickets', 'POST', { version: this.target.version })
      if (this.disposed || this.status !== 'opening') return
      const socket = new WebSocket(socketURL(location.origin))
      this.socket = socket
      socket.binaryType = 'arraybuffer'
      socket.onopen = () => {
        if (!this.disposed && socket.readyState === WebSocket.OPEN)
          socket.send(JSON.stringify({ ticket: ticket.ticket, ...this.size() }))
      }
      socket.onmessage = e => {
        if (this.disposed || this.status === 'closed') return
        if (e.data instanceof ArrayBuffer) {
          if (!this.live) return this.finish('transport_error')
          const bytes = new Uint8Array(e.data)
          this.queued += bytes.length
          if (this.queued > 8 * 1024 * 1024) return this.finish('transport_error')
          this.term.write(bytes, () => { this.queued -= bytes.length })
          return
        }
        try {
          const frame = parseControl(e.data)
          if (frame.type === 'hostKey' || frame.type === 'login') {
            this.challenge(frame)
          } else if (frame.type === 'ready') {
            if (this.status !== 'opening') return this.finish('transport_error')
            clearTimeout(this.timeout)
            this.status = 'live'
            this.term.options.disableStdin = false
            socket.send(JSON.stringify({ type: 'resize', ...this.size() }))
            this.render()
            this.changed()
            if (!this.panel.hidden) this.term.focus()
            if (this.trusted) { this.trusted = false; this.refreshTargets() }
          } else if (frame.type === 'exit' || frame.type === 'error') {
            this.finish(frame.reason || 'closed')
          } else this.finish('transport_error')
        } catch { this.finish('transport_error') }
      }
      socket.onclose = e => this.finish(e.wasClean ? 'closed' : 'transport_error')
      socket.onerror = () => this.finish('transport_error')
    } catch (error) {
      const status = error instanceof ApiError ? error.status : 0
      this.finish(status === 409 ? 'target_changed' : status === 429 ? 'busy'
        : status === 403 ? 'denied' : status === 401 ? 'expired' : 'unavailable')
    }
  }

  dispose() {
    this.disposed = true
    clearTimeout(this.timeout)
    this.motion.removeEventListener('change', this.updateMotion)
    this.observer.disconnect()
    this.socket?.close()
    this.prompt.replaceChildren()
    this.term.dispose()
    this.panel.remove()
  }
}
