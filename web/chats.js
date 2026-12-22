// Chats with Claude Code or Codex on the host (owner only): the computer's own `claude` or
// `codex`, signed in with its own account, run headless there. A chat belongs to the computer, so it goes
// on when this viewer leaves, and its questions (may it run this? edit that?) come here
// as cards. Messages travel over the control stream ({t: 'chats', op}).

import { onPress, setPressed } from './ui.js';

const $ = (id) => document.getElementById(id);

// [mode, what it means, its short name in a chat]
const MODES = [
  ['default', 'Ask before acting', 'Ask'],
  ['auto', 'Auto (asks only when risky)', 'Auto'],
  ['acceptEdits', 'Accept edits, ask for the rest', 'Accept edits'],
  ['plan', 'Plan only', 'Plan'],
  ['bypassPermissions', 'Full access (never asks)', 'Full access'],
];
// The same choices, in what they mean to Codex.
const CODEX_MODES = [
  ['default', 'Ask before acting', 'Ask'],
  ['auto', 'Auto (Codex reviews risky steps itself)', 'Auto'],
  ['acceptEdits', 'Work in the folder, ask for the rest', 'Work in folder'],
  ['plan', 'Read only (changes nothing)', 'Read only'],
  ['bypassPermissions', 'Full access (never asks)', 'Full access'],
];
// `short` is what it's called in a chat; `keys` are its settings in `prefs`.
const AGENTS = {
  claude: { short: 'Claude', name: 'Claude Code', signIn: 'claude auth login', modes: MODES, keys: { mode: 'mode', model: 'model' } },
  codex: { short: 'Codex', name: 'Codex', signIn: 'codex login', modes: CODEX_MODES, keys: { mode: 'codexMode', model: 'codexModel' } },
};
const agentOf = (id) => AGENTS[id] ?? AGENTS.claude;
const modeLabel = (agent, mode) => agent.modes.find(([v]) => v === mode)?.[1] ?? mode;
// How much of a turn shows: every step, only steps that failed (or are running), or just
// your messages and the agent's final replies. Questions and errors always show.
const STEPS = [
  ['all', 'All steps'],
  ['errors', 'Errors only'],
  ['replies', 'Replies only'],
];
const STEPS_KEY = 'glass.chatsSteps';
const TITLE_PREFIX = '(Needs you) ';
const STATE_LABEL = { working: 'Working', asking: 'Needs you', idle: 'Ready', ended: 'Ended' };

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
}
function button(text, className = '') {
  const b = el('button', className, text);
  b.type = 'button';
  return b;
}

const escapeHtml = (s) => s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

/** Just enough Markdown for an agent's replies: code blocks, inline code, bold, headings. */
export function markdown(text) {
  const out = [];
  const parts = text.split(/^```[^\n]*\n([\s\S]*?)^```[ \t]*$/m);
  parts.forEach((part, i) => {
    if (i % 2) {
      out.push(`<pre><code>${escapeHtml(part.replace(/\n$/, ''))}</code></pre>`);
      return;
    }
    const html = escapeHtml(part)
      .replace(/`([^`\n]+)`/g, '<code>$1</code>')
      .replace(/\*\*([^*\n]+)\*\*/g, '<strong>$1</strong>')
      .replace(/^#{1,6} +(.+)$/gm, '<strong>$1</strong>')
      .replace(/^\n+|\n+$/g, '');
    if (html) out.push(`<p>${html}</p>`);
  });
  return out.join('');
}

function duration(ms) {
  if (ms == null) return '';
  const s = Math.round(ms / 1000);
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
}

/**
 * `prefs` keeps this browser's choices for the machine it's on (`get()`, `set(patch)`):
 * folder, permissions and model, and the panel and chat it had open.
 */
export function createChats({ control, toast = () => {}, openTerminal = () => {}, prefs = { get: () => ({}), set() {} } }) {
  const panel = $('chats');
  const body = $('chats-body');
  const title = $('chats-title');
  const back = $('chats-back');
  const stop = $('chats-stop');
  const form = $('chats-compose');
  const input = form.querySelector('textarea');
  const send = form.querySelector('button[type="submit"]');
  const toolbarButton = $('btn-chats');
  const status = $('chats-status');
  const chips = $('chats-chips');
  const agents = $('chats-agents');
  const modeChip = $('chats-chip-mode');
  const modelChip = $('chats-chip-model');
  const stepsButton = $('chats-steps');
  let steps = (() => {
    try { return localStorage.getItem(STEPS_KEY); } catch { return null; }
  })();
  if (!STEPS.some(([v]) => v === steps)) steps = 'all';
  let lastStep = '';
  let settingsOpen = false; // what it's doing now, for the status line

  let available = false;
  let providers;
  let checking = false;
  let chats = [];
  let current; // the open chat's id
  let lastN = 0; // the last kept event shown
  let waiting; // events that came while its history was on its way
  let live; // the reply being written, as it streams
  let req = 0;
  let startReq; // the start we asked for, to open when it's started
  let reopen; // the chat this browser had open here, to open again once the list comes
  const tools = new Map(); // tool id -> its row
  const asks = new Map(); // request id -> its card

  const send$ = (msg) => control({ t: 'chats', ...msg });
  const provider = (id) => providers?.find((p) => p.id === id);
  const known = () => (providers ?? []).filter((p) => AGENTS[p.id]);
  const isReady = (p) => Boolean(p?.installed && p.signedIn);
  /** The agent a new chat goes to: the one chosen here, if it can be used, else one that can. */
  const chosen = () => {
    const saved = provider(prefs.get().provider);
    if (isReady(saved)) return saved;
    return known().find(isReady) ?? known().find((p) => p.installed) ?? known()[0];
  };
  /** Whose chat is open. */
  const agent = () => agentOf(current ? chat(current)?.provider : chosen()?.id);
  const chat = (id) => chats.find((c) => c.id === id);

  function setBadge() {
    const asking = chats.some((c) => c.state === 'asking');
    toolbarButton.classList.toggle('asking', asking);
    // In the tab's title too, for when this tab is behind another.
    const plain = document.title.startsWith(TITLE_PREFIX) ? document.title.slice(TITLE_PREFIX.length) : document.title;
    const wanted = asking ? TITLE_PREFIX + plain : plain;
    if (document.title !== wanted) document.title = wanted;
  }

  function setSteps(v) {
    steps = v;
    body.dataset.steps = v;
    const label = STEPS.find(([k]) => k === v)[1];
    stepsButton.textContent = label;
    stepsButton.title = `Showing: ${label.toLowerCase()}. Click for ${STEPS[(STEPS.findIndex(([k]) => k === v) + 1) % STEPS.length][1].toLowerCase()}.`;
    try { localStorage.setItem(STEPS_KEY, v); } catch {}
  }
  stepsButton.addEventListener('click', () => setSteps(STEPS[(STEPS.findIndex(([k]) => k === steps) + 1) % STEPS.length][0]));
  setSteps(steps);

  /** The line under a chat: what it's doing, or that it waits for you. */
  function updateStatus() {
    const c = current && chat(current);
    const text = !c ? '' : c.state === 'asking' ? 'Waiting for your answer' : c.state === 'working' ? `Working${lastStep ? ` · ${lastStep}` : '…'}` : '';
    status.textContent = text;
    status.classList.toggle('hidden', !text);
    status.dataset.state = c?.state ?? '';
    const name = !c && !chosen() ? 'it' : agent().short;
    input.placeholder = !c ? `What should ${name} do?` : c.state === 'working' ? `Add to what ${name} is doing` : `Reply to ${name}`;
    input.setAttribute('aria-label', `Message to ${name === 'it' ? 'the agent' : name}`);
  }

  /** The chat's permissions and model, changeable while it works. */
  function updateChips() {
    const c = current && chat(current);
    chips.classList.toggle('hidden', !c);
    if (!c) return;
    modeChip.replaceChildren(...agent().modes.map(([v, , short]) => new Option(short, v)));
    modeChip.value = c.mode;
    const models = provider(c.provider)?.models ?? [];
    const opts = models.map((m) => new Option(m.name.replace(/ \((recommended|default)\)$/i, ''), m.value));
    // Its model by its full name, when that isn't one of the choices.
    if (c.model && !models.some((m) => m.value === c.model)) opts.unshift(new Option(c.model.replace(/^claude-/, ''), c.model));
    modelChip.replaceChildren(...opts);
    modelChip.value = c.model ?? 'default';
    modelChip.classList.toggle('hidden', opts.length < 2);
  }
  /** Which agent a new chat goes to, when there's a choice. */
  function updateAgents() {
    const usable = known().filter(isReady);
    agents.classList.toggle('hidden', Boolean(current) || settingsOpen || usable.length < 2);
    agents.replaceChildren(...usable.map((p) => {
      const b = button(agentOf(p.id).short);
      b.dataset.agent = p.id;
      b.prepend(logo(p.id));
      b.setAttribute('aria-pressed', String(p === chosen()));
      b.addEventListener('click', () => {
        prefs.set({ provider: p.id });
        setLogo();
        updateStatus();
        updateAgents();
        input.focus({ preventScroll: true });
      });
      return b;
    }));
  }
  modeChip.addEventListener('change', () => current && send$({ op: 'configure', id: current, mode: modeChip.value }));
  modelChip.addEventListener('change', () => current && send$({ op: 'configure', id: current, model: modelChip.value }));

  function limitsText(limits) {
    if (!limits?.length) return '';
    return limits.map((l) => `${l.name} ${Math.round(l.used)}%`).join(' · ') + ' used';
  }

  function scrollDown(force) {
    const near = body.scrollHeight - body.scrollTop - body.clientHeight < 120;
    if (force || near) body.scrollTop = body.scrollHeight;
  }

  // ---- The list and a new chat ----

  /** The list of chats; or, while it's open, the settings for new ones. */
  function renderHome() {
    current = undefined;
    tools.clear();
    asks.clear();
    live = undefined;
    back.classList.toggle('hidden', !settingsOpen);
    $('chats-steps-wrap').classList.add('hidden');
    $('chats-settings-wrap').classList.toggle('hidden', settingsOpen);
    stop.classList.add('hidden');
    const usable = known().filter(isReady);
    title.textContent = settingsOpen ? 'Settings' : usable.length > 1 || !chosen() ? 'Chats' : agent().short;
    updateStatus();
    updateChips();
    updateAgents();
    body.replaceChildren();
    body.classList.remove('log');

    const ready = usable.length > 0;
    input.disabled = send.disabled = !ready;
    if (settingsOpen) renderSettings();
    // What's in the way of a chat shows here; the rest is in Settings.
    else if (!ready) {
      const here = known().filter((p) => p.installed);
      if (!providers) body.append(el('div', 'chats-provider', checking ? 'Checking for agents on this computer…' : ''));
      else if (here.length) body.append(...here.map(providerCard), checkAgain());
      else body.append(noAgents(), checkAgain());
    }
    if (!settingsOpen) renderList(ready);
  }

  function providerCard(p) {
    const card = el('div', 'chats-provider');
    const { name: program, signIn } = agentOf(p.id);
    card.dataset.agent = p.id;
    if (!p.installed) {
      card.append(el('strong', '', `${program} isn’t installed here.`), el('span', '', 'Install it on this computer, sign in, then check again.'));
    } else if (!p.signedIn) {
      const t = button('Open Terminal');
      t.addEventListener('click', () => openTerminal());
      card.append(el('strong', '', `${program} can’t be used here yet.`), el('span', '', p.error ?? `Run ${signIn} in the Terminal, then check again.`), t);
    } else {
      card.classList.add('ok');
      const who = [p.plan, p.account].filter(Boolean).join(' · ');
      const name = el('strong', '', `${program} ${p.version ?? ''}`.trim());
      name.prepend(logo(p.id));
      card.append(name, el('span', '', who ? `Uses this computer’s subscription: ${who}` : 'Signed in on this computer'));
      const used = limitsText(p.limits);
      if (used) {
        const line = el('span', 'limits', used);
        if (p.limits.some((l) => l.used >= 90)) line.classList.add('near');
        card.append(line);
      }
    }
    return card;
  }

  function noAgents() {
    const card = el('div', 'chats-provider');
    // An older Glass knows only Claude Code.
    const names = known().map((p) => agentOf(p.id).name);
    const either = names.length > 1;
    card.append(
      el('strong', '', `${names.join(' or ')} isn’t installed here.`),
      el('span', '', `Install ${either ? 'one' : 'it'} on this computer, sign in, then check again.${either ? ' The ChatGPT app includes Codex on a Mac.' : ''}`),
    );
    return card;
  }

  function checkAgain() {
    const again = button(checking ? 'Checking…' : 'Check again', 'chats-again');
    again.disabled = checking;
    again.addEventListener('click', () => checkProviders(true));
    return again;
  }

  function renderSettings() {
    const opts = el('div', 'chats-options');
    const folder = el('label', 'chats-field');
    folder.append(el('span', '', 'Folder'));
    const cwd = el('input');
    cwd.id = 'chats-cwd';
    cwd.autocomplete = 'off';
    cwd.spellcheck = false;
    cwd.placeholder = '~ (home)';
    cwd.value = prefs.get().cwd ?? '';
    cwd.addEventListener('input', () => prefs.set({ cwd: cwd.value.trim() }));
    folder.append(cwd);
    opts.append(folder);
    body.append(opts);
    for (const p of known()) {
      body.append(providerCard(p));
      if (isReady(p)) body.append(agentOptions(p));
    }
    if (providers) body.append(checkAgain());
  }

  /** Permissions and model for an agent's new chats. */
  function agentOptions(p) {
    const { modes, keys } = agentOf(p.id);
    const opts = el('div', 'chats-options');
    opts.dataset.agent = p.id;
    const mode = el('label', 'chats-field');
    mode.append(el('span', '', 'Permissions'));
    const modeSelect = el('select');
    modeSelect.className = 'chats-mode';
    for (const [value, label] of modes) modeSelect.append(new Option(label, value));
    modeSelect.value = prefs.get()[keys.mode] ?? 'default';
    modeSelect.addEventListener('change', () => prefs.set({ [keys.mode]: modeSelect.value }));
    mode.append(modeSelect);
    opts.append(mode);
    if (p.models?.length) {
      const model = el('label', 'chats-field');
      model.append(el('span', '', 'Model'));
      const modelSelect = el('select');
      modelSelect.className = 'chats-model';
      for (const m of p.models) modelSelect.append(new Option(m.name, m.value));
      const saved = prefs.get()[keys.model];
      if (saved && p.models.some((m) => m.value === saved)) modelSelect.value = saved;
      modelSelect.addEventListener('change', () => prefs.set({ [keys.model]: modelSelect.value }));
      model.append(modelSelect);
      opts.append(model);
    }
    return opts;
  }

  function renderList(ready) {
    if (!chats.length) {
      if (ready) body.append(el('p', 'chats-empty', `Ask ${known().filter(isReady).map((p) => agentOf(p.id).short).join(' or ')} to do something on this computer.`));
      return;
    }
    body.append(el('h3', '', 'Chats on this computer'));
    const list = el('ol', 'chats-list');
    const mixed = known().filter((p) => p.installed).length > 1 || new Set(chats.map((c) => c.provider)).size > 1;
    for (const c of chats) {
      const li = el('li');
      const open = button('');
      open.dataset.id = c.id;
      open.append(el('span', `state ${c.state}`, STATE_LABEL[c.state] ?? c.state), el('span', 'title', c.title), el('span', 'where', c.cwd));
      if (mixed) open.querySelector('.title').prepend(logo(c.provider));
      open.addEventListener('click', () => openChat(c.id));
      const close = button('×', 'close');
      close.title = `Close this chat (ends ${agentOf(c.provider).short} in it)`;
      close.setAttribute('aria-label', `Close ${c.title}`);
      close.addEventListener('click', () => send$({ op: 'close', id: c.id }));
      li.append(open, close);
      list.append(li);
    }
    body.append(list);
  }

  function logo(id) {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('class', `logo ${id}`);
    svg.setAttribute('aria-hidden', 'true');
    const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
    use.setAttribute('href', `#logo-${AGENTS[id] ? id : 'claude'}`);
    svg.append(use);
    return svg;
  }

  /** An agent's mark on the button once it's found here: the one a new chat goes to. */
  function setLogo() {
    const p = chosen();
    const found = p?.installed ? p.id : undefined;
    for (const id of Object.keys(AGENTS)) toolbarButton.querySelector(`.logo-${id}`).classList.toggle('hidden', id !== found);
    toolbarButton.querySelector('.logo-generic').classList.toggle('hidden', Boolean(found));
    toolbarButton.title = !found ? 'Coding agent' : known().filter(isReady).length > 1 ? 'Claude and Codex' : agentOf(found).short;
  }

  function checkProviders(refresh = false) {
    if (checking) return;
    checking = true;
    send$({ op: 'providers', refresh });
    if (!current) renderHome();
  }

  // ---- One chat ----

  function openChat(id) {
    current = id;
    settingsOpen = false;
    $('chats-settings-wrap').classList.add('hidden');
    prefs.set({ chat: { id, title: chat(id)?.title } });
    lastN = 0;
    waiting = [];
    tools.clear();
    asks.clear();
    live = undefined;
    const c = chat(id);
    title.textContent = c?.title ?? 'Chat';
    back.classList.remove('hidden');
    $('chats-steps-wrap').classList.remove('hidden');
    lastStep = '';
    updateStatus();
    updateChips();
    updateAgents();
    input.disabled = send.disabled = false;
    body.replaceChildren(el('p', 'chats-note', 'Loading…'));
    body.classList.add('log');
    updateStop();
    send$({ op: 'history', id });
  }

  function updateStop() {
    const c = current && chat(current);
    stop.classList.toggle('hidden', !(c && (c.state === 'working' || c.state === 'asking')));
  }

  function render(e) {
    switch (e.kind) {
      case 'user': {
        const m = el('div', 'msg user');
        m.textContent = e.text;
        body.append(m);
        break;
      }
      case 'delta': {
        if (!live) {
          live = el('div', 'msg agent streaming');
          body.append(live);
        }
        live.textContent += e.text;
        break;
      }
      case 'text': {
        const m = live ?? el('div', 'msg agent');
        live = undefined;
        m.classList.remove('streaming');
        m.innerHTML = markdown(e.text);
        if (!m.isConnected) body.append(m);
        break;
      }
      case 'tool': {
        live?.remove();
        live = undefined;
        const row = el('details', 'tool running');
        lastStep = `${e.name} ${e.summary ?? ''}`.trim();
        updateStatus();
        const summary = el('summary');
        summary.append(el('span', 'name', e.name), el('span', 'what', e.summary ?? ''));
        row.append(summary);
        if (e.tool) tools.set(e.tool, row);
        body.append(row);
        break;
      }
      case 'toolResult': {
        const row = tools.get(e.tool);
        if (!row) break;
        row.classList.remove('running');
        row.classList.add(e.error ? 'failed' : 'done');
        const pre = el('pre', '', e.text || '(no output)');
        row.append(pre);
        break;
      }
      case 'ask':
        body.append(askCard(e));
        break;
      case 'answered': {
        const card = asks.get(e.request);
        if (!card) break;
        card.classList.add('resolved');
        card.querySelector('.actions')?.replaceChildren(el('span', 'verdict', e.cancelled ? 'Withdrawn' : e.allow ? 'Allowed' : 'Denied'));
        break;
      }
      case 'result': {
        live = undefined;
        lastStep = '';
        for (const row of body.querySelectorAll('.tool.running')) row.classList.remove('running');
        // Its last reply this turn is the one "Replies only" keeps.
        const replies = body.querySelectorAll('.msg.user, .msg.agent');
        const last = replies[replies.length - 1];
        if (last?.classList.contains('agent')) last.classList.add('final');
        const bits = [e.ok ? 'Done' : `Stopped: ${e.error ?? 'error'}`, duration(e.ms)];
        body.append(el('p', `chats-note ${e.ok ? '' : 'bad'}`, bits.filter(Boolean).join(' · ')));
        break;
      }
      case 'config':
        body.append(el('p', 'chats-note', (e.mode ? `Permissions: ${modeLabel(agent(), e.mode)}` : `Model: ${e.model}`) + (e.next ? ', from your next message' : '')));
        break;
      case 'init': {
        const who = agentOf(e.provider);
        const mode = modeLabel(who, e.mode);
        body.append(el('p', 'chats-note', [who.name, e.model, e.cwd, mode, e.glass === 'on' && 'can use this computer'].filter(Boolean).join(' · ')));
        if (e.glass === 'off') body.append(el('p', 'chats-note bad', `Glass’s tools didn’t start, so ${who.short} can’t see or use this computer’s screen in this chat.`));
        break;
      }
      case 'note':
        body.append(el('p', 'chats-note', e.text));
        break;
      case 'error':
        live = undefined;
        body.append(el('p', 'chats-note bad', e.text));
        break;
    }
  }

  function askCard(e) {
    const card = el('div', 'ask');
    asks.set(e.request, card);
    card.append(el('strong', '', e.name === 'AskUserQuestion' ? `${agent().short} has a question` : `Allow ${e.name}?`));
    if (e.title && e.name !== 'AskUserQuestion') card.append(el('p', '', e.title));
    const id = current;
    const answer = (allow, extra = {}) => send$({ op: 'answer', id, request: e.request, allow, ...extra });
    const actions = el('div', 'actions');

    if (e.name === 'AskUserQuestion' && Array.isArray(e.input?.questions)) {
      const picks = {};
      for (const q of e.input.questions) {
        const group = el('fieldset');
        group.append(el('legend', '', q.question));
        for (const o of q.options ?? []) {
          const b = button(o.label, 'choice');
          if (o.description) b.title = o.description;
          b.addEventListener('click', () => {
            picks[q.question] = o.label;
            for (const other of group.querySelectorAll('.choice')) other.setAttribute('aria-pressed', String(other === b));
          });
          group.append(b);
        }
        if (!q.options?.length) {
          const own = el('input');
          own.setAttribute('aria-label', q.question);
          own.addEventListener('input', () => { picks[q.question] = own.value; });
          group.append(own);
        }
        card.append(group);
      }
      const ok = button('Answer', 'primary');
      ok.addEventListener('click', () => answer(true, { answers: picks }));
      const skip = button('Skip');
      skip.addEventListener('click', () => answer(false));
      actions.append(ok, skip);
    } else {
      const detail = describe(e);
      if (detail) card.append(detail);
      const allow = button('Allow', 'primary');
      allow.addEventListener('click', () => answer(true));
      const deny = button('Deny');
      const note = el('input');
      note.placeholder = 'Or say what to do instead';
      note.addEventListener('keydown', (k) => {
        if (k.key === 'Enter') answer(false, { note: note.value });
      });
      deny.addEventListener('click', () => answer(false, { note: note.value }));
      actions.append(allow, deny, note);
    }
    card.append(actions);
    return card;
  }

  /** What it wants to do, in full: the command, or the edit. */
  function describe(e) {
    const i = e.input ?? {};
    if (Array.isArray(i.changes)) {
      const box = el('div', 'edit');
      for (const c of i.changes) {
        const kind = c.kind?.type;
        box.append(el('code', '', `${kind === 'add' ? 'New: ' : kind === 'delete' ? 'Delete: ' : ''}${c.path}`), el('pre', kind === 'add' ? 'new' : kind === 'delete' ? 'old' : '', c.diff ?? ''));
      }
      if (!i.changes.length && e.summary) box.append(el('code', '', e.summary));
      return box;
    }
    if (e.detail) return el('pre', '', e.detail);
    if (e.name === 'Bash' && i.command) return el('pre', '', i.command);
    if ((e.name === 'Edit' || e.name === 'MultiEdit') && i.file_path) {
      const box = el('div', 'edit');
      box.append(el('code', '', e.summary));
      const edits = i.edits ?? [i];
      for (const ed of edits.slice(0, 5)) {
        if (ed.old_string) box.append(el('pre', 'old', ed.old_string));
        if (ed.new_string != null) box.append(el('pre', 'new', ed.new_string));
      }
      return box;
    }
    if (e.name === 'Write' && i.file_path) {
      const box = el('div', 'edit');
      box.append(el('code', '', e.summary), el('pre', 'new', i.content ?? ''));
      return box;
    }
    if (e.name === 'ExitPlanMode' && i.plan) {
      const p = el('div', 'msg agent');
      p.innerHTML = markdown(i.plan);
      return p;
    }
    return e.summary ? el('code', '', e.summary) : null;
  }

  function onEvent(id, e) {
    if (id !== current) return;
    if (waiting) {
      waiting.push(e);
      return;
    }
    if (e.n != null) {
      if (e.n <= lastN) return;
      lastN = e.n;
    }
    render(e);
    scrollDown(e.kind === 'user');
  }

  function onHistory(id, events) {
    if (id !== current) return;
    body.replaceChildren();
    tools.clear();
    asks.clear();
    live = undefined;
    lastN = 0;
    for (const e of events) {
      render(e);
      lastN = e.n ?? lastN;
    }
    // Answered questions already say so; open ones keep their buttons.
    const later = waiting ?? [];
    waiting = undefined;
    for (const e of later) onEvent(id, e);
    if (!events.length && !later.length) body.append(el('p', 'chats-note', 'Nothing here yet.'));
    scrollDown(true);
  }

  // ---- Composer ----

  form.addEventListener('submit', (e) => {
    e.preventDefault();
    const text = input.value.trim();
    if (!text) return;
    if (current) {
      send$({ op: 'send', id: current, text });
    } else {
      const p = chosen();
      const { keys } = agentOf(p?.id);
      const model = prefs.get()[keys.model];
      startReq = ++req;
      send$({
        op: 'start',
        provider: p?.id ?? 'claude',
        // From Settings, saved for this machine.
        cwd: prefs.get().cwd ?? '',
        mode: prefs.get()[keys.mode] ?? 'default',
        model: p?.models?.some((m) => m.value === model) ? model : undefined,
        text,
        req: startReq,
      });
    }
    input.value = '';
    input.style.height = '';
  });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      form.requestSubmit();
    }
  });
  input.addEventListener('input', () => {
    input.style.height = '';
    input.style.height = `${Math.min(input.scrollHeight, 160)}px`;
  });

  back.addEventListener('click', () => {
    if (!current) settingsOpen = false;
    prefs.set({ chat: undefined });
    renderHome();
  });
  $('chats-settings').addEventListener('click', () => {
    settingsOpen = true;
    renderHome();
  });
  stop.addEventListener('click', () => current && send$({ op: 'interrupt', id: current }));
  $('chats-close').addEventListener('click', () => close());

  // Typing here is for the agent, not the remote desktop.
  panel.addEventListener('keydown', (e) => e.stopPropagation());
  panel.addEventListener('keyup', (e) => e.stopPropagation());

  /** `focus`: not when it reopens by itself (on a tablet that would raise the keyboard). */
  function open(focus = true) {
    panel.classList.remove('hidden');
    setPressed(toolbarButton, true);
    prefs.set({ open: true });
    if (!current) {
      if (!providers) checkProviders();
      else renderHome();
    }
    if (focus) input.focus({ preventScroll: true });
  }
  function close() {
    if (!panel.classList.contains('hidden')) prefs.set({ open: false });
    panel.classList.add('hidden');
    setPressed(toolbarButton, false);
  }
  onPress(toolbarButton, () => (panel.classList.contains('hidden') ? open() : close()));

  return {
    setAvailable(on) {
      available = on;
      toolbarButton.classList.toggle('hidden', !on);
      if (!on) {
        panel.classList.add('hidden');
        setPressed(toolbarButton, false);
      }
    },
    /**
     * A new session, maybe on another machine: start over as this browser left that one
     * (the panel open or not, and which chat). The host sends the list next.
     */
    reset() {
      current = undefined;
      chats = [];
      providers = undefined;
      checking = false;
      setLogo();
      if (!available) return;
      // Which agents are here, for the button's logo.
      checkProviders();
      const saved = prefs.get();
      reopen = saved.chat;
      if (saved.open) open(false);
      else panel.classList.add('hidden');
    },
    onMessage(msg) {
      switch (msg.op) {
        case 'providers':
          providers = msg.providers;
          checking = false;
          setLogo();
          updateChips();
          if (!current && !panel.classList.contains('hidden')) renderHome();
          break;
        case 'list':
          chats = msg.chats;
          setBadge();
          updateStatus();
          updateChips();
          if (reopen) {
            // The same chat: numbers start over when Glass restarts.
            const again = chat(reopen.id);
            const id = again && (!reopen.title || again.title === reopen.title) ? again.id : undefined;
            reopen = undefined;
            if (id != null) {
              openChat(id);
              break;
            }
            prefs.set({ chat: undefined });
          }
          updateStop();
          if (current && !chat(current)) renderHome();
          else if (current) title.textContent = chat(current).title;
          else if (!panel.classList.contains('hidden')) renderHome();
          break;
        case 'started':
          if (msg.req != null && msg.req === startReq) {
            startReq = undefined;
            openChat(msg.id);
          }
          break;
        case 'event':
          onEvent(msg.id, msg.event);
          if (msg.event.kind === 'ask' && (msg.id !== current || panel.classList.contains('hidden'))) {
            toast({ text: `${agentOf(chat(msg.id)?.provider).short} is asking: ${chat(msg.id)?.title ?? 'a chat'}` });
          }
          break;
        case 'limits': {
          const id = msg.provider ?? 'claude';
          const p = provider(id);
          const was = p?.limits ?? [];
          if (p) p.limits = msg.limits;
          // Once, as it gets close.
          const near = msg.limits.find((l) => l.used >= 90 && !was.some((w) => w.name === l.name && w.used >= 90));
          if (near) toast({ text: `${agentOf(id).short}: ${near.name} limit ${Math.round(near.used)}% used` });
          break;
        }
        case 'history':
          onHistory(msg.id, msg.events);
          break;
        case 'resync':
          if (current) openChat(current);
          send$({ op: 'list' });
          break;
      }
    },
  };
}
