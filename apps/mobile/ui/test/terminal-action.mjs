// Exercise the same path a user takes at each size. A missing toolbar
// button on a wide window should fail the test, even if the menu works.
export async function terminalAction(page,selector) {
  const compact=page.viewportSize().width<480
  if (compact) await page.locator('.term-head .more-tools').tap()
  await page.locator((compact?'.terminal-menu ':'.term-head ')+selector).tap()
}
