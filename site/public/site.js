// Shared by the site's pages: copy buttons, the feedback form and the glass.

// Each loads on its own: one that fails (a dropped connection, a browser too old for its syntax) must not
// take the copy buttons with it. Keep this file's own syntax old for the same reason (no ?. or ??).
const optional = (url) => import(url).catch((error) => { console.warn('not loaded', url, error); return {}; });
optional('/pane.js');
optional('/app/vendor/ui-sdk/web.js');

for (const block of document.querySelectorAll('.command')) {
  const button = block.querySelector('.copy');
  if (!button) continue;
  // The button's own click, not <ui-button>'s action: that only fires once the component has loaded.
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(block.dataset.copy);
      button.textContent = 'Copied';
      if (window.agentlens) window.agentlens.track('copy_command', { command: block.dataset.copy.slice(0, 100) });
    } catch {
      getSelection().selectAllChildren(block.querySelector('code'));
      button.textContent = 'Press ⌘C';
    }
    setTimeout(() => { button.textContent = 'Copy'; }, 1600);
  });
  // The command itself copies too (it's what people click), unless they're selecting part of it.
  const code = block.querySelector('code');
  if (code) code.addEventListener('click', () => { if (!String(getSelection())) button.click(); });
}

// A command on its own, without a button beside it.
for (const chip of document.querySelectorAll('code.chip')) {
  const command = chip.textContent;
  const copy = async () => {
    if (String(getSelection())) return;
    try {
      await navigator.clipboard.writeText(command);
    } catch {
      getSelection().selectAllChildren(chip);
      return;
    }
    if (window.agentlens) window.agentlens.track('copy_command', { command: command.slice(0, 100) });
    chip.classList.add('copied');
    setTimeout(() => chip.classList.remove('copied'), 1600);
  };
  chip.tabIndex = 0;
  chip.setAttribute('role', 'button');
  chip.setAttribute('aria-label', `Copy: ${command}`);
  chip.addEventListener('click', copy);
  chip.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    e.preventDefault();
    copy();
  });
}

// Mac/Linux or Windows commands: the switch flips them and remembers the choice.
for (const button of document.querySelectorAll('.os-switch')) {
  button.addEventListener('click', () => {
    const win = document.documentElement.classList.toggle('os-win');
    try { localStorage.setItem('glass-os', win ? 'win' : 'unix'); } catch {}
  });
}

const form = document.getElementById('feedback-form');
if (form) {
  const status = document.getElementById('fb-status');
  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    const data = Object.fromEntries(new FormData(form));
    status.className = 'form-status';
    status.textContent = 'Sending…';
    try {
      const res = await fetch('/api/feedback', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ ...data, source: 'web' }),
      });
      const body = await res.json().catch(() => ({}));
      if (!res.ok) throw new Error(body.error || 'Something went wrong. Try again in a moment.');
      form.reset();
      status.className = 'form-status ok';
      status.textContent = 'Thank you, we got it.';
    } catch (err) {
      status.className = 'form-status err';
      status.textContent = err.message;
    }
  });
}

// Glass surfaces: Glassy UI's grain, and its edge lens where the browser can run it.
const surfaces = document.querySelectorAll('.lg-glass-surface');
for (const surface of surfaces) {
  const noise = document.createElement('span');
  noise.className = 'lg-noise';
  noise.setAttribute('aria-hidden', 'true');
  surface.prepend(noise);
}
optional('/glassy/lens.js').then(({ lens }) => { if (lens) surfaces.forEach((surface) => lens(surface)); });
