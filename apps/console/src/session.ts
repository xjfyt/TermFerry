import { dimensions, inputChunks, parseControl, socketURL } from './protocol'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { CircleStop, RotateCw, ZoomIn, ZoomOut } from 'lucide'
import '@xterm/xterm/css/xterm.css'
import { ApiError, remote, request, targetPath, type Target } from './api'
import { button, el, eventLabel, showDialog, t } from './ui'

type State = 'opening' | 'live' | 'closed'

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
  private status: State = 'opening'
  private reason = ''
  private queued = 0
  private disposed = false

  constructor(readonly target: Target, private readonly changed: () => void,
    private readonly close: () => void, private readonly retry: (refresh: boolean) => void) {
    this.motion.addEventListener('change', this.updateMotion)
    this.panel.append(this.toolbar, this.viewport)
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
      this.term.focus()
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

  private finish(reason: string) {
    if (this.disposed || this.status === 'closed') return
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
    const label = this.live ? eventLabel('opened') : this.status === 'opening' ? eventLabel('connecting') : eventLabel(this.reason)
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
    this.timeout = window.setTimeout(() => this.finish('timeout'), 30000)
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
          const bytes = new Uint8Array(e.data)
          this.queued += bytes.length
          if (this.queued > 8 * 1024 * 1024) return this.finish('transport_error')
          this.term.write(bytes, () => { this.queued -= bytes.length })
          return
        }
        try {
          const frame = parseControl(e.data)
          if (frame.type === 'ready') {
            clearTimeout(this.timeout)
            this.status = 'live'
            this.term.options.disableStdin = false
            socket.send(JSON.stringify({ type: 'resize', ...this.size() }))
            this.render()
            this.changed()
            if (!this.panel.hidden) this.term.focus()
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
    this.term.dispose()
    this.panel.remove()
  }
}
