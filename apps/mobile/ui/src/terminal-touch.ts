import type { Terminal } from '@xterm/xterm'

// xterm renders a virtual grid. Use buffer coordinates, not DOM text nodes
// (a long line can wrap across several rows or include double-width glyphs).
export function visibleText(term: Terminal, row?: number) {
  const buffer = term.buffer.active
  const lines: string[] = []
  let selected = -1
  for (let i = 0; i < term.rows; i++) {
    const index = buffer.viewportY + i
    const line = buffer.getLine(index)
    if (!i || !line?.isWrapped) lines.push('')
    const continued = i + 1 < term.rows && !!buffer.getLine(index + 1)?.isWrapped
    lines[lines.length - 1] += line?.translateToString(!continued) ?? ''
    if (i === row) selected = lines.length - 1
  }
  const text = lines.join('\n').trimEnd()
  if (!lines[selected]?.trim()) return { text, from: 0, to: text.length }
  const from = lines.slice(0, selected).reduce((length, value) => length + value.length + 1, 0)
  return { text, from, to: Math.min(text.length, from + lines[selected].length) }
}

function span(points: TouchList) {
  return Math.hypot(points[1].clientX - points[0].clientX, points[1].clientY - points[0].clientY)
}

export function touchGrid(view: HTMLElement, term: Terminal, focus: () => void,
                          copy: (row: number) => void, zoom: (size: number) => void) {
  let start: { x: number; y: number; moved: boolean } | undefined
  let pinch: { distance: number; font: number; moved: boolean } | undefined
  let hold: number | undefined
  function cancel() {
    clearTimeout(hold)
    start = undefined
    pinch = undefined
  }
  view.addEventListener('touchstart', event => {
    cancel()
    // Each finger may land on a different row or span in the rendered grid.
    if (event.touches.length === 2 && Array.from(event.touches).every(p => view.contains(p.target as Node))) {
      const distance = span(event.touches)
      if (distance >= 24) pinch = { distance, font: term.options.fontSize ?? 14, moved: false }
    }
    if (event.touches.length !== 1) return
    const { clientX: x, clientY: y } = event.touches[0]
    start = { x, y, moved: false }
    hold = window.setTimeout(() => {
      const rect = view.querySelector('.xterm-screen')?.getBoundingClientRect()
      if (!start || start.moved || !rect?.height || document.hidden || document.querySelector('dialog[open]')) return
      start.moved = true
      copy(Math.floor((y - rect.top) * term.rows / rect.height))
    }, 460)
  }, { passive: true })
  // A WebView's native context menu targets xterm's invisible input.
  // Keep actual mouse right-clicks available for xterm.
  view.addEventListener('contextmenu', event => {
    if (!start) return
    event.preventDefault()
    event.stopPropagation()
  }, true)
  view.addEventListener('touchmove', event => {
    if (pinch && event.touches.length === 2) {
      if (event.cancelable) event.preventDefault()
      const distance = span(event.touches)
      if (!pinch.moved && Math.abs(distance - pinch.distance) < 7) return
      pinch.moved = true
      zoom(Math.max(10, Math.min(28, Math.round(pinch.font * distance / pinch.distance))))
      return
    }
    if (!start || event.touches.length !== 1) return cancel()
    const point = event.touches[0]
    if (!start.moved && Math.max(Math.abs(point.clientY - start.y), Math.abs(point.clientX - start.x)) < 7) return
    clearTimeout(hold)
    start.moved = true
    if (document.querySelector('dialog[open]')) return
    const height = view.querySelector('.xterm-screen')?.clientHeight || view.clientHeight
    const cell = Math.max(1, height / term.rows)
    const lines = Math.trunc((start.y - point.clientY) / cell)
    if (lines) {
      term.scrollLines(lines)
      start.y -= lines * cell
    }
  }, { passive: false })
  view.addEventListener('touchend', event => {
    if (event.cancelable) event.preventDefault()
    if (start && !start.moved) focus()
    cancel()
  }, { passive: false })
  view.addEventListener('touchcancel', cancel)
  return cancel
}

// Repeat navigation only. Let a drag scroll the toolbar and never repeat
// deletion, Enter, or a command composed with a one-shot modifier.
export function repeatArrow(key: HTMLButtonElement, send: () => void, canRepeat: () => boolean) {
  let timer: number | undefined
  let repeated = false
  const stop = () => clearTimeout(timer)
  key.onpointerdown = event => {
    stop()
    repeated = false
    if (event.button !== 0 || !event.isPrimary || !canRepeat()) return
    function repeat() {
      if (!canRepeat() || !key.isConnected || document.hidden || document.querySelector('dialog[open]')) return
      repeated = true
      send()
      timer = window.setTimeout(repeat, 85)
    }
    timer = window.setTimeout(repeat, 390)
  }
  key.onpointerup = key.onpointercancel = key.onpointerleave = key.onlostpointercapture = stop
  key.oncontextmenu = event => event.preventDefault()
  key.onclick = event => {
    stop()
    if (!repeated || event.detail === 0) send()
    repeated = false
  }
  return stop
}
