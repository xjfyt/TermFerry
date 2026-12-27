// Sample animations in the navigation task itself. No frame-rate or wall
// clock assumptions on a busy builder, and no network or saved credentials.
import assert from 'node:assert/strict'
import { chromium } from 'playwright'

const browser=await chromium.launch()
try {
  for (const [locale,width] of [['zh-CN',320],['en',1180]]) {
    const page=await browser.newPage({locale,isMobile:true,hasTouch:true,viewport:{width,height:640}})
    const errors=[]
    page.on('pageerror',e=>errors.push(e.message))
    page.setDefaultTimeout(4000)
    await page.addInitScript(()=>{
      window.TermFerry={request:()=>JSON.stringify({ok:true,value:null,events:[]})}
    })
    await page.goto(new URL(process.argv[2] || '../../dist/index.html',import.meta.url).href)
    await page.locator('.quick input').waitFor()

    for (const reducedMotion of ['no-preference','reduce']) {
      await page.emulateMedia({reducedMotion})
      await page.waitForFunction(value=>matchMedia('(prefers-reduced-motion:'+value+')').matches,reducedMotion)
      const motion=await page.evaluate(()=>{
        const q=s=>document.querySelector(s)
        const check=(ok,msg)=>{if (!ok) throw new Error(msg)}
        const click=s=>q(s).click()
        const actions=s=>q(s).getAnimations().filter(a=>!a.animationName && !a.transitionProperty)
        const theme=(s,part)=>getComputedStyle(q(s),part).animationName
        const nav=[...document.querySelectorAll('.nav button')]
        check(!q('.nav img,.nav-brand') && nav.length===6,'unexpected brand or missing navigation')
        check(nav[0].getBoundingClientRect().top-q('.nav').getBoundingClientRect().top<12,'brand gap')
        const settings=nav.at(-1)
        settings.focus()
        settings.click()
        const page=actions('.main')
        check(document.activeElement===settings,'navigation lost focus')
        check(q('.nav [aria-current]')===settings,'active navigation')
        click('[data-section=general].prefs-link')
        const detail=actions('.prefs-detail')
        check(actions('.main').length===0,'stacked page animations')
        check(window.termferryBack(),'settings did not consume back')
        const returned=actions(innerWidth<720?'.prefs-menu':'.prefs-detail')
        click('.nav-browser')
        const search=q('.tool-search input')
        search.focus()
        check(actions('.main').length===0,'animation during keyboard focus')
        search.dispatchEvent(new KeyboardEvent('keydown',{key:'k',ctrlKey:true,isComposing:true,bubbles:true}))
        check(q('#app').dataset.page==='browser','composition interrupted by shortcut')
        search.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}))
        const notice=theme('.toast')
        check(getComputedStyle(q('.toast')).pointerEvents==='none','notice blocks taps')
        click('.tab-sftp')
        const tab=theme('.tab-sftp','::after')
        click('.tab-picker')
        const picker=theme('body>dialog[open]')
        check(window.termferryBack() && !q('dialog[open]'),'back must dismiss immediately')
        check(q('#app').dataset.page==='files','back dismissed more than the picker')
        click('.tab-home')
        check(nav.every((n,i)=>n===q('.nav').children[i]),'recreated navigation')
        const list=[...page,...detail,...returned]
        check(list.every(a=>a.effect.getTiming().duration<=200),'slow entrance')
        return {counts:[page.length,detail.length,returned.length],tab,picker,notice}
      })
      const reduced=reducedMotion==='reduce'
      assert.deepEqual(motion.counts,reduced?[0,0,0]:[1,1,1])
      assert.equal(motion.tab,reduced?'none':'tab-indicator')
      assert.equal(motion.picker,reduced?'none':'panel-in')
      assert.equal(motion.notice.includes('notice-in'),!reduced)
      await page.waitForFunction(()=>!document.querySelector('.main').getAnimations().length)
      assert.equal(await page.locator('.main').evaluate(n=>getComputedStyle(n).transform),'none')
    }
    // Once visible, an open picker should not replay its entrance on rotation.
    await page.emulateMedia({reducedMotion:'no-preference'})
    await page.locator('.tab-picker').tap()
    await page.waitForFunction(()=>!document.querySelector('dialog[open]').getAnimations().length)
    await page.setViewportSize({width:width>600?375:960,height:610})
    const picker=page.locator('dialog[open]')
    assert.equal(await picker.evaluate(n=>n.getAnimations().length),0)
    assert(await page.evaluate(()=>window.termferryBack()))
    assert.deepEqual(errors,[])
    await page.close()
    console.log(locale,'navigation, settings, keyboard, sheets, tabs and reduced motion passed')
  }
} finally { await browser.close() }
