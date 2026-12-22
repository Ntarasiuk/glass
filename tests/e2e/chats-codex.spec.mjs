// Chats with Codex on the host, from the viewer: a stand-in `codex` (fixtures/
// fake-codex.mjs) speaks the app-server protocol the real one does.

import { mkdtempSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Host, expectVideo, test, expect, toolbarClick } from './harness.mjs';

const FIXTURES = join(dirname(fileURLToPath(import.meta.url)), 'fixtures');
const CLAUDE = join(FIXTURES, 'fake-claude.mjs');
const CODEX = join(FIXTURES, 'fake-codex.mjs');
const NONE = '/nonexistent/agent';

/** A host with these agents, its chats open, in a folder of its own. */
async function open(page, use, env = {}) {
  const host = await new Host({ env: { GLASS_CLAUDE_PATH: NONE, GLASS_CODEX_PATH: CODEX, SHELL: '/bin/sh', ...env } }).start();
  try {
    await page.goto(host.url());
    await expectVideo(page);
    await toolbarClick(page, 'btn-chats');
    const panel = page.locator('#chats');
    const folder = realpathSync(mkdtempSync(join(tmpdir(), 'glass-chat-')));
    const say = async (text) => {
      await panel.locator('textarea').fill(text);
      await panel.locator('textarea').press('Enter');
    };
    await use({ panel, folder, say, host });
  } finally {
    await host.stop();
  }
}
async function settings(panel, folder, mode) {
  await panel.locator('#chats-settings').click();
  await panel.locator('#chats-cwd').fill(folder);
  if (mode) await panel.locator('.chats-options[data-agent="codex"] .chats-mode').selectOption(mode);
  await panel.locator('#chats-back').click();
}

test.describe('chats with Codex', () => {
  test('starts a chat, asks before running a command, and takes a no with a reason', async ({ page }) => {
    await open(page, async ({ panel, folder, say }) => {
      await expect(page.locator('#btn-chats .logo-codex')).toBeVisible();
      await expect(page.locator('#btn-chats .logo-claude')).toBeHidden();
      await expect(panel.locator('#chats-title')).toHaveText('Codex');
      await expect(panel.locator('textarea')).toHaveAttribute('placeholder', 'What should Codex do?');
      await panel.locator('#chats-settings').click();
      const card = panel.locator('.chats-provider[data-agent="codex"]');
      await expect(card).toContainText('Codex 9.9.9');
      await expect(card).toContainText('ChatGPT Plus · test@example.com');
      await expect(card.locator('.limits')).toHaveText('5-hour 12% · Weekly 51% used');
      await panel.locator('#chats-cwd').fill(folder);
      const options = panel.locator('.chats-options[data-agent="codex"]');
      await expect(options.locator('.chats-model')).toHaveValue('gpt-big');
      await options.locator('.chats-model').selectOption('gpt-small');

      await say('hello there');
      await expect(panel.locator('.msg.user')).toHaveText('hello there');
      await expect(panel.locator('.chats-note').first()).toHaveText(/^Codex · gpt-small · .* · Ask before acting · can use this computer$/);
      await expect(panel.locator('.tool .name')).toHaveText('Shell');
      const ask = panel.locator('.ask');
      await expect(ask).toContainText('Allow Shell?');
      await expect(ask.locator('pre')).toHaveText('echo hello there');
      await expect(page).toHaveTitle(/^\(Needs you\) /);
      await ask.getByRole('button', { name: 'Allow' }).click();
      await expect(ask).toContainText('Allowed');
      await expect(panel.locator('.msg.agent').last()).toContainText(`All done, from ${folder}, untrusted/workspace-write`);
      await expect(panel.locator('.chats-note').last()).toHaveText('Done · 3s');
      await panel.locator('.tool').click();
      await expect(panel.locator('.tool pre')).toHaveText('said-it-back');

      await say('again');
      const second = panel.locator('.ask').nth(1);
      await second.locator('input').fill('not now');
      await second.getByRole('button', { name: 'Deny' }).click();
      await expect(panel.locator('.msg.agent').last()).toContainText('Okay, I won’t. You said: The user said no: not now');
      await expect(panel.locator('.tool.failed')).toHaveCount(1);
    });
  });

  test('shows an edit, a click and a question before they happen, and stops', async ({ page }) => {
    await open(page, async ({ panel, folder, say }) => {
      await settings(panel, folder);
      await say('edit it');
      const ask = panel.locator('.ask').last();
      await expect(ask).toContainText('Allow Edit?');
      await expect(ask).toContainText(`New: ${folder}/new.txt`);
      // The whole path shows, however long.
      expect(await ask.evaluate((c) => c.scrollWidth - c.clientWidth)).toBe(0);
      await expect(ask.locator('pre.new')).toHaveText('fresh');
      await ask.getByRole('button', { name: 'Allow' }).click();
      await expect(panel.locator('.chats-note').last()).toContainText('Done');

      await say('click it');
      await expect(ask).toContainText('Allow glass: click?');
      await expect(ask.locator('pre')).toContainText('"x": 1');
      await ask.getByRole('button', { name: 'Allow' }).click();
      await expect(panel.locator('.chats-note').last()).toContainText('Done');

      await say('question for me');
      await expect(ask).toContainText('Codex has a question');
      await ask.getByRole('button', { name: 'Right' }).click();
      await ask.getByRole('button', { name: 'Answer' }).click();
      await expect(panel.locator('.msg.agent').last()).toContainText('You chose Right.');

      await say('stop me');
      await expect(ask).toContainText('Allow Shell?');
      await panel.locator('#chats-stop').click();
      await expect(panel.locator('.chats-note').last()).toContainText('Stopped: Interrupted');
      await expect(panel.locator('#chats-stop')).toBeHidden();
    });
  });

  test('permissions change from the next message, and full access allows what waits', async ({ page }) => {
    await open(page, async ({ panel, folder, say }) => {
      await settings(panel, folder, 'acceptEdits');
      await say('one');
      await expect(panel.locator('.ask')).toBeVisible();
      await expect(panel.locator('#chats-chip-mode')).toHaveValue('acceptEdits');
      await panel.locator('#chats-chip-mode').selectOption('bypassPermissions');
      await expect(panel.locator('.chats-note', { hasText: 'Permissions:' })).toHaveText('Permissions: Full access (never asks), from your next message');
      await expect(panel.locator('.ask')).toContainText('Allowed');
      await expect(panel.locator('.msg.agent').last()).toContainText('on-request/workspace-write');

      await say('two');
      await expect(panel.locator('.msg.agent').last()).toContainText('never/dangerFullAccess');
      await expect(panel.locator('.ask')).toHaveCount(1);
      // Not working: it just changes, and keeps the person's own extra folders.
      await panel.locator('#chats-chip-mode').selectOption('default');
      await expect(panel.locator('.chats-note').last()).toHaveText('Permissions: Ask before acting');
      await say('three');
      await panel.locator('.ask').nth(1).getByRole('button', { name: 'Allow' }).click();
      await expect(panel.locator('.msg.agent').last()).toContainText('untrusted/workspaceWrite/kept');
    });
  });

  test('with Claude Code too, you choose, and each chat keeps its own', async ({ page }) => {
    await open(page, async ({ panel, folder, say }) => {
      await expect(panel.locator('#chats-title')).toHaveText('Chats');
      const agents = panel.locator('#chats-agents');
      await expect(agents.getByRole('button')).toHaveText(['Claude', 'Codex']);
      await expect(agents.getByRole('button', { name: 'Claude' })).toHaveAttribute('aria-pressed', 'true');
      await settings(panel, folder, 'plan');
      await agents.getByRole('button', { name: 'Codex' }).click();
      await expect(page.locator('#btn-chats .logo-codex')).toBeVisible();
      await say('for codex');
      await expect(panel.locator('.chats-note').first()).toContainText('Codex · gpt-big');
      // Its own permissions, not Claude's.
      await expect(panel.locator('.chats-note').first()).toContainText('Read only');
      await expect(agents).toBeHidden();
      await expect(panel.locator('.chats-note').last()).toContainText('Done');
      await panel.locator('#chats-back').click();

      // Remembered after a reload.
      await page.reload();
      await expectVideo(page);
      await expect(agents.getByRole('button', { name: 'Codex' })).toHaveAttribute('aria-pressed', 'true');
      await agents.getByRole('button', { name: 'Claude' }).click();
      await say('for claude');
      await expect(panel.locator('.ask')).toContainText('Allow Bash?');
      await expect(panel.locator('.chats-note').first()).toContainText('Claude Code · claude-test-1');
      await panel.locator('#chats-back').click();
      const list = panel.locator('.chats-list li');
      await expect(list.filter({ hasText: 'for codex' }).locator('.logo.codex')).toBeVisible();
      await expect(list.filter({ hasText: 'for claude' }).locator('.logo.claude')).toBeVisible();
    }, { GLASS_CLAUDE_PATH: CLAUDE });
  });

  test('says how to sign in', async ({ page }) => {
    await open(page, async ({ panel }) => {
      await expect(panel.locator('.chats-provider')).toHaveCount(1);
      await expect(panel.locator('.chats-provider')).toContainText('codex login');
      await expect(panel.locator('textarea')).toBeDisabled();
    }, { GLASS_FAKE_CODEX: 'signed-out' });
  });
});
