// Opening a Mac's lock screen with this device's passkey. The host says when the screen is
// locked and what to sign (`lock`); the answer goes back as `unlock`. Passkeys that work were
// set up by the owner with the Mac's password (`unlockSetup`).

import { answerPasskey } from './passkey.js';

export function createUnlock({ ui, control, confirm, name, log }) {
  let ask; // the newest thing to sign, with this page's passkeys only
  let toast;
  let askedPassword; // the note to go and type the Mac's password
  let busy = false; // the passkey sheet is up
  let sent = false; // an answer is on its way

  function render() {
    ui.setUnlock(ask && !busy ? unlock : undefined);
    if (!ask || busy) {
      toast?.dismiss();
      toast = undefined;
      return;
    }
    toast ??= ui.toast({
      text: `${name()} is locked`,
      icon: 'lock',
      timeout: 0,
      action: { label: 'Unlock', run: unlock },
    });
  }

  // Straight from the tap, with nothing awaited first: Safari shows the sheet only then.
  function unlock() {
    if (!ask || busy) return;
    const { statement, challenge, passkeys } = ask;
    busy = true;
    render();
    answerPasskey({ mode: 'get', challenge, credentials: passkeys.map((p) => p.id), uv: true }).then((answer) => {
      busy = false;
      if (answer.mode === 'error') {
        log('warn', `unlock: ${answer.error}`);
        render();
        return;
      }
      const { mode, ...signed } = answer;
      ask = undefined; // used: the host sends another if the screen stays locked
      sent = true;
      render();
      control({ t: 'unlock', statement, ...signed });
      log('info', 'unlock sent');
    });
  }

  return {
    /** The host's `lock`: what to sign, or null once the screen is open. */
    onLock(next) {
      const passkeys = (next?.passkeys ?? []).filter((p) => p.origin === location.origin);
      ask = passkeys.length && window.PublicKeyCredential ? { ...next, passkeys } : undefined;
      render();
      // macOS keeps some of them closed until the password itself is typed.
      if (next) return;
      if (sent) ui.toast({ text: 'Unlocked, except some saved passwords', icon: 'lock', timeout: 6000 });
      sent = false;
    },
    /** Disconnected: the host says again once it's back. */
    reset() {
      ask = undefined;
      this.onAnswer();
      render();
    },
    /** Can this page have a passkey at all? (Not over plain http, or in some in-app browsers.) */
    available: Boolean(window.PublicKeyCredential && window.isSecureContext),
    /** The owner turns it on for this device. */
    async setUp() {
      const ok = await confirm({
        title: `Unlock ${name()} with a passkey?`,
        description: 'Its password is still needed after a restart, and for some saved passwords.',
        confirmLabel: 'Save passkey',
        cancelLabel: 'Cancel',
      });
      if (!ok) return;
      const challenge = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32))));
      const made = await answerPasskey({ mode: 'create', challenge, user: `Unlock ${name()}`, uv: true, discoverable: false });
      if (made.mode === 'error') {
        log('warn', `unlock setup: ${made.error}`);
        ui.toast({ text: 'No passkey saved', kind: 'error' });
        return;
      }
      if (made.algorithm !== -7) {
        ui.toast({ text: 'This passkey type won’t work', kind: 'error' });
        return;
      }
      control({ t: 'unlockSetup', origin: location.origin, id: made.id, public_key: made.public_key });
      askedPassword = ui.toast({ text: `Type the password on ${name()}`, icon: 'lock', timeout: 0 });
    },
    /** The host said how something went: maybe the password, or an unlock that failed. */
    onAnswer() {
      sent = false;
      askedPassword?.dismiss();
      askedPassword = undefined;
    },
  };
}
