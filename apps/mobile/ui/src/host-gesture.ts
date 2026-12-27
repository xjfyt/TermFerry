// A short drag may still produce a click in a WebView. Keep cancellation
// through touchend and the compatibility click, until the next press.
export function bindHostGesture(card:HTMLElement,onHold:()=>void,onContext:()=>void) {
  let consumed=false
  let hold:(()=>void)|undefined
  card.addEventListener('pointerdown',start=>{
    consumed=!start.isPrimary
    if (consumed || start.button!==0) return
    const touch=start.pointerType!=='mouse'
    const listeners=new AbortController()
    const capture={capture:true,signal:listeners.signal}
    let timer:number|undefined
    card.classList.add('is-pressed')
    const end=(block:boolean)=>{
      consumed=block
      hold=undefined
      clearTimeout(timer)
      card.classList.remove('is-pressed')
      listeners.abort()
    }
    const cancel=()=>end(true)
    const moved=(e:PointerEvent)=>touch && Math.hypot(e.clientX-start.clientX,e.clientY-start.clientY)>10
    // Track only the current press. A second finger can land outside this
    // card and a list refresh can detach the original target before release.
    document.addEventListener('pointerdown',cancel,capture)
    document.addEventListener('pointercancel',cancel,capture)
    document.addEventListener('pointermove',e=>{
      if (e.pointerId===start.pointerId && moved(e)) cancel()
    },capture)
    document.addEventListener('pointerup',e=>{
      if (e.pointerId===start.pointerId) end(moved(e))
    },capture)
    document.addEventListener('scroll',e=>{
      if (e.target instanceof Node && e.target.contains(card)) cancel()
    },capture)
    document.addEventListener('visibilitychange',cancel,capture)
    window.addEventListener('blur',cancel,{signal:listeners.signal})
    if (!touch) return
    hold=()=>{
      cancel()
      if (card.isConnected && !document.hidden && !document.querySelector('dialog[open]')) onHold()
    }
    timer=window.setTimeout(hold,450)
  })
  card.addEventListener('touchend',e=>{
    if (consumed && e.cancelable) e.preventDefault()
  },{passive:false})
  card.addEventListener('click',e=>{
    if (!consumed || !e.detail) return // Keyboard and assistive activation.
    e.preventDefault()
    e.stopImmediatePropagation()
  },true)
  card.addEventListener('contextmenu',e=>{
    e.preventDefault()
    if (hold) return hold()
    if (!consumed && e.pointerType!=='touch') onContext()
  })
}
