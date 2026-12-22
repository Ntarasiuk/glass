#!/usr/bin/env node
// A stand-in for `codex app-server` (GLASS_CODEX_PATH), for chats-codex.spec.mjs: signed in
// with ChatGPT; a message makes it stream a reply, ask to run a command, and finish once
// that's answered. Messages with "edit", "click" or "question" ask in those ways instead.
// `GLASS_FAKE_CODEX=signed-out`: nobody's signed in.

import readline from 'node:readline';

const say = (m) => process.stdout.write(`${JSON.stringify(m)}\n`);
const tell = (method, params) => say({ method, params: { threadId: 'thread-1', turnId: turn, ...params } });
const signedOut = process.env.GLASS_FAKE_CODEX === 'signed-out';
let turn;
let turns = 0;
let asked; // what to do with the answer
let policy;
const steered = [];

const item = (state, i) => tell(`item/${state}`, { item: i });
function finish(status = 'completed', error = null) {
  const id = turn;
  turn = undefined;
  asked = undefined;
  say({ method: 'turn/completed', params: { threadId: 'thread-1', turn: { id, status, error, durationMs: 3200, items: [] } } });
}
function reply(text) {
  item('completed', { type: 'agentMessage', id: `m${turns}-end`, text });
  finish();
}
/** Asks (unless the permissions say never), then does `i` or not. */
function doItem(i, method, params) {
  item('started', { ...i, status: 'inProgress' });
  const done = (ok) => {
    item('completed', ok ? { ...i, status: 'completed', ...(i.after ?? {}) } : { ...i, status: 'declined' });
    reply(ok ? `All **done**, from \`${process.cwd()}\`, ${policy}.` : `Okay, I won’t.${steered.length ? ` You said: ${steered.join('; ')}` : ''}`);
  };
  if (policy.startsWith('never')) return done(true);
  asked = (r) => done((r.decision ?? r.action) === 'accept');
  say({ method, id: 7, params: { threadId: 'thread-1', turnId: turn, itemId: i.id, ...params } });
}

const answers = {
  initialize: () => ({ userAgent: 'glass/9.9.9 (Test) x' }),
  'account/read': () => ({ account: signedOut ? null : { type: 'chatgpt', email: 'test@example.com', planType: 'plus' }, requiresOpenaiAuth: true }),
  'model/list': () => ({ data: [{ model: 'gpt-big', displayName: 'GPT-Big', isDefault: true }, { model: 'gpt-small', displayName: 'GPT-Small' }] }),
  'config/read': () => ({ config: { model: null } }),
  'account/rateLimits/read': () => ({ rateLimits: { primary: { usedPercent: 12, windowDurationMins: 300 }, secondary: { usedPercent: 51, windowDurationMins: 10080 } } }),
  'thread/start': (p) => {
    policy = `${p.approvalPolicy}/${p.sandbox}`;
    // As the real one: the MCP servers it was given, and whether they started.
    if (p.config?.['mcp_servers.glass']) setTimeout(() => tell('mcpServer/startupStatus/updated', { name: 'glass', status: 'ready' }), 20);
    return { thread: { id: 'thread-1' }, model: p.model ?? 'gpt-big', sandbox: { type: 'workspaceWrite', writableRoots: ['/kept'], networkAccess: false } };
  },
  'turn/start': (p) => {
    if (p.approvalPolicy) policy = `${p.approvalPolicy}/${p.sandboxPolicy.type}${p.sandboxPolicy.writableRoots ?? ''}`;
    turn = `turn-${++turns}`;
    setTimeout(() => begin(p.input[0].text), 50);
    return { turn: { id: turn } };
  },
  'turn/steer': (p) => {
    if (!turn || p.expectedTurnId !== turn) throw new Error('no active turn to steer');
    steered.push(p.input[0].text);
    return { turnId: turn };
  },
  'turn/interrupt': () => {
    setTimeout(() => finish('interrupted'), 10);
    return {};
  },
};

function begin(text) {
  say({ method: 'turn/started', params: { threadId: 'thread-1', turn: { id: turn } } });
  for (const delta of ['Looking ', 'into it.']) tell('item/agentMessage/delta', { delta });
  item('completed', { type: 'agentMessage', id: `m${turns}`, text: 'Looking into it.' });
  if (text.includes('edit')) {
    doItem({ type: 'fileChange', id: `e${turns}`, changes: [{ path: `${process.cwd()}/new.txt`, kind: { type: 'add' }, diff: 'fresh\n' }] }, 'item/fileChange/requestApproval', {});
  } else if (text.includes('click')) {
    doItem({ type: 'mcpToolCall', id: `c${turns}`, server: 'glass', tool: 'click', arguments: { x: 1, y: 2 } }, 'mcpServer/elicitation/request', {
      serverName: 'glass', mode: 'form', message: 'Allow it?', requestedSchema: { type: 'object', properties: {} },
      _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'click', tool_description: 'Click the screen', tool_params: { x: 1, y: 2 } },
    });
  } else if (text.includes('question')) {
    asked = (r) => reply(`You chose ${r.answers.q1?.answers[0]}.`);
    say({ method: 'item/tool/requestUserInput', id: 7, params: { threadId: 'thread-1', itemId: 'q', questions: [{ id: 'q1', question: 'Which one?', options: [{ label: 'Left', description: '' }, { label: 'Right', description: '' }] }] } });
  } else {
    const command = `/bin/zsh -lc 'echo ${text}'`;
    doItem({ type: 'commandExecution', id: `t${turns}`, command, after: { aggregatedOutput: 'said-it-back', exitCode: 0 } }, 'item/commandExecution/requestApproval', { command });
  }
}

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  const m = JSON.parse(line);
  if (m.method && m.id !== undefined) {
    try {
      if (!answers[m.method]) throw new Error(`unknown method ${m.method}`);
      say({ id: m.id, result: answers[m.method](m.params) });
    } catch (e) {
      say({ id: m.id, error: { code: -32600, message: e.message } });
    }
  } else if (m.id === 7) {
    tell('serverRequest/resolved', { requestId: 7 });
    asked?.(m.result);
  }
});
