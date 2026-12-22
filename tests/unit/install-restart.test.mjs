// install.sh restarting the Mac service after an update, with launchctl and the download faked.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

const INSTALL = fileURLToPath(new URL('../../site/public/install.sh', import.meta.url));
const skip = process.platform === 'win32';

// State files: loaded, pid. MODE: ok | refused (needs registering again) | broken | crash.
const LAUNCHCTL = `#!/bin/sh
cd "$FAKE"
echo "$1" >> calls
case "$1" in
  print)
    [ -f loaded ] || exit 113
    if [ -s pid ]; then
      printf 'job = {\\n\\tstate = running\\n\\tpid = %s\\n\\t\\tstate = active\\n}\\n' "$(cat pid)"
      [ "$MODE" = crash ] && [ "$(cat pid)" != 100 ] && echo $(($(cat pid) + 1)) > pid
    else
      printf 'job = {\\n\\tstate = spawn scheduled\\n\\t\\tstate = active\\n}\\n'
    fi ;;
  kickstart)
    [ -f loaded ] || exit 113
    case "$MODE" in
      ok|crash) echo 200 > pid ;;
      refused) [ -f fresh ] && echo 300 > pid || : > pid ;;
      broken) : > pid ;;
    esac ;;
  bootout) rm -f loaded; : > pid ;;
  bootstrap)
    # Still letting go of the old one the first time.
    [ -f busy ] || { touch busy; exit 5; }
    touch loaded fresh ;;
esac
exit 0
`;

function update(mode, { loaded = true, wontRun = false, chips = ['universal'], uname = 'arm64', arm64 = true } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'glass-install-'));
  try {
    const sh = (path, body) => { writeFileSync(path, body); chmodSync(path, 0o755); };
    const glass = (v) => `#!/bin/sh\n[ "$1" = --version ] && echo "glass ${v}"\nexit 0\n`;
    const [home, bin, fake, rel] = ['home', 'bin', 'fake', 'site/releases'].map((d) => join(dir, d));
    for (const d of [join(home, '.glass/bin'), join(home, 'Library/LaunchAgents'), bin, fake, rel, join(dir, 'glass/bin')]) mkdirSync(d, { recursive: true });
    sh(join(home, '.glass/bin/glass'), glass('1.0.0'));
    sh(join(dir, 'glass/bin/glass'), wontRun ? '#!/bin/sh\necho "libpipewire-0.3.so.0: cannot open shared object file" >&2\nexit 127\n' : glass('1.1.0'));
    writeFileSync(join(home, 'Library/LaunchAgents/dev.glassdesk.host.plist'), '');
    for (const chip of chips) {
      const tar = join(rel, `glass-latest-darwin-${chip}.tar.gz`);
      writeFileSync(join(dir, 'glass/chip'), chip);
      execFileSync('tar', ['-czf', tar, '-C', dir, 'glass']);
      writeFileSync(`${tar}.sha256`, `${createHash('sha256').update(readFileSync(tar)).digest('hex')}  x\n`);
    }
    sh(join(bin, 'launchctl'), LAUNCHCTL);
    sh(join(bin, 'uname'), `#!/bin/sh\n[ "$1" = -m ] && echo ${uname} || echo Darwin\n`);
    sh(join(bin, 'sysctl'), arm64 ? '#!/bin/sh\necho 1\n' : '#!/bin/sh\necho "unknown oid" >&2\nexit 1\n');
    sh(join(bin, 'sw_vers'), '#!/bin/sh\necho 15.0\n');
    sh(join(bin, 'sleep'), '#!/bin/sh\n');
    if (loaded) { writeFileSync(join(fake, 'loaded'), ''); writeFileSync(join(fake, 'pid'), '100\n'); }
    const r = spawnSync('sh', [INSTALL], {
      encoding: 'utf8',
      env: { HOME: home, SHELL: '/bin/zsh', PATH: `${bin}:${process.env.PATH}`, GLASS_BASE: pathToFileURL(join(dir, 'site')).href.replace(/\/$/, ''), FAKE: fake, MODE: mode },
    });
    const calls = existsSync(join(fake, 'calls')) ? readFileSync(join(fake, 'calls'), 'utf8').split('\n') : [];
    return { code: r.status, out: r.stdout + r.stderr, calls, installed: spawnSync(join(home, '.glass/bin/glass'), ['--version'], { encoding: 'utf8' }).stdout.trim(), chip: existsSync(join(home, '.glass/chip')) ? readFileSync(join(home, '.glass/chip'), 'utf8') : undefined };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('an update restarts the service and leaves its registration alone', { skip }, () => {
  const { code, out, calls } = update('ok');
  assert.equal(code, 0, out);
  assert.match(out, /Updated Glass 1\.0\.0 → 1\.1\.0[\s\S]*Restarted the Glass service[\s\S]*up to date and running/);
  assert.ok(!calls.includes('bootout'));
});

test('a service macOS refuses to start is registered again', { skip }, () => {
  const { code, out, calls } = update('refused');
  assert.equal(code, 0, out);
  assert.ok(calls.includes('bootout') && calls.includes('bootstrap'));
  assert.match(out, /registering it again[\s\S]*Restarted the Glass service[\s\S]*up to date and running/);
});

for (const mode of ['broken', 'crash']) {
  test(`an update never says a service that won't stay up is running (${mode})`, { skip }, () => {
    const { code, out } = update(mode);
    assert.equal(code, 1, out);
    assert.match(out, /1\.1\.0 is installed, but its service isn't running/);
    assert.doesNotMatch(out, /Restarted|up to date and running/);
  });
}

test('a service that was turned off is left off, and the update says so', { skip }, () => {
  const { code, out, calls } = update('ok', { loaded: false });
  assert.equal(code, 1, out);
  assert.ok(!calls.includes('bootstrap') && !calls.includes('kickstart'));
  assert.match(out, /isn't running/);
});

for (const works of [true, false]) {
  test(`on Linux without systemd, an update restarts the supervisor (${works ? 'and says so' : 'and says if it fails'})`, { skip }, () => {
    const dir = mkdtempSync(join(tmpdir(), 'glass-install-'));
    try {
      const sh = (path, body) => { writeFileSync(path, body); chmodSync(path, 0o755); };
      const glass = (v) => `#!/bin/sh\n[ "$1" = --version ] && echo "glass ${v}"\n[ "$1" = restart ] && { echo restart >> "$HOME/calls"; exit ${works ? 0 : 1}; }\nexit 0\n`;
      const [home, bin, rel] = ['home', 'bin', 'site/releases'].map((d) => join(dir, d));
      for (const d of [join(home, '.glass/bin'), join(home, '.config/autostart'), bin, rel, join(dir, 'glass/bin')]) mkdirSync(d, { recursive: true });
      sh(join(home, '.glass/bin/glass'), glass('1.0.0'));
      sh(join(dir, 'glass/bin/glass'), glass('1.1.0'));
      writeFileSync(join(home, '.config/autostart/glass.desktop'), `[Desktop Entry]\nExec="${home}/.glass/bin/glass" supervise\n`);
      const tar = join(rel, 'glass-latest-linux-x86_64.tar.gz');
      execFileSync('tar', ['-czf', tar, '-C', dir, 'glass']);
      writeFileSync(`${tar}.sha256`, `${createHash('sha256').update(readFileSync(tar)).digest('hex')}  x\n`);
      sh(join(bin, 'uname'), '#!/bin/sh\n[ "$1" = -m ] && echo x86_64 || echo Linux\n');
      const r = spawnSync('sh', [INSTALL], {
        encoding: 'utf8',
        env: { HOME: home, SHELL: '/bin/bash', PATH: `${bin}:${process.env.PATH}`, GLASS_BASE: pathToFileURL(join(dir, 'site')).href.replace(/\/$/, '') },
      });
      const out = r.stdout + r.stderr;
      assert.equal(r.status, works ? 0 : 1, out);
      assert.equal(readFileSync(join(home, 'calls'), 'utf8'), 'restart\n');
      assert.match(out, works ? /Restarted the Glass service[\s\S]*up to date and running/ : /isn't running/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
}

test('a new version that can\'t start here leaves the one that works alone', { skip }, () => {
  const { code, out, calls, installed } = update('ok', { wontRun: true });
  assert.equal(code, 1, out);
  assert.match(out, /libpipewire-0\.3\.so\.0[\s\S]*nothing was changed: you still have 1\.0\.0/);
  assert.equal(installed, 'glass 1.0.0');
  assert.deepEqual(calls, [], 'the service is left running');
});

test('a Mac downloads the build for its own chip, also when Rosetta hides it', { skip }, () => {
  const chips = ['universal', 'arm64', 'x86_64'];
  assert.equal(update('ok', { chips }).chip, 'arm64');
  assert.equal(update('ok', { chips, uname: 'x86_64' }).chip, 'arm64');
  assert.equal(update('ok', { chips, uname: 'x86_64', arm64: false }).chip, 'x86_64');
});

test('a release without one build per chip installs the universal one', { skip }, () => {
  const { code, chip, out } = update('ok', { chips: ['universal'] });
  assert.equal(code, 0, out);
  assert.equal(chip, 'universal');
});
