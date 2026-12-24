// Opening a real lock screen with a passkey: the real host in a macOS VM you can throw away,
// set up and unlocked from its viewer in Chrome, whose stand-in authenticator checks the user
// as Face ID would. Not on a Mac you need: a mistake here can lock its keychain.
//
//   cargo build --profile ci -p glass-host
//   node tests/e2e/macos-vm/unlock.mjs <ssh destination> <address> <password> [ssh options…]
//
// The VM needs passwordless sudo, "require password immediately", its user at the desktop, and
// Accessibility and Screen Recording for /usr/libexec/sshd-keygen-wrapper.
//
// A screen that opens isn't enough: macOS can open it and leave the keychain and the user's
// keys closed. So each unlock is held to what the login window itself says of both, and to
// using a saved password and a key kept for an unlocked Mac.
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createSocket } from 'node:dgram';
import { mkdtempSync, rmSync } from 'node:fs';
import { connect, createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const [dest, address, password, ...options] = process.argv.slice(2);
const HTTP = 9123, WT = 9124;
const DIR = 'glass-unlock-vm';
// Long, and not all of it on a keyboard.
const HARD_PASSWORD = 'pässwörd-ñ€-"quoted"-\\back\'s & 50+ characters long!!';

const quote = (s) => `'${s.replaceAll("'", "'\\''")}'`;
const gui = 'gui() { sudo launchctl asuser $(id -u) sudo -u $(id -un) "$@"; };';
function guest(command, { fails = false } = {}) {
  const r = spawnSync('ssh', [...options, dest, `cd ${DIR}; ${gui} ${command}`], { encoding: 'utf8' });
  if (r.status && !fails) throw new Error(`${command}: ${r.stderr}${r.stdout}`);
  return r.stdout.trim();
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const locked = () => guest(`ioreg -n Root -d1 | grep -c '"IOConsoleLocked" = Yes' || true`) === '1';
const keybag = () => guest('gui ./screen keybag'); // 0 open, 1 closed
async function until(yes, ms, what) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) if (await yes()) return;
  throw new Error(`not so: ${what}`);
}
let failed = false;
function check(what, ok, more = '') {
  failed ||= !ok;
  console.log(`${ok ? 'ok   ' : 'FAIL '} ${what}${more && ` (${more})`}`);
}

// Passkeys need https or localhost, so the VM's ports appear here.
for (const host of ['127.0.0.1', '::1']) {
  createServer((c) => { const s = connect(HTTP, address); c.pipe(s).pipe(c); c.on('error', () => s.destroy()); s.on('error', () => c.destroy()); }).listen(HTTP, host);
  const udp = createSocket(host === '::1' ? 'udp6' : 'udp4');
  const flows = new Map();
  udp.on('message', (m, from) => {
    let s = flows.get(from.port);
    if (!s) {
      flows.set(from.port, (s = createSocket('udp4')));
      s.on('message', (back) => udp.send(back, from.port, from.address));
    }
    s.send(m, WT, address);
  });
  udp.bind(WT, host);
}

const here = fileURLToPath(new URL('.', import.meta.url));
const repo = join(here, '../../..');
const out = mkdtempSync(join(tmpdir(), 'glass-unlock-vm-'));
execFileSync('clang', ['-Wall', '-framework', 'ApplicationServices', '-o', join(out, 'screen'), join(here, 'screen.c')]);
execFileSync('swiftc', ['-O', '-target', 'arm64-apple-macos14', '-o', join(out, 'sepkey'), join(here, 'sepkey.swift')]);
spawnSync('ssh', [...options, dest, `pkill -x glass-host; rm -rf ${DIR}; mkdir -p ${DIR}/host/bin ${DIR}/host/share/glass`]);
function send(dir, files, to) {
  const tar = spawnSync('tar', ['-C', dir, '-cf', '-', ...files], { maxBuffer: 1 << 30 });
  execFileSync('ssh', [...options, dest, `tar -C ${DIR}/${to} -xf -`], { input: tar.stdout });
}
send(out, ['screen', 'sepkey'], '.');
send(join(repo, 'target/ci'), ['glass-host'], 'host/bin');
send(repo, ['web'], 'host/share/glass');
rmSync(out, { recursive: true });

let host;
async function start() {
  host = spawn('ssh', [...options, dest, `cd ${DIR}; ${gui} gui env GLASS_NO_MENUBAR=1 GLASS_CONFIG_DIR=$PWD/host/config ./host/bin/glass-host --http-port ${HTTP} --wt-port ${WT} --log-dir host/logs >> host/out 2>&1`], { stdio: 'ignore' });
  await until(() => fetch(`http://localhost:${HTTP}/config.json`).then((r) => r.ok, () => false), 20_000, 'the host is up');
}

let now = password; // the VM user's
/** As System Settings does: the login keychain's too, which sysadminctl leaves as it was. */
function setPassword(to) {
  guest(`gui security set-keychain-password -o ${quote(now)} -p ${quote(to)} ~/Library/Keychains/login.keychain-db`);
  const old = now;
  now = to;
  guest(`sysadminctl -oldPassword ${quote(old)} -newPassword ${quote(to)} 2>&1; dscl . -authonly $(id -un) ${quote(to)}`);
}
async function typeIt() {
  guest(`caffeinate -u -t 1 & gui ./screen type ${quote(now)}`);
  await until(() => !locked(), 8000, 'the password typed by hand opens it');
}

if (locked()) await typeIt();
await start();
const browser = await chromium.launch({ channel: 'chrome' });
try {
  const page = await browser.newPage();
  page.setDefaultTimeout(15_000);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', ctap2Version: 'ctap2_1', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, hasPrf: true } });
  await page.goto(`http://localhost:${HTTP}/#t=${guest('cat host/config/token')}`);

  const dialog = page.getByRole('dialog', { name: /with a passkey/ });
  const toast = (hasText) => page.locator('.toast:not([data-ending-style])', { hasText });
  const button = toast('is locked').getByRole('button', { name: 'Unlock' });
  const enter = async (text) => {
    await dialog.locator('input').fill(text);
    await dialog.getByRole('button', { name: 'Save passkey' }).click();
  };
  const menu = async () => {
    await page.click('#btn-more');
    await page.getByRole('menuitem', { name: 'Passkey unlock' }).click();
  };
  const setUp = async () => {
    await menu();
    await enter(now);
    await toast('Passkey unlock is on').waitFor();
    await dialog.waitFor({ state: 'detached' });
  };
  const lock = async () => {
    await sleep(700);
    guest('gui ./screen lock');
    await until(locked, 5000, 'it locks');
    await button.waitFor();
  };
  /** Opens it with the passkey, and sees that macOS opened the rest as well. */
  async function opens(what) {
    if (!locked()) throw new Error("it isn't locked");
    const at = guest("date '+%F %T'");
    const began = Date.now();
    await button.click();
    await until(() => !locked(), 10_000, `opened ${what}`);
    const took = `${Date.now() - began} ms`;
    await sleep(500);
    const said = guest(`/usr/bin/log show --start "${at}" --info --debug --style compact --predicate 'process == "loginwindow" AND (eventMessage CONTAINS "SecKeychainLogin" OR eventMessage CONTAINS "unlockKeybagForScreenLock")'`);
    const keychain = /SecKeychainLogin (?:result|failed): (-?\d+, .*supplied)/.exec(said)?.[1];
    const keys = /unlockKeybagForScreenLock.*returning: (\d)/.exec(said)?.[1];
    const uses = [`keychain ${keychain}`, `keys ${keys}`, `keybag ${keybag()}`, guest('gui ./sepkey use sep').slice(0, 40), `saved password: ${guest('gui security find-generic-password -s glass-unlock-vm -w 2>&1', { fails: true })}`];
    check(`opens ${what}, keychain and keys too`, uses.join() === 'keychain 0, password was supplied,keys 1,keybag 0,usable,saved password: kept', `${took}; ${uses.join(', ')}`);
    await button.waitFor({ state: 'detached' });
  }

  guest('gui ./sepkey make sep; security delete-generic-password -s glass-unlock-vm; gui security add-generic-password -a me -s glass-unlock-vm -w kept', { fails: true });

  // Setting it up.
  await menu();
  await enter('not it');
  await dialog.getByText('Wrong password').waitFor();
  check('a wrong password isn’t kept', guest('ls host/config/unlock.json 2>/dev/null || echo none') === 'none');
  await enter(now);
  await toast('Passkey unlock is on').waitFor();
  check('the password is kept, but not readable, in a file of the user’s own', guest(`stat -f %Lp host/config/unlock.json; grep -cF ${quote(now)} host/config/unlock.json || true`) === '600\n0');

  // Unlocking.
  await lock();
  await opens('just after locking');
  await lock();
  await until(() => keybag() === '1', 25_000, 'macOS closes the keys a while after locking');
  await opens('once macOS has closed the user’s keys');
  await lock();
  guest('caffeinate -u -t 1 & gui ./screen text leftover; sleep .3; pmset displaysleepnow; sleep 1.5');
  await opens('with the display asleep, and something typed already');

  // After Glass restarts.
  guest('pkill -x glass-host', { fails: true });
  await sleep(500);
  await start();
  await page.reload();
  await lock();
  await opens('after Glass restarted');

  // The password changes, to a hard one.
  setPassword(HARD_PASSWORD);
  await lock();
  const at = guest("date '+%F %T'");
  await button.click();
  await toast('password changed').waitFor();
  const tries = guest(`/usr/bin/log show --start "${at}" --info --debug --style compact --predicate 'process == "loginwindow" AND eventMessage CONTAINS "SecKeychainLogin"' | grep -c SecKeychainLogin || true`);
  check('an old password isn’t tried at the lock screen, and is forgotten', locked() && tries === '0' && guest('ls host/config/unlock.json 2>/dev/null || echo none') === 'none');
  await typeIt();
  await setUp();
  await lock();
  await opens('with a long password, not all of it on the keyboard');

  // Off.
  guest('GLASS_CONFIG_DIR=$PWD/host/config ./host/bin/glass-host unlock off');
  await sleep(700);
  guest('gui ./screen lock');
  await sleep(3000);
  check('turned off, nothing is offered or kept', !(await button.isVisible()) && guest('ls host/config/unlock.json 2>/dev/null || echo none') === 'none');
  await typeIt();
  console.log(guest(`grep -h unlock host/out host/logs/*.log | sort -u | sed 's/\\x1b\\[[0-9;]*m//g' | tail -8`));
  check('no log has the password', guest(`grep -rlF -e ${quote(password.length > 5 ? password : HARD_PASSWORD)} -e ${quote(HARD_PASSWORD)} host/out host/logs || true`) === '');
} catch (e) {
  await browser.contexts()[0]?.pages()[0]?.screenshot({ path: join(tmpdir(), 'glass-unlock-vm.png') }).catch(() => {});
  console.log(guest('tail -15 host/out'));
  console.log(e);
  failed = true;
} finally {
  await browser.close();
  if (locked()) await typeIt().catch((e) => console.log(e.message));
  if (now !== password) setPassword(password);
  guest(`pkill -x glass-host; security delete-generic-password -s glass-unlock-vm; cd; rm -rf ${DIR}`, { fails: true });
  host?.kill();
  setTimeout(() => process.exit(failed ? 1 : 0), 200);
}
