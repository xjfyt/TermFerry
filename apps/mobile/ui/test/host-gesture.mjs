import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { bindHostGesture } from '../src/host-gesture.ts'

// Use real browser touch dispatch, without an SSH bridge or persisted hosts.
const browser=await chromium.launch()
try {
  const page=await browser.newPage({isMobile:true,hasTouch:true,viewport:{width:390,height:640}})
  await page.setContent(`<meta name="viewport" content="width=device-width, initial-scale=1">
    <style>body{margin:0;height:1200px}button{width:100%;height:80px;touch-action:manipulation}</style>
    <article><button>First</button></article><article><button>Second</button></article>`)
  await page.addScriptTag({content:bindHostGesture.toString()})
  await page.evaluate(()=>{
    window.events=[]
    for (const card of document.querySelectorAll('article')) {
      const log=type=>()=>window.events.push(type+' '+card.textContent)
      card.querySelector('button').onclick=log('tap')
      window.bindHostGesture(card,log('hold'),log('menu'))
    }
  })
  const check=async(...expected)=>{
    assert.deepEqual(await page.evaluate(()=>window.events.splice(0)),expected)
    assert.equal(await page.locator('.is-pressed').count(),0)
  }
  const cdp=await page.context().newCDPSession(page)
  const touch=(type,...touchPoints)=>cdp.send('Input.dispatchTouchEvent',{type,touchPoints})
  const first={id:1,x:100,y:40},second={id:2,x:100,y:120}
  const down=()=>touch('touchStart',first)
  const up=()=>touch('touchEnd')
  const card=page.locator('article').first()
  const menu=()=>card.dispatchEvent('contextmenu',{pointerType:'touch'})

  // Chromium can emit a click after a 12px drift without pointercancel.
  await down()
  await touch('touchMove',{...first,x:first.x+12})
  await page.waitForTimeout(550)
  await up()
  await check()
  await card.tap()
  await check('tap First')

  // The platform menu can arrive before or after the hold timer.
  for (const delay of [100,550]) {
    await down()
    assert.equal(await page.locator('.is-pressed').count(),1)
    await page.waitForTimeout(delay)
    await menu()
    await up()
    await check('hold First')
  }
  await card.locator('button').press('Enter')
  await page.mouse.click(100,40,{button:'right'})
  await page.mouse.click(100,40)
  await check('tap First','menu First','tap First')

  await down()
  await touch('touchStart',first,second)
  await page.waitForTimeout(550)
  await up()
  await check()
  await down()
  await page.evaluate(()=>window.dispatchEvent(new Event('blur')))
  await up()
  await check()
  await down()
  await touch('touchCancel')
  await check()
  await card.tap()
  await check('tap First')
  await touch('touchStart',second)
  await touch('touchMove',{...second,y:35})
  await up()
  await page.waitForFunction(()=>scrollY>0)
  await check()
  console.log('Host taps, long press, drift, second finger, cancellation, keyboard and mouse passed')
} finally {await browser.close()}
