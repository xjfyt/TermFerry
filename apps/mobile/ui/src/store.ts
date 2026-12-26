import { request } from './bridge'
import { defaults, profile, type Profile } from './model'
import { language, toast, t } from './ui'

export let prefs = defaults()
let saving = Promise.resolve()

export async function load() {
  const {value}=await request('load')
  if (value != null) prefs=profile(JSON.parse(value))
  language(prefs.language)
}

// Apply each edit to the most recently committed version. On disk error,
// neither an unconfirmed fingerprint nor a half-saved host becomes current.
export function edit(change:(next:Profile)=>void, beforeSave?:()=>Promise<boolean>) {
  let success=false
  saving=saving.then(async()=>{
    const next=profile(prefs)
    change(next)
    const checked=profile(next)
    // Validate the replacement before asking the native vault to remove stale logins.
    if (beforeSave && !await beforeSave()) return
    await request('save',{value:JSON.stringify(checked)})
    prefs=checked
    success=true
  }).catch(()=>toast(t('无法保存，请检查输入和设备存储空间','Could not save. Check your entry and device storage.')))
  return saving.then(()=>success)
}
