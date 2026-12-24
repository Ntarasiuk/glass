// Opening the Mac's lock screen with a passkey. Test mode's Mac locks with /test/locked, and
// has the password given to /test/password; the checks on what the browser signs, and the
// keeping of the password, are the real ones. Chrome's virtual authenticator stands in for
// Face ID. (On a real lock screen: macos-vm/.)

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { Host, expectVideo, test, expect } from './harness.mjs';

const PASSWORD = 'correct “horse” 3€';

const it = test.extend({
  host: async ({}, use) => {
    const host = await new Host().start();
    await post(host, `/test/password?is=${encodeURIComponent(PASSWORD)}`);
    await use(host);
    await host.stop();
  },
});

const post = (host, path) => fetch(`${host.base}${path}`, { method: 'POST' });
const unlocks = async (host) => (await host.get('/test/records?kind=unlock')).records.length;
const unlock = (page) => locked(page).getByRole('button', { name: 'Unlock' }).click();
const locked = (page) => page.locator('.toast:not([data-ending-style])', { hasText: 'is locked' });
const toast = (page, hasText) => page.locator('.toast:not([data-ending-style])', { hasText });
const dialog = (page) => page.getByRole('dialog', { name: /with a passkey/ });

async function open(browser, url, { hasPrf = true } = {}) {
  const context = await browser.newContext();
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, hasPrf },
  });
  const passkeys = async () => (await cdp.send('WebAuthn.getCredentials', { authenticatorId })).credentials;
  await page.goto(url);
  await expectVideo(page);
  return { page, cdp, authenticatorId, passkeys };
}

async function ask(page) {
  await page.click('#btn-more');
  await page.getByRole('menuitem', { name: 'Passkey unlock' }).click();
  await expect(dialog(page)).toBeVisible();
}

async function enter(page, password) {
  await dialog(page).locator('input').fill(password);
  await dialog(page).getByRole('button', { name: /Save passkey|Continue/ }).click();
}

async function setUp(page) {
  await ask(page);
  await enter(page, PASSWORD);
  await expect(toast(page, 'Passkey unlock is on')).toBeVisible();
  await expect(dialog(page)).toHaveCount(0);
}

it('the owner sets up a passkey, and it opens the lock screen', async ({ browser, host }) => {
  const { page, passkeys } = await open(browser, host.url());
  // Nothing to offer until it's set up.
  await post(host, '/test/locked?on=true');
  await page.waitForTimeout(1500);
  await expect(locked(page)).toHaveCount(0);

  // Set up while it's locked: offered straight away. A wrong password makes no second passkey.
  await ask(page);
  await enter(page, 'wrong');
  await expect(dialog(page)).toContainText('Wrong password');
  await expect(dialog(page).locator('input')).toBeFocused();
  await expect(dialog(page).locator('input')).toHaveValue('');
  await enter(page, PASSWORD);
  await expect(toast(page, 'Passkey unlock is on')).toBeVisible();
  await expect(dialog(page)).toHaveCount(0);
  expect(await passkeys()).toHaveLength(1);
  // None of what was typed went to the computer's own keyboard, and it isn't kept as it is.
  expect((await host.get('/test/input')).events.filter((e) => /key|text/i.test(JSON.stringify(e)))).toEqual([]);
  const kept = readFileSync(join(host.configDir, 'unlock.json'), 'utf8');
  expect(JSON.parse(kept)).toHaveLength(1);
  expect(kept).not.toContain('horse');

  await unlock(page);
  await expect.poll(() => unlocks(host)).toBe(1);
  await expect(locked(page)).toHaveCount(0);

  // Unlocked at the Mac: the offer goes away by itself, from the menu too.
  await post(host, '/test/locked?on=true');
  await expect(locked(page)).toBeVisible();
  await page.click('#btn-more');
  await expect(page.getByRole('menuitem', { name: /^Unlock/ })).toBeVisible();
  await post(host, '/test/locked?on=false');
  await expect(locked(page)).toHaveCount(0);
  await expect(page.getByRole('menuitem', { name: /^Unlock/ })).toHaveCount(0);
  await page.keyboard.press('Escape');

  // Someone who joins while it's locked is offered it too.
  await post(host, '/test/locked?on=true');
  await expect(locked(page)).toBeVisible();
  await page.reload();
  await expectVideo(page);
  await unlock(page);
  await expect.poll(() => unlocks(host)).toBe(2);
});

it('a passkey that fails to check who you are, or is cancelled, opens nothing', async ({ browser, host }) => {
  const { page, cdp, authenticatorId } = await open(browser, host.url());
  await setUp(page);
  await post(host, '/test/locked?on=true');
  await expect(locked(page)).toBeVisible();

  // An answer to something else, or with another computer's secret: turned down, and asked again.
  const swap = (change) => page.evaluate((change) => {
    const get = navigator.credentials.get.bind(navigator.credentials);
    navigator.credentials.get = async (o) => {
      navigator.credentials.get = get;
      const other = crypto.getRandomValues(new Uint8Array(32));
      return get({ publicKey: { ...o.publicKey, ...(change === 'challenge' ? { challenge: other } : { extensions: { prf: { eval: { first: other } } } }) } });
    };
  }, change);
  for (const [change, said] of [['challenge', 'the passkey signed something else'], ['secret', 'doesn’t open the saved password']]) {
    await swap(change);
    await unlock(page);
    await expect(toast(page, said)).toBeVisible();
    expect(await unlocks(host)).toBe(0);
  }
  await unlock(page);
  await expect.poll(() => unlocks(host)).toBe(1);

  // Last: Chrome uses up this authenticator's tries at checking who you are.
  await cdp.send('WebAuthn.setUserVerified', { authenticatorId, isUserVerified: false });
  await post(host, '/test/locked?on=true');
  await unlock(page);
  await page.waitForTimeout(1000);
  await expect(locked(page)).toBeVisible();
  expect(await unlocks(host)).toBe(1);
});

it('once the Mac’s password changes, it’s set up again', async ({ browser, host }) => {
  const { page } = await open(browser, host.url());
  await setUp(page);
  await post(host, '/test/password?is=new');
  await post(host, '/test/locked?on=true');
  await unlock(page);
  await expect(toast(page, 'password changed')).toBeVisible();
  await expect(locked(page)).toHaveCount(0);
  expect(await unlocks(host)).toBe(0);
  await ask(page);
  await enter(page, 'new');
  await expect(toast(page, 'Passkey unlock is on')).toBeVisible();
  await unlock(page);
  await expect.poll(() => unlocks(host)).toBe(1);
});

it('a passkey with no secret of its own can’t be used', async ({ browser, host }) => {
  const { page } = await open(browser, host.url(), { hasPrf: false });
  await ask(page);
  await enter(page, PASSWORD);
  await expect(dialog(page)).toContainText('can’t do it');
  await dialog(page).getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog(page)).toHaveCount(0);
  await post(host, '/test/locked?on=true');
  await page.waitForTimeout(1500);
  await expect(locked(page)).toHaveCount(0);
});

it('a guest can’t set it up, and one who only watches isn’t asked', async ({ browser, host }) => {
  const owner = await open(browser, host.url());
  await setUp(owner.page);
  const link = (...how) => `${host.base}/#l=${JSON.parse(host.cli('link', '--tailnet', '--json', '--for', '1h', ...how)).url.match(/#l=([0-9a-f]{32})$/)[1]}`;
  const guest = await open(browser, link());
  const watcher = await open(browser, link('--view-only'));
  await guest.page.click('#btn-more');
  await expect(guest.page.getByRole('menuitem', { name: 'Passkey unlock' })).toHaveCount(0);
  await guest.page.keyboard.press('Escape');

  await post(host, '/test/locked?on=true');
  // The passkey is what counts, so a guest who may type is asked (and here has none).
  await expect(locked(guest.page)).toBeVisible();
  await expect(locked(watcher.page)).toHaveCount(0);
});
