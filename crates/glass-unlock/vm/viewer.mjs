// The whole thing: the real Glass host in the VM, set up and unlocked from its viewer in
// Chrome, whose stand-in authenticator checks the user as Face ID would. After test.sh, which
// says what the VM needs and leaves `screen` there. Build first:
//
//   cargo build --profile ci -p glass-host -p glass-unlock
//   PLAYWRIGHT=<playwright's folder> node vm/viewer.mjs <ssh-destination> <address> <password> [ssh options…]
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createSocket } from 'node:dgram';
import { createRequire } from 'node:module';
import { connect, createServer } from 'node:net';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT ?? 'playwright');
const [dest, address, password, ...options] = process.argv.slice(2);
const HTTP = 9123, WT = 9124;
const gui = 'gui() { sudo launchctl asuser $(id -u) sudo -u $(id -un) "$@"; };';
const guest = (command) => {
  const r = spawnSync('ssh', [...options, dest, `cd glass-unlock-test; ${gui} ${command}`], { encoding: 'utf8' });
  if (r.status) throw new Error(`${command}: ${r.stderr}${r.stdout}`);
  return r.stdout.trim();
};
const locked = () => guest(`ioreg -n Root -d1 | grep -c '"IOConsoleLocked" = Yes' || true`) === '1';
const until = async (what, yes, ms = 10_000) => {
  for (const end = Date.now() + ms; Date.now() < end; await new Promise((r) => setTimeout(r, 100))) if (await yes()) return console.log('ok   ', what);
  throw new Error(`not so: ${what}`);
};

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

// Laid out as the installer does.
const repo = fileURLToPath(new URL('../../../', import.meta.url));
guest('pkill -x glass-host; sudo ./glass-unlock uninstall; rm -rf host; mkdir -p host/bin host/share/glass');
execFileSync('scp', ['-q', ...options, `${repo}target/ci/glass-host`, `${dest}:glass-unlock-test/host/bin/`]);
execFileSync('scp', ['-qr', ...options, `${repo}target/ci/glass-unlock`, `${repo}web`, `${dest}:glass-unlock-test/host/share/glass/`]);
const host = spawn('ssh', [...options, dest, `cd glass-unlock-test; ${gui} gui env GLASS_NO_MENUBAR=1 GLASS_CONFIG_DIR=$PWD/host/config ./host/bin/glass-host --http-port ${HTTP} --wt-port ${WT} --log-dir host/logs > host/out 2>&1`], { stdio: 'ignore' });
const browser = await chromium.launch({ channel: 'chrome' });
try {
  await until('the host is up', () => fetch(`http://localhost:${HTTP}/config.json`).then((r) => r.ok, () => false), 20_000);
  const token = guest('cat host/config/token');
  const page = await browser.newPage();
  page.setDefaultTimeout(15_000);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('WebAuthn.enable');
  await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true } });
  await page.goto(`http://localhost:${HTTP}/#t=${token}`);

  await page.click('#btn-more');
  await page.getByRole('menuitem', { name: 'Passkey unlock' }).click();
  await page.getByRole('button', { name: 'Save passkey' }).click();
  await until('the Mac asks for its password', () => guest('pgrep -x SecurityAgent || true') !== '');
  await page.waitForTimeout(2000);
  await page.mouse.click(640, 340); // its password field, in the middle of a 1280×800 screen
  await page.keyboard.type(password, { delay: 60 });
  await page.keyboard.press('Enter');
  await page.locator('.toast', { hasText: 'Passkey unlock is on' }).waitFor();
  console.log('ok    typed through the viewer, and the passkey is pinned');

  for (const wait of [1000, 15_000, 70_000].slice(0, Number(process.env.ROUNDS ?? 3))) {
    guest('sleep 1; gui ./screen lock');
    const button = page.locator('.toast:not([data-ending-style])', { hasText: 'is locked' }).getByRole('button', { name: 'Unlock' });
    await button.waitFor();
    await page.waitForTimeout(wait);
    if (!locked()) throw new Error("it isn't locked");
    const began = Date.now();
    await button.click();
    await until(`opened, ${wait / 1000} s after locking`, () => !locked());
    console.log(`      in ${Date.now() - began} ms, SSH included`);
    await button.waitFor({ state: 'detached' });
  }
  console.log(guest(`grep -h 'unlock' host/out host/logs/*.log | sort -u | sed 's/\\x1b\\[[0-9;]*m//g' | tail -8`));
} catch (e) {
  await browser.contexts()[0]?.pages()[0]?.screenshot({ path: '/tmp/glass-unlock-viewer.png' }).catch(() => {});
  console.log(guest('tail -15 host/out'));
  throw e;
} finally {
  await browser.close();
  guest('pkill -x glass-host; sudo ./glass-unlock uninstall; rm -rf host');
  host.kill();
  setTimeout(() => process.exit(), 200);
}
