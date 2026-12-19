// Runs before the rest of the page has loaded: starts the worker, and has it open the
// connection to the host right away. The handshake is round trips on the network, and
// loading the page is this device's work, so the two go on side by side instead of one
// after the other. main.js picks the worker up from here once it runs.

/** What /config.json would answer: the host puts it in the page it serves. */
function pageConfig() {
  try {
    const meta = document.querySelector('meta[name="glass-config"]');
    return meta ? JSON.parse(meta.content) : undefined;
  } catch {
    return undefined;
  }
}

const stored = (key) => {
  try { return localStorage.getItem(key); } catch { return null; }
};

/** bench/ only: a shaper stands in front of the host's WebTransport port. */
export function withOverrides(config) {
  const port = Number(stored('glass.wtPort'));
  return config && port ? { ...config, wtPort: port } : config;
}

export const config = withOverrides(pageConfig());

/** Where a host's WebTransport listens (`machine` may carry its own port). */
export const wtUrl = (machine, port) => `https://${machine.includes(':') ? machine : `${machine}:${port}`}/`;

export const worker = new Worker(new URL('worker.js', import.meta.url), { type: 'module' });

// What the worker says before main.js is listening is kept for it, in order.
const early = [];
let handler;
worker.onmessage = (e) => {
  if (handler && !early.length) handler(e);
  else early.push(e);
};
/** main.js takes the worker's messages from here: those kept first, in a turn of their own. */
export function listen(onMessage) {
  setTimeout(() => {
    handler = onMessage;
    for (let e = early.shift(); e; e = early.shift()) handler(e);
  }, 0);
}

// Only this page's own host: a remote computer (#r=) or another machine picked from the
// list is reached another way, and main.js knows which.
const remote = new URLSearchParams(location.hash.slice(1)).has('r');
if (config?.wtPort && !remote && !stored('glass.machine') && typeof WebTransport !== 'undefined') {
  worker.postMessage({ type: 'preconnect', url: wtUrl(config.wtHost ?? location.hostname, config.wtPort), certHash: config.certHash });
}
