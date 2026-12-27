// Page navigation is synchronous. Keep only the entrance of the visible
// pane in flight, with no clone of a terminal, form or previous library.
const enabled=matchMedia('(prefers-reduced-motion:no-preference)')
let entering:Animation|undefined

export function stopPage() {
  entering?.cancel()
  entering=undefined
}

export function enterPage(node:HTMLElement,back=false) {
  stopPage()
  if (!enabled.matches || document.hidden || !node.isConnected || !node.animate) return
  const animation=entering=node.animate([
    {opacity:.72,transform:'translateY('+(back?-5:6)+'px)'},
    {opacity:1,transform:'none'},
  ],{duration:160,easing:'cubic-bezier(.2,.75,.2,1)'})
  animation.onfinish=animation.oncancel=()=>{
    if (entering===animation) entering=undefined
  }
}

// Never compete with an IME resize, window drag, or restored app snapshot.
enabled.addEventListener('change',stopPage)
window.addEventListener('resize',stopPage)
document.addEventListener('visibilitychange',stopPage)
document.addEventListener('focusin',event=>{
  if (event.target instanceof Element && event.target.matches('input,textarea,select')) stopPage()
})
