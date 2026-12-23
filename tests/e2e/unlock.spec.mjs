// Opening the Mac's lock screen with a passkey. Test mode's Mac locks with /test/locked and
// makes the real checks on what the browser signs (crates/glass-unlock); its password dialog
// always says yes. Chrome's virtual authenticator stands in for Face ID.

import { Host, expectVideo, test, expect } from './harness.mjs';

const it = test.extend({
  host: async ({}, use) => {
    const host = await new Host().start();
    await use(host);
    await host.stop();
  },
});

const post = (host, path) => fetch(`${host.base}${path}`, { method: 'POST' });
const records = async (host, kind) => (await host.get(`/test/records?kind=${kind}`)).records;
const unlock = (page) => locked(page).getByRole('button', { name: 'Unlock' }).click();
const locked = (page) => page.locator('.toast:not([data-ending-style])', { hasText: 'is locked' });

async function open(browser, url) {
  const context = await browser.newContext();
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', {
    options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true },
  });
  await page.goto(url);
  await expectVideo(page);
  return { page, cdp, authenticatorId };
}

async function setUp(page) {
  await page.click('#btn-more');
  await page.getByRole('menuitem', { name: 'Passkey unlock' }).click();
  await expect(page.getByRole('alertdialog')).toContainText('some saved passwords');
  await page.getByRole('button', { name: 'Save passkey' }).click();
  await expect(page.locator('.toast', { hasText: 'Passkey unlock is on' })).toBeVisible();
  await expect(page.locator('.toast:not([data-ending-style])', { hasText: 'Type the password' })).toHaveCount(0);
}

it('the owner sets up a passkey, and it opens the lock screen', async ({ browser, host }) => {
  const { page, cdp, authenticatorId } = await open(browser, host.url());
  // Nothing to offer until it's set up.
  await post(host, '/test/locked?on=true');
  await page.waitForTimeout(1500);
  await expect(locked(page)).toHaveCount(0);

  // Set up while it's locked: offered straight away.
  await setUp(page);
  expect(await records(host, 'unlock-setup')).toEqual(['setup']);
  await unlock(page);
  await expect.poll(() => records(host, 'unlock')).toHaveLength(1);
  await expect(locked(page)).toHaveCount(0);
  await expect(page.locator('.toast', { hasText: 'except some saved passwords' })).toBeVisible();
  const { credentials } = await cdp.send('WebAuthn.getCredentials', { authenticatorId });
  expect(await records(host, 'unlock')).toEqual([Buffer.from(credentials[0].credentialId, 'base64').toString('base64url')]);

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
  await expect.poll(() => records(host, 'unlock')).toHaveLength(2);
});

it('a passkey that fails to check who you are, or is cancelled, opens nothing', async ({ browser, host }) => {
  const { page, cdp, authenticatorId } = await open(browser, host.url());
  await setUp(page);
  await post(host, '/test/locked?on=true');
  await expect(locked(page)).toBeVisible();

  await cdp.send('WebAuthn.setUserVerified', { authenticatorId, isUserVerified: false });
  await unlock(page);
  await expect(locked(page)).toBeVisible();
  expect(await records(host, 'unlock')).toEqual([]);

  // Another passkey answering in its place: the host turns it down, and asks again.
  await cdp.send('WebAuthn.setUserVerified', { authenticatorId, isUserVerified: true });
  await page.evaluate(() => {
    const get = navigator.credentials.get.bind(navigator.credentials);
    navigator.credentials.get = async (o) => {
      navigator.credentials.get = get;
      const other = crypto.getRandomValues(new Uint8Array(32));
      return get({ publicKey: { ...o.publicKey, challenge: other } });
    };
  });
  await unlock(page);
  await expect(page.locator('.toast', { hasText: "Couldn't unlock: the passkey signed something else" })).toBeVisible();
  expect(await records(host, 'unlock')).toEqual([]);
  await unlock(page);
  await expect.poll(() => records(host, 'unlock')).toHaveLength(1);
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
