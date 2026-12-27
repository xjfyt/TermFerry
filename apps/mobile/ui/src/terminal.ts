import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { SearchAddon } from '@xterm/addon-search'
import {
  ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ChevronsDown, ClipboardPaste, Copy, CornerDownLeft,
  Delete, Keyboard, KeyboardOff, X, createElement
} from 'lucide'
import { cursorKey, functionKeys, isShortcutKey, modifiedKey, needsPasteConfirmation } from './terminal-keys'
import {
  getTerminalOptions, lightTerminal, subscribeTerminalOptions, terminalPrefs, type DesktopTheme,
} from './terminal-options'
import { repeatArrow, touchGrid, visibleText } from './terminal-touch'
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
  private readonly latest = button('', () => this.term.scrollToBottom(), ChevronsDown)
  private readonly zoomLabel = div('tf-term-zoom')
  private zoomTimer?: number
  private readonly unsubscribe: () => void
  private readonly stopTouch: () => void
  private readonly stopArrows: Array<() => void> = []
  private resetKeysOnShow = false
  private zh: boolean
  private fontSize: number
  private dialog?: HTMLDialogElement
  private search?: { input: HTMLInputElement; dispose: () => void }
  private active = true
  private disposed = false
  private frame = 0

  constructor(mount: HTMLElement, send: (bytes: Uint8Array) => void,
    resized: (cols: number, rows: number) => void, zh: boolean, fontSize: number,
    zoomed?: (px: number) => void, theme?: DesktopTheme, private readonly backspace?:'bs'|'del') {
    this.zh = zh
    this.fontSize = fontSize
    const font = '"Source Code Pro", monospace'
    const loaded = document.fonts.check(fontSize + 'px "Source Code Pro"')
    this.term = new Terminal({
      fontFamily: loaded ? font : 'monospace', fontSize, lineHeight: 1.08,
      ...getTerminalOptions(theme), cursorInactiveStyle: 'outline',
      allowProposedApi: true, // SearchAddon uses xterm's decoration API.
      linkHandler: { activate() {} }
    })
    this.term.parser.registerOscHandler(52, () => true)
    this.term.parser.registerOscHandler(8, () => true)
    this.term.loadAddon(this.fit)
    this.root.append(this.view)
    mount.append(this.root)
    this.term.open(this.view)
    this.latest.className = 'tf-term-latest'
    this.latest.onmousedown = e => e.preventDefault()
    this.zoomLabel.hidden = true
    this.root.append(this.keyBar(), this.latest, this.zoomLabel)
    const updateLatest = () => {
      const buffer = this.term.buffer.active
      this.latest.hidden = buffer.viewportY === buffer.baseY
    }
    this.unsubscribe = subscribeTerminalOptions(() => {
      this.term.options = getTerminalOptions(theme)
      this.selectKeys()
      updateLatest()
    })
    this.term.onScroll(updateLatest)
    this.term.onResize(updateLatest)
    this.term.buffer.onBufferChange(updateLatest)
    updateLatest()
    this.bindInput()
    this.stopTouch = touchGrid(this.view, this.term, () => this.focus(), row => {
      if (!this.search) this.clipboard('copy', '', row)
    }, size => {
      if (!this.active || this.dialog || this.search || this.fontSize === size) return
      this.setFontSize(size)
      zoomed?.(size)
      this.zoomLabel.textContent = size + ' px'
      this.zoomLabel.hidden = false
      clearTimeout(this.zoomTimer)
      this.zoomTimer = window.setTimeout(() => { this.zoomLabel.hidden = true }, 850)
    })
    window.addEventListener('blur', this.stopGesture)
    document.addEventListener('visibilitychange', this.stopGesture)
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

  // Translate only actual Backspace actions. Mapping bytes in onData would
  // also rewrite Ctrl+H, pasted control characters and terminal responses.
  private erase(event?:KeyboardEvent) {
    const ctrl=event?.ctrlKey || this.pressed(this.ctrl)
    const alt=event?.altKey || this.pressed(this.alt)
    const bs=this.backspace?this.backspace==='bs':ctrl
    this.resetModifiers()
    this.term.input((alt?'\x1b':'')+(bs?'\x08':'\x7f'))
  }

  private readonly stopGesture = () => {
    this.stopTouch()
    this.stopArrows.forEach(stop => stop())
    clearTimeout(this.zoomTimer)
    this.zoomLabel.hidden = true
  }

  private selectKeys(first = terminalPrefs.toolbar) {
    const row = this.root.querySelector<HTMLElement>('.tf-key-scroll')
    if (!row) return
    row.dataset.first = first
    // A session behind Settings has no layout box, so WebViews ignore
    // scrollLeft until it is shown again.
    this.resetKeysOnShow = !row.clientWidth
    if (!this.resetKeysOnShow) row.scrollLeft = 0
    this.root.querySelectorAll<HTMLElement>('.tf-key-jumps button').forEach(key => {
      key.setAttribute('aria-pressed', String(key.dataset.group === first))
    })
  }

  private keyBar() {
    this.latest.title = this.t('回到最新输出', 'Scroll to bottom')
    this.latest.setAttribute('aria-label', this.latest.title)
    const bar = div('tf-term-tools')
    bar.role = 'group'
    bar.setAttribute('aria-label', this.t('终端按键', 'Terminal keys'))
    // Keep the text input focused when a finger or mouse presses a shortcut.
    bar.onmousedown = e => e.preventDefault()
    const keyboard = button(this.t('切换键盘', 'Toggle keyboard'), () => {
      if (document.activeElement === this.term.textarea) this.term.blur()
      else this.focus()
    }, Keyboard)
    keyboard.append(createElement(KeyboardOff, { width: 18, height: 18, 'aria-hidden': 'true' }))
    const input = this.term.textarea!
    input.setAttribute('aria-label', this.t('终端输入', 'Terminal input'))
    input.onfocus = () => {
      this.closeSearch()
      keyboard.setAttribute('aria-pressed', 'true')
    }
    input.onblur = () => keyboard.setAttribute('aria-pressed', 'false')
    keyboard.setAttribute('aria-pressed', 'false')
    this.stopArrows.length = 0
    const row = div('tf-term-keys')
    const scroll = div('tf-key-scroll')
    scroll.dataset.first = terminalPrefs.toolbar
    this.resetModifiers()
    const key = (name: string, data: string, icon?: Parameters<typeof createElement>[0]) =>
      button(name, () => this.term.input(data), icon)
    const cursor = (name: string, final: Parameters<typeof cursorKey>[0], icon?: Parameters<typeof createElement>[0]) => {
      const send = () => this.term.input(cursorKey(final, this.term.modes.applicationCursorKeysMode))
      const arrow = button(name, send, icon)
      if (icon) this.stopArrows.push(repeatArrow(arrow, send, () =>
        this.active && !this.search && !this.term.options.disableStdin && !this.pressed(this.ctrl) && !this.pressed(this.alt)))
      return arrow
    }
    const group = (type: string, ...keys: HTMLButtonElement[]) => {
      const section = div('tf-key-group ' + type)
      section.append(...keys)
      scroll.append(section)
    }
    group('standard', key('Esc', '\x1b'), this.ctrl, key('Tab', '\t'), this.alt)
    group('edit',
      button(this.t('粘贴', 'Paste'), () => this.clipboard('paste'), ClipboardPaste),
      button(this.t('复制屏幕文本', 'Copy screen text'), () => this.clipboard('copy'), Copy),
      button(this.t('退格', 'Backspace'), () => this.erase(), Delete), key(this.t('回车', 'Enter'), '\r', CornerDownLeft))
    group('navigation', key('Shift+Tab', '\x1b[Z'), key('Ins', '\x1b[2~'), key('Del', '\x1b[3~'),
      cursor('Home', 'H'), key('PgUp', '\x1b[5~'), key('PgDn', '\x1b[6~'), cursor('End', 'F'))
    group('control', key('Ctrl+C', '\x03'), key('Ctrl+D', '\x04'), key('Ctrl+R', '\x12'), key('Ctrl+L', '\x0c'))
    group('shell', ...['/', '-', '|', '~', '_', '&', '>', '$', '*', ':', '\\', '='].map(text => key(text, text)))
    group('function', ...functionKeys.map((data, i) => key('F' + (i + 1), data)))
    const jump = (type: 'shell' | 'function', text: string, label: string) => {
      const action = button(text, () => this.selectKeys(
        scroll.dataset.first === type && scroll.scrollLeft < 1 ? 'standard' : type))
      action.dataset.group = type
      action.setAttribute('aria-label', label)
      action.setAttribute('aria-pressed', String(scroll.dataset.first === type))
      return action
    }
    const jumps = div('tf-key-jumps')
    jumps.append(jump('shell', '#$', this.t('符号键', 'Symbols')), jump('function', 'Fn', this.t('功能键', 'Function keys')))
    const arrows = div('tf-key-arrows')
    arrows.append(cursor(this.t('左', 'Left'), 'D', ArrowLeft), cursor(this.t('下', 'Down'), 'B', ArrowDown),
      cursor(this.t('上', 'Up'), 'A', ArrowUp), cursor(this.t('右', 'Right'), 'C', ArrowRight))
    row.append(scroll, jumps, arrows)
    bar.append(keyboard, row)
    return bar
  }

  // System Back can hide the IME while leaving the hidden xterm textarea
  // focused. The next tap must cause a real focus transition in the WebView.
  private readonly onImeHidden = () => {
    if (this.active && document.activeElement === this.term.textarea) this.term.blur()
  }

  private bindInput() {
    window.addEventListener('termferryImeHidden', this.onImeHidden)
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
      if (event.key==='Backspace' && !event.isComposing && event.keyCode!==229 && !event.metaKey &&
          (this.backspace || this.pressed(this.ctrl) || this.pressed(this.alt))) {
        event.preventDefault()
        if (event.type==='keydown') this.erase(event)
        return false
      }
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
        if (action === 'deleteContentBackward') this.erase()
        else this.term.input(action === 'deleteContentForward' ? '\x1b[3~' : '\r')
      } else if (event.data && needsPasteConfirmation(event.data)) {
        event.preventDefault()
        this.clipboard('paste', event.data)
      }
    })
  }

  // A real textarea supports the system copy/paste menu in local WebViews without
  // requiring clipboard permissions. Nothing leaves this dialog until explicitly sent.
  private clipboard(mode: 'paste' | 'copy', text = '', row?: number) {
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
    field.placeholder = copy ? this.t('暂无可复制的文本', 'No text to copy') : this.t('长按以粘贴文本', 'Touch and hold to paste')
    const selected = copy && row === undefined ? this.term.getSelection() : ''
    const screen = copy && !selected ? visibleText(this.term, row) : undefined
    field.value = screen?.text ?? (copy ? selected : text)
    const note = document.createElement('p')
    const actions = div('tf-term-actions')
    const cancel = button(copy ? this.t('关闭', 'Close') : this.t('取消', 'Cancel'), () => dialog.close())
    cancel.autofocus = true
    actions.append(cancel)
    if (copy) {
      note.textContent = this.t('拖动选区调整复制范围。', 'Drag the selection handles to adjust the range.')
      const copyText = button(this.t('复制', 'Copy'), () => {
        field.focus()
        if (field.selectionStart === field.selectionEnd) return
        try {
          if (document.execCommand('copy')) return dialog.close()
        } catch { /* Use the native selection menu instead. */ }
        note.textContent = this.t('请长按选中的文字并选择「复制」。', 'Touch and hold the selected text and choose Copy.')
      })
      const check = () => { copyText.disabled = field.selectionStart === field.selectionEnd }
      field.addEventListener('select', check)
      field.addEventListener('selectionchange', check)
      actions.onmousedown = event => event.preventDefault()
      const all = button(this.t('全选', 'Select all'), () => { field.focus(); field.select(); check() })
      actions.prepend(all)
      actions.append(copyText)
      copyText.disabled = all.disabled = !field.value
    } else {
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
    if (copy && field.value) {
      // setSelectionRange doesn't scroll Android's read-only textarea.
      // Measure with the actual wrapped font and field width before restoring
      // the entire snapshot, so the touched line stays visible.
      let offset = 0
      if (screen?.from) {
        field.value = screen.text.slice(0, screen.from)
        if (field.scrollHeight > field.clientHeight) offset = field.scrollHeight - field.clientHeight / 2
        field.value = screen.text
      }
      field.focus({ preventScroll: true })
      field.setSelectionRange(screen?.from ?? 0, screen?.to ?? field.value.length)
      field.scrollTop = offset
    }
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
    if (this.resetKeysOnShow) this.selectKeys()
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
    this.stopGesture()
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
    // Search decorations keep the terminal's foreground, including on light themes.
    const options = { decorations: lightTerminal(this.term.options.theme?.background ?? '') ? {
      matchBackground: '#ffe9a9', matchOverviewRuler: '#b77708',
      activeMatchBackground: '#a8e6db', activeMatchBorder: '#12715f', activeMatchColorOverviewRuler: '#12715f'
    } : {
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
    this.stopGesture()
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
      this.stopGesture()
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
    this.unsubscribe()
    window.removeEventListener('termferryImeHidden', this.onImeHidden)
    window.removeEventListener('blur', this.stopGesture)
    document.removeEventListener('visibilitychange', this.stopGesture)
    cancelAnimationFrame(this.frame)
    this.observer.disconnect()
    this.term.dispose()
    this.root.remove()
    for (const resolve of this.pending) resolve()
    this.pending.clear()
  }
}
