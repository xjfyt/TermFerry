import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { SearchAddon } from '@xterm/addon-search'
import {
  ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ClipboardPaste, Copy, CornerDownLeft,
  Delete, Keyboard, X, createElement
} from 'lucide'
import { cursorKey, functionKeys, isShortcutKey, modifiedKey, needsPasteConfirmation } from './terminal-keys'
import '@xterm/xterm/css/xterm.css'
import './terminal.css'

function div(className: string) {
  const node = document.createElement('div')
  node.className = className
  return node
}

function button(label: string, action: () => void, icon?: Parameters<typeof createElement>[0]) {
  const key = document.createElement('button')
  key.type = 'button'
  key.onclick = action
  if (icon) {
    key.setAttribute('aria-label', label)
    key.title = label
    key.append(createElement(icon, { width: 18, height: 18, 'stroke-width': 1.9, 'aria-hidden': 'true' }))
  } else key.textContent = label
  return key
}

function findShortcut(event: KeyboardEvent) {
  return !event.isComposing && !event.altKey && event.code === 'KeyF' &&
    ((event.ctrlKey && event.shiftKey && !event.metaKey) || (event.metaKey && !event.ctrlKey && !event.shiftKey))
}

export class MobileTerminal {
  private readonly root = div('tf-terminal')
  private readonly view = div('tf-term-view')
  private readonly term: Terminal
  private readonly fit = new FitAddon()
  private readonly observer = new ResizeObserver(() => this.queueFit())
  private readonly encoder = new TextEncoder()
  private readonly pending = new Set<() => void>()
  private readonly ctrl = button('Ctrl', () => this.toggle(this.ctrl))
  private readonly alt = button('Alt', () => this.toggle(this.alt))
  private zh: boolean
  private fontSize: number
  private dialog?: HTMLDialogElement
  private search?: { input: HTMLInputElement; dispose: () => void }
  private active = true
  private disposed = false
  private frame = 0

  constructor(mount: HTMLElement, send: (bytes: Uint8Array) => void,
    resized: (cols: number, rows: number) => void, zh: boolean, fontSize: number) {
    this.zh = zh
    this.fontSize = fontSize
    const font = '"Source Code Pro", monospace'
    const loaded = document.fonts.check(fontSize + 'px "Source Code Pro"')
    this.term = new Terminal({
      fontFamily: loaded ? font : 'monospace', fontSize, lineHeight: 1.08,
      scrollback: 3000, cursorBlink: true, cursorInactiveStyle: 'outline',
      allowProposedApi: true, // SearchAddon uses xterm's decoration API.
      theme: {
        background: '#0b1120', foreground: '#e6edf7', cursor: '#6be2c1', cursorAccent: '#0b1120',
        selectionBackground: '#426285', blue: '#7caaff', green: '#6be2ac', red: '#ff8e96',
        yellow: '#f6cf86', magenta: '#cca4ff', cyan: '#6cdfea'
      },
      linkHandler: { activate() {} }
    })
    this.term.parser.registerOscHandler(52, () => true)
    this.term.parser.registerOscHandler(8, () => true)
    this.term.loadAddon(this.fit)
    this.root.append(this.view)
    mount.append(this.root)
    this.term.open(this.view)
    this.root.append(this.keyBar())
    this.bindInput()
    this.term.onData(data => {
      if (this.disposed) return
      if (this.active && (this.pressed(this.ctrl) || this.pressed(this.alt))) {
        // Ignore automatic replies, e.g. cursor position reports, while waiting for a key.
        if (isShortcutKey(data)) {
          data = modifiedKey(data, this.pressed(this.ctrl), this.pressed(this.alt))
          this.resetModifiers()
        }
      }
      send(this.encoder.encode(data))
    })
    this.term.onBinary(data => send(Uint8Array.from(data, c => c.charCodeAt(0))))
    this.resize()
    this.term.onResize(({ cols, rows }) => resized(cols, rows))
    this.observer.observe(this.view)
    if (!loaded) void document.fonts.load(fontSize + 'px "Source Code Pro"').then(() => {
      if (this.disposed) return
      this.term.options.fontFamily = font
      this.queueFit()
    }).catch(() => {}) // The fallback font is usable even if the bundled font fails to load.
  }

  private t(zh: string, en: string) { return this.zh ? zh : en }
  private pressed(key: HTMLButtonElement) { return key.getAttribute('aria-pressed') === 'true' }
  private toggle(key: HTMLButtonElement) { key.setAttribute('aria-pressed', String(!this.pressed(key))) }
  private resetModifiers() {
    this.ctrl.setAttribute('aria-pressed', 'false')
    this.alt.setAttribute('aria-pressed', 'false')
  }

  private keyBar() {
    const bar = div('tf-term-tools')
    bar.role = 'group'
    bar.setAttribute('aria-label', this.t('终端按键', 'Terminal keys'))
    // Keep the text input focused when a finger or mouse presses a shortcut.
    bar.onmousedown = e => e.preventDefault()
    const keyboard = button(this.t('切换键盘', 'Toggle keyboard'), () => {
      if (document.activeElement === this.term.textarea) this.term.blur()
      else this.focus()
    }, Keyboard)
    const input = this.term.textarea!
    input.setAttribute('aria-label', this.t('终端输入', 'Terminal input'))
    input.onfocus = () => {
      this.closeSearch()
      keyboard.setAttribute('aria-pressed', 'true')
    }
    input.onblur = () => keyboard.setAttribute('aria-pressed', 'false')
    keyboard.setAttribute('aria-pressed', 'false')
    const row = div('tf-term-keys')
    this.resetModifiers()
    const key = (name: string, data: string, icon?: Parameters<typeof createElement>[0]) =>
      button(name, () => this.term.input(data), icon)
    const cursor = (name: string, final: Parameters<typeof cursorKey>[0], icon?: Parameters<typeof createElement>[0]) =>
      button(name, () => this.term.input(cursorKey(final, this.term.modes.applicationCursorKeysMode)), icon)
    row.append(key('Esc', '\x1b'), key('Tab', '\t'), this.ctrl, this.alt,
      cursor(this.t('左', 'Left'), 'D', ArrowLeft), cursor(this.t('下', 'Down'), 'B', ArrowDown),
      cursor(this.t('上', 'Up'), 'A', ArrowUp), cursor(this.t('右', 'Right'), 'C', ArrowRight),
      key(this.t('退格', 'Backspace'), '\x7f', Delete), key(this.t('回车', 'Enter'), '\r', CornerDownLeft),
      button(this.t('粘贴', 'Paste'), () => this.clipboard('paste'), ClipboardPaste),
      button(this.t('复制屏幕文本', 'Copy screen text'), () => this.clipboard('copy'), Copy),
      cursor('Home', 'H'), cursor('End', 'F'), key('PgUp', '\x1b[5~'), key('PgDn', '\x1b[6~'),
      key('Del', '\x1b[3~'), key('Ctrl+C', '\x03'), key('Ctrl+D', '\x04'),
      ...['/', '-', '|', '~', '_'].map(text => key(text, text)),
      ...functionKeys.map((data, i) => key('F' + (i + 1), data)))
    bar.append(keyboard, row)
    return bar
  }

  private bindInput() {
    const input = this.term.textarea!
    input.autocomplete = 'off'
    // Chromium can move the hidden caret to the beginning after a screen refresh.
    // xterm takes a substring from the previous length when composition ends.
    input.addEventListener('compositionstart', () => {
      const end = input.value.length
      if (input.selectionStart === input.selectionEnd && input.selectionEnd !== end)
        input.setSelectionRange(end, end)
    }, true)
    this.term.attachCustomKeyEventHandler(event => {
      if (findShortcut(event)) {
        event.preventDefault()
        if (event.type === 'keydown') this.openSearch()
        return false
      }
      if (event.isComposing || !event.ctrlKey || !event.shiftKey || event.altKey || event.metaKey) return true
      if (event.code === 'KeyV') return false
      if (event.code !== 'KeyC' || !this.term.hasSelection()) return true
      event.preventDefault()
      if (event.type === 'keydown' && !document.execCommand('copy')) this.clipboard('copy')
      return false
    })
    this.view.addEventListener('paste', event => {
      event.preventDefault()
      event.stopImmediatePropagation()
      const text = event.clipboardData?.getData('text/plain')
      if (!text || !this.active) return
      this.resetModifiers()
      if (needsPasteConfirmation(text)) this.clipboard('paste', text)
      else this.term.paste(text)
    }, true)
    // Some software keyboards send editable-text actions without a real keydown.
    input.addEventListener('beforeinput', event => {
      if (event.isComposing || !event.cancelable || !this.active) return
      const action = event.inputType
      if (action === 'deleteContentBackward' || action === 'deleteContentForward'
          || action === 'insertLineBreak' || action === 'insertParagraph') {
        event.preventDefault()
        this.term.input(action === 'deleteContentBackward' ? '\x7f' : action === 'deleteContentForward' ? '\x1b[3~' : '\r')
      } else if (event.data && needsPasteConfirmation(event.data)) {
        event.preventDefault()
        this.clipboard('paste', event.data)
      }
    })
    // xterm's scrollback is a virtual grid. Scroll by cell height without focusing on swipes.
    let startY: number | undefined
    let startX = 0, moved = false
    this.view.addEventListener('touchstart', event => {
      const point = event.touches[0]
      startY = event.touches.length === 1 ? point.clientY : undefined
      startX = point.clientX
      moved = false
    }, { passive: true })
    this.view.addEventListener('touchmove', event => {
      if (startY === undefined) return
      const point = event.touches[0]
      if (Math.abs(point.clientY - startY) > 6 || Math.abs(point.clientX - startX) > 6) moved = true
      if (!moved) return
      const height = this.view.querySelector('.xterm-screen')?.clientHeight || this.view.clientHeight
      const cell = Math.max(1, height / this.term.rows)
      const lines = Math.trunc((startY - point.clientY) / cell)
      if (lines) {
        this.term.scrollLines(lines)
        startY -= lines * cell
      }
    }, { passive: true })
    this.view.addEventListener('touchend', event => {
      if (startY === undefined) return
      if (event.cancelable) event.preventDefault()
      if (!moved) this.focus()
      startY = undefined
    }, { passive: false })
    this.view.addEventListener('touchcancel', () => { startY = undefined })
  }

  // A real textarea supports the system copy/paste menu in local WebViews without
  // requiring clipboard permissions. Nothing leaves this dialog until explicitly sent.
  private clipboard(mode: 'paste' | 'copy', text = '') {
    if (!this.active || this.dialog) return
    this.resetModifiers()
    const copy = mode === 'copy'
    const dialog = this.dialog = document.createElement('dialog')
    dialog.className = 'tf-term-dialog'
    const title = document.createElement('strong')
    title.textContent = copy ? this.t('复制终端文本', 'Copy terminal text') : this.t('粘贴到终端', 'Paste into terminal')
    dialog.setAttribute('aria-label', title.textContent)
    const field = document.createElement('textarea')
    field.readOnly = copy
    field.autocomplete = 'off'
    field.autocapitalize = 'off'
    field.spellcheck = false
    field.setAttribute('aria-label', title.textContent)
    field.placeholder = this.t('长按以粘贴文本', 'Touch and hold to paste')
    field.value = copy ? this.term.getSelection() || this.screenText() : text
    const note = document.createElement('p')
    const actions = div('tf-term-actions')
    const cancel = button(copy ? this.t('关闭', 'Close') : this.t('取消', 'Cancel'), () => dialog.close())
    cancel.autofocus = true
    actions.append(cancel)
    if (copy) note.textContent = this.t('长按选择并复制文本。', 'Touch and hold to select and copy.')
    else {
      const send = button(this.t('粘贴', 'Paste'), () => {
        if (this.active && this.dialog === dialog) this.term.paste(field.value)
        dialog.close()
      })
      field.oninput = () => {
        send.disabled = !field.value
        note.textContent = needsPasteConfirmation(field.value)
          ? this.t('包含换行或控制字符，可能直接执行命令。', 'Line breaks or control characters may execute commands.')
          : ''
      }
      field.dispatchEvent(new Event('input'))
      actions.append(send)
    }
    dialog.onclose = () => {
      field.value = ''
      dialog.remove()
      if (this.dialog === dialog) this.dialog = undefined
    }
    dialog.append(title, field, note, actions)
    this.root.append(dialog)
    dialog.showModal()
  }

  private screenText() {
    const buffer = this.term.buffer.active
    let text = ''
    for (let i = 0; i < this.term.rows; i++) {
      const line = buffer.getLine(buffer.viewportY + i)
      if (i && !line?.isWrapped) text += '\n'
      text += line?.translateToString(true) || ''
    }
    return text.trimEnd()
  }

  // Only rendered text survives a retry, in a separate read-only view. Never
  // replay bytes, control sequences, parser modes or input into the new PTY.
  history(previous: string) {
    const limit = 128 * 1024
    const buffer = this.term.buffer.active
    const lines: string[] = []
    let length = 0
    for (let i = buffer.length - 1; i >= 0 && length < limit; i--) {
      const line = buffer.getLine(i)
      if (!line) continue
      const value = line.translateToString(true)
      if (!length && !value) continue
      const text = (i && !line.isWrapped ? '\n' : '') + value
      length += text.length
      lines.push(text)
    }
    if (!lines.length) return previous
    const text = (previous ? previous + '\n\n────────\n\n' : '') + lines.reverse().join('')
    if (text.length <= limit) return text
    return '…' + text.slice(1 - limit).replace(/^[\uDC00-\uDFFF]/, '')
  }

  private queueFit() {
    if (this.frame || !this.active || this.disposed) return
    this.frame = requestAnimationFrame(() => {
      this.frame = 0
      this.resize()
    })
  }

  private resize() {
    if (!this.active || this.disposed || this.view.clientWidth < 40 || this.view.clientHeight < 16) return
    // A hidden WebKit tab cannot measure the new cell size in the DOM.
    if (this.term.options.fontSize !== this.fontSize) this.term.options.fontSize = this.fontSize
    const size = this.fit.proposeDimensions()
    if (size && Number.isFinite(size.cols) && Number.isFinite(size.rows)) {
      this.term.resize(Math.min(500, Math.max(2, size.cols)), Math.min(300, Math.max(1, size.rows)))
    }
  }

  fitNow() { this.resize() }

  // Keep the search field outside the xterm subtree so paste, IME and Enter
  // never reach the remote shell. Only attach the addon while searching.
  openSearch() {
    if (!this.active || this.disposed || this.dialog) return
    if (this.search) {
      this.search.input.focus()
      this.search.input.select()
      return
    }
    this.resetModifiers()
    this.term.blur()
    const limit = 300
    const addon = new SearchAddon({ highlightLimit: limit })
    this.term.loadAddon(addon)
    const options = { decorations: {
      matchBackground: '#604729', matchOverviewRuler: '#f6cf86',
      activeMatchBackground: '#246555', activeMatchBorder: '#6be2c1', activeMatchColorOverviewRuler: '#6be2c1'
    } }
    const bar = div('tf-term-find')
    bar.role = 'search'
    const input = document.createElement('input')
    input.type = 'search'
    input.placeholder = this.t('查找输出', 'Find output')
    input.setAttribute('aria-label', input.placeholder)
    input.autocomplete = 'off'
    input.autocapitalize = 'off'
    input.setAttribute('autocorrect', 'off')
    input.spellcheck = false
    input.enterKeyHint = 'search'
    const count = document.createElement('output')
    count.setAttribute('aria-live', 'polite')
    let timer: number | undefined
    const find = (back = false) => {
      clearTimeout(timer)
      if (back) addon.findPrevious(input.value, options)
      else addon.findNext(input.value, options)
    }
    const previous = button(this.t('上一个', 'Previous match'), () => find(true), ArrowUp)
    const next = button(this.t('下一个', 'Next match'), () => find(), ArrowDown)
    const close = button(this.t('关闭查找', 'Close search'), () => this.closeSearch(), X)
    for (const key of [previous, next, close]) key.onmousedown = e => e.preventDefault()
    previous.disabled = next.disabled = true
    addon.onDidChangeResults(({ resultIndex, resultCount }) => {
      previous.disabled = next.disabled = !resultCount
      count.textContent = !input.value ? '' : !resultCount ? this.t('无匹配', 'No match')
        : resultCount >= limit ? limit + '+' : resultIndex < 0 ? String(resultCount)
        : (resultIndex + 1) + '/' + resultCount
    })
    const update = () => {
      clearTimeout(timer)
      this.term.clearSelection()
      if (input.value) timer = window.setTimeout(find, 75)
      else find()
    }
    input.addEventListener('input', event => {
      if (!(event instanceof InputEvent && event.isComposing)) update()
    })
    input.addEventListener('compositionend', update)
    bar.onkeydown = event => {
      if (event.isComposing || event.keyCode === 229) return
      if (event.key === 'Escape') {
        event.preventDefault()
        this.closeSearch()
        if (!this.term.options.disableStdin) this.focus()
      } else if (findShortcut(event)) {
        event.preventDefault()
        this.openSearch()
      } else if (event.key === 'F3' || (event.key === 'Enter' && event.target === input)) {
        event.preventDefault()
        find(event.shiftKey)
      }
    }
    this.search = { input, dispose: () => {
      clearTimeout(timer)
      addon.dispose()
      this.term.clearSelection()
      bar.remove()
      this.root.classList.remove('searching')
    } }
    bar.append(input, count, previous, next, close)
    this.root.classList.add('searching')
    this.root.prepend(bar)
    input.focus()
  }

  closeSearch(): boolean {
    if (!this.search) return false
    const search = this.search
    this.search = undefined
    search.dispose()
    return true
  }

  insertSnippet(text: string) {
    if (!this.active || this.disposed || this.dialog || this.term.options.disableStdin ||
        !text || needsPasteConfirmation(text)) return
    this.closeSearch()
    this.resetModifiers()
    this.term.paste(text)
    this.focus()
  }

  readOnly() {
    this.closeSearch()
    this.term.options.disableStdin = true
    this.term.textarea!.readOnly = true
    this.term.blur()
    this.dialog?.close()
  }

  size() { return { cols: this.term.cols, rows: this.term.rows } }

  write(bytes: Uint8Array): Promise<void> {
    if (this.disposed) return Promise.resolve()
    return new Promise(resolve => {
      this.pending.add(resolve)
      this.term.write(bytes, () => {
        this.pending.delete(resolve)
        resolve()
      })
    })
  }

  setActive(active: boolean) {
    if (this.disposed) return
    this.active = active
    if (active) {
      const lang = document.documentElement.lang
      if (lang && this.zh !== lang.startsWith('zh')) {
        this.zh = lang.startsWith('zh')
        this.root.querySelector('.tf-term-tools')?.replaceWith(this.keyBar())
      }
      this.queueFit()
    } else {
      this.closeSearch()
      this.dialog?.close()
      this.resetModifiers()
      this.term.blur()
    }
  }

  setFontSize(px: number) {
    if (this.disposed) return
    this.fontSize = px
    this.queueFit()
  }

  focus() {
    if (this.active && !this.disposed && !this.dialog && !this.term.options.disableStdin) this.term.focus()
  }

  dispose() {
    if (this.disposed) return
    this.setActive(false)
    this.disposed = true
    cancelAnimationFrame(this.frame)
    this.observer.disconnect()
    this.term.dispose()
    this.root.remove()
    for (const resolve of this.pending) resolve()
    this.pending.clear()
  }
}
