// Installed on a desktop (Edge, Chrome), Glass has its toolbar in the window's title bar, and in
// fullscreen over the picture like anywhere else. The browser here can't be installed into:
// `prefers-contrast` stands in for the title bar's media query, so a test can go in and out of it.

import { Host, expectVideo, test, expect } from './harness.mjs';

const it = test.extend({
  host: async ({}, use) => {
    const host = await new Host().start();
    await use(host);
    await host.stop();
  },
  page: async ({ page }, use) => {
    await page.route(/\/$|\/ui\.js$/, async (route) => {
      const response = await route.fetch();
      const body = (await response.text()).replaceAll('display-mode: window-controls-overlay', 'prefers-contrast: more');
      await route.fulfill({ response, body });
    });
    await use(page);
  },
});
const inWindow = (page) => page.emulateMedia({ contrast: 'more' });
const inFullscreen = (page) => page.emulateMedia({ contrast: 'no-preference' });

it('a toolbar hidden in fullscreen works again in the title bar', async ({ page, host }) => {
  await inFullscreen(page);
  await page.goto(host.url());
  await expectVideo(page);
  await page.locator('#btn-hide-toolbar').click();
  await expect(page.locator('#toolbar-show')).toBeVisible();

  await inWindow(page);
  await expect(page.locator('#toolbar-show')).toBeHidden();
  await page.locator('#btn-fullscreen').click({ timeout: 3000 });
  await expect.poll(() => page.evaluate(() => Boolean(document.fullscreenElement))).toBe(true);

  // Back in fullscreen it's as it was left there.
  await inFullscreen(page);
  await expect(page.locator('#toolbar-show')).toBeVisible();
  await expect(page.locator('#toolbar')).toHaveClass(/tucked/);
});

it('hidden before, it works in the title bar from the start, and is hidden in fullscreen', async ({ page, host }) => {
  await page.addInitScript(() => localStorage.setItem('glass.toolbarHidden', '1'));
  await inWindow(page);
  await page.goto(host.url());
  await expectVideo(page);
  await page.locator('#btn-more').click({ timeout: 3000 });
  await expect(page.locator('#more-panel')).toBeVisible();
  await page.keyboard.press('Escape');

  await inFullscreen(page);
  await expect(page.locator('#toolbar-show')).toBeVisible();
  await page.locator('#toolbar-show').click();
  await page.locator('#btn-more').click({ timeout: 3000 });
});
