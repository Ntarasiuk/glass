// Keyboard remaps remembered per machine, and the shortcut bar.

import { Host, expectVideo, test, expect, toolbarClick } from './harness.mjs';

const K = { Tab: 0x30, Cmd: 0x37 };

async function checked(page, label) {
  await toolbarClick(page, 'btn-shortcuts');
  const v = await page.locator('#shortcuts-panel [role^="menuitem"]', { hasText: label }).first().getAttribute('aria-checked');
  await page.keyboard.press('Escape');
  return v;
}

async function toggle(page, label) {
  await toolbarClick(page, 'btn-shortcuts');
  await page.locator('#shortcuts-panel [role^="menuitem"]', { hasText: label }).first().click();
  await page.keyboard.press('Escape');
}

test('each machine keeps its own keyboard remaps', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.goto(host.url());
    await expectVideo(page);
    expect(await checked(page, 'Ctrl as ⌘')).toBe('true');
    // PC keyboard starts on in Linux and Windows browsers.
    const pc = (await checked(page, 'PC keyboard')) === 'true';
    await toggle(page, 'Ctrl as ⌘');
    await toggle(page, 'Swap ⌘ and ⌥');
    // Saved under this machine (host and port), alongside another machine's own profile.
    const id = `localhost:${host.wt}`;
    const saved = await page.evaluate((id) => JSON.parse(localStorage.getItem(`glass.keyboard.${id}`)), id);
    expect(saved).toEqual({ pc, ctrlAsCmd: false, swap: true });
    await page.evaluate((id) => localStorage.setItem(`glass.keyboard.${id}`, JSON.stringify({ pc: true, ctrlAsCmd: true, swap: false })), id);
    // On reconnect the machine's profile is what applies, not the last toggles.
    await page.reload();
    await expectVideo(page);
    expect(await checked(page, 'PC keyboard')).toBe('true');
    expect(await checked(page, 'Ctrl as ⌘')).toBe('true');
    expect(await checked(page, 'Swap ⌘ and ⌥')).toBe('false');
  } finally {
    await host.stop();
  }
});

test('the shortcut bar sends shortcuts with one tap', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.goto(host.url());
    await expectVideo(page);
    await expect(page.locator('#shortcut-bar')).toBeHidden();
    await toggle(page, 'Shortcut bar');
    await expect(page.locator('#shortcut-bar')).toBeVisible();
    await host.clearInput();
    await page.locator('#shortcut-bar button[title="App switcher"]').click();
    await expect.poll(async () => (await host.input('keydown')).events.length).toBeGreaterThan(0);
    // Remembered across reloads.
    await page.reload();
    await expectVideo(page);
    await expect(page.locator('#shortcut-bar')).toBeVisible();
  } finally {
    await host.stop();
  }
});

test('keyboard capture, once turned on, is asked for again on the first tap after a relaunch', async ({ page }) => {
  const host = await new Host().start();
  try {
    // Fullscreen and Keyboard Lock, recorded rather than real (headless has neither UI).
    await page.addInitScript(() => {
      window.__calls = [];
      let fs = null;
      Object.defineProperty(document, 'fullscreenElement', { get: () => fs, configurable: true });
      Element.prototype.requestFullscreen = async function () {
        window.__calls.push('fullscreen');
        fs = this;
        document.dispatchEvent(new Event('fullscreenchange'));
      };
      document.exitFullscreen = async () => {
        window.__calls.push('exit');
        fs = null;
        document.dispatchEvent(new Event('fullscreenchange'));
      };
      Object.defineProperty(navigator, 'keyboard', { value: { lock: async () => window.__calls.push('lock'), unlock: () => window.__calls.push('unlock') }, configurable: true });
    });
    await page.goto(host.url());
    await expectVideo(page);
    await page.keyboard.press('Control+Shift+KeyF');
    await expect.poll(() => page.evaluate(() => window.__calls)).toEqual(['fullscreen', 'lock']);
    expect(await page.evaluate(() => localStorage.getItem('glass.keyboardCapture'))).toBe('1');

    await page.reload();
    await expectVideo(page);
    expect(await page.evaluate(() => window.__calls)).toEqual([]);
    await page.locator('#screens [data-stream]:not(.hidden)').first().click();
    await expect.poll(() => page.evaluate(() => window.__calls)).toEqual(['fullscreen', 'lock']);

    // Turned off with the shortcut: forgotten.
    await page.keyboard.press('Control+Shift+KeyF');
    await expect.poll(() => page.evaluate(() => window.__calls.at(-1))).toBe('exit');
    expect(await page.evaluate(() => localStorage.getItem('glass.keyboardCapture'))).toBe('0');
    await page.locator('#screens [data-stream]:not(.hidden)').first().click();
    await page.waitForTimeout(200);
    expect(await page.evaluate(() => window.__calls.filter((c) => c === 'fullscreen').length)).toBe(1);
  } finally {
    await host.stop();
  }
});

test('cancelling a pending fullscreen or tap-restore capture does not leak fullscreen or keyboard lock', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.addInitScript(() => {
      window.__calls = [];
      window.__rfs = [];
      let fs = null;
      Object.defineProperty(document, 'fullscreenElement', { get: () => fs, configurable: true });
      Element.prototype.requestFullscreen = function () {
        window.__calls.push(`fullscreen#${window.__rfs.length}`);
        const target = this;
        return new Promise((resolve) => {
          window.__rfs.push(() => {
            fs = target;
            document.dispatchEvent(new Event('fullscreenchange'));
            resolve();
          });
        });
      };
      document.exitFullscreen = async () => {
        window.__calls.push('exit');
        fs = null;
        document.dispatchEvent(new Event('fullscreenchange'));
      };
      Object.defineProperty(navigator, 'keyboard', {
        value: {
          lock: async () => window.__calls.push('lock'),
          unlock: () => window.__calls.push('unlock'),
        },
        configurable: true,
      });
    });

    // Path A: cancel while pointerdown capture restore is pending.
    await page.goto(host.url());
    await expectVideo(page);
    await page.evaluate(() => localStorage.setItem('glass.keyboardCapture', '1'));
    await page.reload();
    await expectVideo(page);
    await page.locator('#screens [data-stream]:not(.hidden)').first().click();
    await expect.poll(() => page.evaluate(() => window.__rfs.length)).toBe(1);
    await page.keyboard.press('Control+Shift+KeyF');
    await page.evaluate(() => window.__rfs[0]());
    await expect.poll(() => page.evaluate(() => window.__calls.at(-1))).toBe('exit');
    expect(await page.evaluate(() => Boolean(document.fullscreenElement))).toBe(false);
    expect(await page.evaluate(() => localStorage.getItem('glass.keyboardCapture'))).toBe('0');
    expect(await page.evaluate(() => window.__calls)).not.toContain('lock');
    await expect(page.locator('#btn-fullscreen')).not.toHaveAttribute('data-pressed', '');

    // Path B: pointerdown while toggleFullscreen is pending does not start a second entry.
    await page.evaluate(() => localStorage.setItem('glass.keyboardCapture', '1'));
    await page.reload();
    await expectVideo(page);
    await page.keyboard.press('Control+Shift+KeyF');
    await expect.poll(() => page.evaluate(() => window.__rfs.length)).toBe(1);
    await page.locator('#screens [data-stream]:not(.hidden)').first().click();
    await page.waitForTimeout(50);
    expect(await page.evaluate(() => window.__rfs.length)).toBe(1);
    await page.keyboard.press('Control+Shift+KeyF');
    await page.evaluate(() => window.__rfs[0]());
    await expect.poll(() => page.evaluate(() => window.__calls.at(-1))).toBe('exit');
    expect(await page.evaluate(() => Boolean(document.fullscreenElement))).toBe(false);
    expect(await page.evaluate(() => localStorage.getItem('glass.keyboardCapture'))).toBe('0');
    expect(await page.evaluate(() => window.__calls)).not.toContain('lock');
    await expect(page.locator('#btn-fullscreen')).not.toHaveAttribute('data-pressed', '');
  } finally {
    await host.stop();
  }
});

test('the fullscreen button says so when nothing comes of it, and the next click asks again', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.addInitScript(() => {
      let fs = null;
      window.asked = 0;
      window.browser = 'silent';
      Object.defineProperty(document, 'fullscreenElement', { get: () => fs, configurable: true });
      Element.prototype.requestFullscreen = function () {
        asked++;
        if (browser === 'silent') return new Promise(() => {});
        if (browser === 'refuses') return Promise.reject(new TypeError('Permissions check failed'));
        fs = this;
        document.dispatchEvent(new Event('fullscreenchange'));
        return Promise.resolve();
      };
    });
    await page.goto(host.url());
    await expectVideo(page);
    const button = page.locator('#btn-fullscreen');
    const said = page.locator('.toast', { hasText: 'Fullscreen didn’t open' });
    await button.click();
    await expect(said).toBeVisible();
    await page.evaluate(() => { window.browser = 'refuses'; });
    await said.locator('.close').click();
    await expect(said).toHaveCount(0);
    await button.click();
    await expect(said).toBeVisible();
    expect(await page.evaluate(() => asked)).toBe(2);
    await page.evaluate(() => { window.browser = 'opens'; });
    await button.click();
    await expect(button).toHaveAttribute('data-pressed', '');
  } finally {
    await host.stop();
  }
});

test('fullscreen that opens late takes its notice back, and captures the keyboard', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.addInitScript(() => {
      let fs = null;
      window.locked = 0;
      Object.defineProperty(document, 'fullscreenElement', { get: () => fs, configurable: true });
      Element.prototype.requestFullscreen = function () {
        return new Promise((resolve) => {
          window.open = () => { fs = this; document.dispatchEvent(new Event('fullscreenchange')); resolve(); };
        });
      };
      Object.defineProperty(navigator, 'keyboard', { value: { lock: async () => { locked++; }, unlock() {} } });
    });
    await page.goto(host.url());
    await expectVideo(page);
    await page.locator('#btn-fullscreen').click();
    const said = page.locator('.toast', { hasText: 'Fullscreen didn’t open' });
    await expect(said).toBeVisible();
    await page.evaluate(() => window.open());
    await expect(said).toHaveCount(0, { timeout: 2000 });
    await expect(page.locator('#btn-fullscreen')).toHaveAttribute('data-pressed', '');
    expect(await page.evaluate(() => locked)).toBe(1);
  } finally {
    await host.stop();
  }
});

test('AltGr on a Windows keyboard is the Mac\'s ⌥, with no ⌘ in it', async ({ browser }) => {
  const host = await new Host().start();
  try {
    const page = await (await browser.newContext({ userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Edg/159.0.0.0' })).newPage();
    await page.goto(host.url());
    await expectVideo(page);
    await host.clearInput();
    // As Windows sends it: a Ctrl nobody pressed comes first.
    await page.evaluate(() => {
      const fire = (type, code, key, held = {}) => window.dispatchEvent(new KeyboardEvent(type, { code, key, bubbles: true, cancelable: true, ...held }));
      fire('keydown', 'ControlLeft', 'Control', { ctrlKey: true });
      fire('keydown', 'AltRight', 'AltGraph', { ctrlKey: true, altKey: true });
      fire('keydown', 'KeyA', 'ą');
      fire('keyup', 'KeyA', 'ą');
      fire('keyup', 'ControlLeft', 'Control', { altKey: true });
      fire('keyup', 'AltRight', 'AltGraph');
    });
    await expect.poll(async () => (await host.input('keyup')).events.length).toBe(2);
    expect((await host.input('keydown')).events.map((e) => e.keycode)).toEqual([0x3d, 0x00]);
  } finally {
    await host.stop();
  }
});

test('Glass shortcuts can be turned off, so the computer gets the keys', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.goto(host.url());
    await expectVideo(page);
    const keyF = 0x03;
    await host.clearInput();
    await page.keyboard.press('Control+Shift+KeyF');
    await page.waitForTimeout(300);
    expect((await host.input('keydown')).events.some((e) => e.keycode === keyF)).toBe(false);
    // Off on this device: Ctrl+Shift+F goes to the computer (Find in Files, say).
    await page.evaluate(() => localStorage.setItem('glass.viewerKeys', JSON.stringify({ fullscreen: null })));
    await page.reload();
    await expectVideo(page);
    await host.clearInput();
    await page.keyboard.press('Control+Shift+KeyF');
    await expect.poll(async () => (await host.input('keydown')).events.some((e) => e.keycode === keyF)).toBe(true);
    await expect(page.locator('#btn-fullscreen')).toHaveAttribute('title', 'Fullscreen');
  } finally {
    await host.stop();
  }
});

test('a Glass shortcut is rebound from the … menu', async ({ page }) => {
  const host = await new Host().start();
  try {
    await page.goto(host.url());
    await expectVideo(page);
    await toolbarClick(page, 'btn-more');
    await page.locator('#more-panel [role^="menuitem"]', { hasText: 'Glass shortcuts' }).click();
    await page.locator('[role^="menuitem"]', { hasText: 'Fullscreen' }).click();
    await expect(page.locator('[role^="menuitem"]', { hasText: 'Press keys' })).toBeVisible();
    await page.keyboard.press('Control+Alt+KeyG');
    await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem('glass.viewerKeys')))).toEqual({ fullscreen: ['ControlLeft', 'AltLeft', 'KeyG'] });
    await expect(page.locator('#btn-fullscreen')).toHaveAttribute('title', 'Fullscreen (⌃⌥G)');
  } finally {
    await host.stop();
  }
});

const it = test.extend({
  host: async ({}, use) => {
    const host = await new Host().start();
    await use(host);
    await host.stop();
  },
});

test.describe('a focused toolbar button', () => {
  const KEYS = ['ArrowLeft', 'ArrowUp', 'ArrowDown', 'Enter', 'Space'];
  const CODES = [0x7b, 0x7e, 0x7d, 0x24, 0x31];
  const press = async (page, host) => {
    await host.clearInput();
    for (const key of [...KEYS, 'KeyA']) await page.keyboard.press(key);
    await expect.poll(async () => (await host.input('keydown')).events.map((e) => e.keycode)).toContain(0);
    return (await host.input('keydown')).events.map((e) => e.keycode).filter((k) => k !== 0);
  };

  it('clicked, leaves every key to the computer', async ({ page, host }) => {
    await page.goto(host.url());
    await expectVideo(page);
    const audio = page.locator('#btn-audio');
    await audio.click();
    await expect(audio).toBeFocused();
    const state = await audio.getAttribute('class');
    expect(await press(page, host)).toEqual(CODES);
    expect(await press(page, host)).toEqual(CODES);
    expect(await audio.getAttribute('class'), 'Enter and Space did not press it').toBe(state);
  });

  it('reached with the keyboard, keeps the keys that work it until the screen is clicked', async ({ page, host }) => {
    await page.goto(host.url());
    await expectVideo(page);
    await page.keyboard.press('Shift');
    await page.evaluate(() => document.getElementById('btn-draw').focus());
    await host.clearInput();
    for (const key of ['ArrowUp', 'ArrowDown', 'KeyA']) await page.keyboard.press(key);
    await expect.poll(async () => (await host.input('keydown')).events.map((e) => e.keycode)).toEqual([0]);
    const box = await page.locator('#screens > [data-stream]').first().boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height * 0.8);
    expect(await press(page, host)).toEqual(CODES);
  });
});
