import { type Challenge, request } from './bridge'
import { button, el, field, sheet, t } from './ui'

// A server can prompt several times during a single authentication attempt.
// Never steal focus from another session, or put any answers in the profile.
export class Questions {
  private pending?:Challenge
  private dialog?:HTMLDialogElement
  constructor(private readonly destination:string,private readonly stop:()=>void) {}

  get waiting() {return !!this.pending}

  ask(frame:Challenge) {
    this.clear()
    this.pending=frame
  }

  show() {
    const prompt=this.pending
    if (!prompt || this.dialog || document.hidden || document.querySelector('dialog[open]')) return
    const {dialog,body,foot,close}=sheet(t('交互式认证','Interactive sign-in'),'challenge')
    this.dialog=dialog
    const form=el('form','fields')
    body.append(el('bdi','endpoint',this.destination),el('p','muted',
      t('以下提示来自远端服务器。只回答预期的登录问题。','These prompts are from the server. Answer only expected sign-in questions.')))
    for (const text of [prompt.name,prompt.instructions]) {
      if (text) form.append(el('bdi','remote-question',text))
    }
    const inputs=prompt.prompts.map(({text,echo},i)=>{
      const input=field('','',4096,echo?'text':'password')
      input.enterKeyHint=i===prompt.prompts.length-1?'done':'next'
      input.onkeydown=e=>{
        if (e.key!=='Enter' || e.isComposing || e.keyCode===229) return
        e.preventDefault()
        if (i<inputs.length-1) inputs[i+1].focus()
        else form.requestSubmit()
      }
      form.append(el('label','',el('bdi','remote-question',text.trim() || t('回答 ','Response ')+(i+1)),input))
      return input
    })
    body.append(form)
    const submit=button(t('继续','Continue'),null,()=>form.requestSubmit(),'primary')
    const hidden=el('button')
    hidden.type='submit'
    hidden.hidden=true
    form.append(hidden)
    const wipe=()=>inputs.forEach(input=>{input.value=''})
    form.onsubmit=e=>{
      e.preventDefault()
      if (submit.disabled || this.dialog!==dialog || !dialog.open) return
      submit.disabled=true
      const answers=inputs.map(input=>input.value)
      wipe()
      this.clear()
      void request('answer',{id:prompt.id,challenge:prompt.challenge,answers}).catch(()=>this.stop())
    }
    foot.append(button(t('取消','Cancel'),null,close,'subtle'),submit)
    dialog.addEventListener('close',()=>{
      wipe()
      if (this.dialog!==dialog) return
      this.clear()
      this.stop()
    })
  }

  clear() {
    const dialog=this.dialog
    this.dialog=undefined
    this.pending=undefined
    dialog?.close()
  }
}
