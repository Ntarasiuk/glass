// The web client for glassdesk.dev/app: public/app gets every file of ../web as it is, and a
// page that starts from three bundled ones instead of about 100. Those are under
// v/<version>/, named by what's in them, so a browser may keep them for good (src/index.js,
// and sw.js, which knows the same addresses from the hosts' own pages).
//
// What the page only loads later (the sound worklets, the terminal) keeps its plain address:
// a tab open since before a deploy still finds it.

import { cpSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join, resolve } from 'node:path';
import { build } from 'esbuild';

const UI = 'vendor/ui-sdk/web';
const UI_TAG = `  <script type="module" src="${UI}.js"></script>\n`;
const BOOT_TAG = '<script type="module" src="boot.js" async></script>';
const MAIN_TAG = '<script type="module" src="main.js"></script>';

/** The components whose tags the client uses: web.js would load each when it first appears. */
export function components(web) {
  const available = readdirSync(join(web, UI)).filter((f) => f.endsWith('.js')).map((f) => f.slice(0, -3));
  const sources = readdirSync(web).filter((f) => /\.(js|html)$/.test(f)).map((f) => readFileSync(join(web, f), 'utf8'));
  const tags = new Set(sources.join('\n').match(/(?<=[<'"`])ui-[a-z]+(-[a-z]+)*(?=[\s>'"`/])/g));
  const used = new Set();
  for (const tag of tags) {
    // The loader's own rule: the longest name the tag starts with, plural or not.
    const name = available
      .filter((n) => [n, n.replace(/s$/, '')].some((p) => tag === `ui-${p}` || tag.startsWith(`ui-${p}-`)))
      .sort((a, b) => b.length - a.length)[0];
    if (name) used.add(name);
  }
  return [...used].sort();
}

export async function buildViewer(web, out) {
  rmSync(out, { recursive: true, force: true });
  cpSync(web, out, { recursive: true });

  const bundle = async (entry, extra = {}) => {
    const result = await build({
      ...(entry.contents ? { stdin: { contents: entry.contents, resolveDir: resolve(web), sourcefile: 'page.js' } } : { entryPoints: [join(web, entry.name)] }),
      bundle: true,
      format: 'esm',
      target: ['es2022', 'chrome111', 'safari16.4', 'firefox115'],
      minify: true,
      sourcemap: 'linked',
      legalComments: 'eof',
      outfile: join(out, entry.name),
      write: false,
      logLevel: 'warning',
      ...extra,
    });
    return result.outputFiles.map((f) => [f.path.split(/[\\/]/).at(-1), f.text]);
  };
  // Not part of the bundle: boot.js runs first and is one module for both, and the rest is
  // loaded when it's needed.
  const apart = {
    name: 'apart',
    setup(b) {
      b.onResolve({ filter: /^\.\/boot\.js$/ }, () => ({ path: './boot.js', external: true }));
      b.onResolve({ filter: /^\.\/vendor\/[\w-]+\.mjs$/ }, (args) => (args.kind === 'dynamic-import' ? { path: `../../${args.path.slice(2)}`, external: true } : undefined));
      b.onLoad({ filter: /[\\/]main\.js$/ }, (args) => ({
        contents: readFileSync(args.path, 'utf8').replace(/new URL\('([\w-]+-worklet\.js)', import\.meta\.url\)/g, "new URL('../../$1', import.meta.url)"),
        loader: 'js',
      }));
    },
  };
  const ui = components(web).map((c) => `import './${UI}/${c}.js';`).join('\n');
  const files = (await Promise.all([
    bundle({ name: 'boot.js' }),
    bundle({ name: 'main.js', contents: `${ui}\nimport './main.js';` }, { plugins: [apart] }),
    bundle({ name: 'worker.js' }),
  ])).flat();

  const main = files.find(([name]) => name === 'main.js')[1];
  if (main.match(/\.\.\/\.\.\/[\w-]+-worklet\.js/g)?.length !== 2) throw new Error("the viewer's sound worklets aren't loaded the way site/viewer.mjs expects");

  // Digits only, as sw.js expects of a version.
  const hash = createHash('sha256');
  for (const [name, text] of files) hash.update(name).update(text);
  const version = String(hash.digest().readBigUInt64BE());
  const dir = join(out, 'v', version);
  mkdirSync(dir, { recursive: true });
  for (const [name, text] of files) writeFileSync(join(dir, name), text);

  let page = readFileSync(join(web, 'index.html'), 'utf8');
  const swap = (from, to) => {
    if (page.split(from).length !== 2) throw new Error(`web/index.html: expected one ${from.trim()}`);
    page = page.replace(from, () => to);
  };
  const preload = ['main.js', 'worker.js'].map((f) => `<link rel="modulepreload" href="v/${version}/${f}">`).join('\n  ');
  swap(BOOT_TAG, `${BOOT_TAG.replace('boot.js', `v/${version}/boot.js`)}\n  ${preload}`);
  swap(UI_TAG, '');
  swap(MAIN_TAG, MAIN_TAG.replace('main.js', `v/${version}/main.js`));
  writeFileSync(join(out, 'index.html'), page);
  return version;
}
