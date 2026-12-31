// Keeping a phone's screen on while it watches. Safari allows it only from a tap.

import { Host, expect, expectVideo, test } from './harness.mjs';

const it = test.extend({
  host: async ({}, use) => {
    const host = await new Host().start();
    await use(host);
    await host.stop();
  },
});

/** A phone that, like Safari's, keeps its screen on only once asked from a tap. */
async function open(browser, host, { off = false } = {}) {
  const page = await (await browser.newContext({ viewport: { width: 402, height: 874 }, deviceScaleFactor: 3, hasTouch: true, isMobile: true })).newPage();
  await page.addInitScript((off) => {
    if (off) localStorage.setItem('glass.awake', '0');
    window.locks = [];
    window.asked = 0;
    // Not navigator.userActivation: every page.evaluate counts as a gesture there.
    let tapped = -Infinity;
    window.addEventListener('pointerup', () => { tapped = performance.now(); }, true);
    Object.defineProperty(navigator, 'wakeLock', { value: {
      async request() {
        asked++;
        if (performance.now() - tapped > 1000) throw new DOMException('Permission was denied', 'NotAllowedError');
        const lock = new EventTarget();
        lock.release = async () => { locks.splice(locks.indexOf(lock), 1); lock.dispatchEvent(new Event('release')); };
        locks.push(lock);
        return lock;
      },
    } });
  }, off);
  await page.goto(host.url());
  await expectVideo(page);
  return page;
}
const held = (page) => page.evaluate(() => locks.length);
const tap = (page) => page.touchscreen.tap(200, 430);

it('the first tap on the picture keeps the screen on', async ({ browser, host }) => {
  const page = await open(browser, host);
  await expect.poll(() => page.evaluate(() => asked)).toBeGreaterThan(0);
  expect(await held(page), 'refused without a tap').toBe(0);
  await tap(page);
  await expect.poll(() => held(page)).toBe(1);
  await tap(page);
  await page.waitForTimeout(300);
  expect(await held(page), 'held once').toBe(1);
});

it('a phone set to let its screen sleep isn\'t asked', async ({ browser, host }) => {
  const page = await open(browser, host, { off: true });
  await tap(page);
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => asked)).toBe(0);
});
