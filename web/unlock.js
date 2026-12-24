// Opening a Mac's lock screen with this device's passkey. The host says when the screen is
// locked and what to sign (`lock`); the answer goes back as `unlock`, with a secret only the
// passkey can make. The Mac keeps its password encrypted under that secret, from when the
// owner set the passkey up here (`unlockSetup`).

import './vendor/ui-sdk/web/dialog.js';
import './vendor/ui-sdk/web/input.js';
import './vendor/ui-sdk/web/button.js';
import { answerPasskey } from './passkey.js';

const random = () => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32))));

/** `scope`: which computer this is, as the connection proved it (its name, or its key). */
export function createUnlock({ ui, control, name, scope, log }) {
  let ask; // the newest thing to sign, with this page's passkeys only
  let toast;
  let busy = false; // the passkey sheet is up

  // The passkey's secret is another for each computer, so one that asks this page to answer
  // another's challenge gets nothing that opens the other's password.
  const prf = () => new TextEncoder().encode(`glass-unlock-v1 ${scope()}`);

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
    busy = true;
    render();
    answerPasskey({ mode: 'get', challenge: ask.challenge, credentials: ask.passkeys.map((p) => p.id), uv: true, prf: prf() }).then(({ mode, ...answer }) => {
      busy = false;
      if (mode === 'error') log('warn', `unlock: ${answer.error}`);
      else if (!answer.secret) ui.toast({ text: 'This passkey can’t unlock it here', kind: 'error' });
      else {
        ask = undefined; // used: the host sends another if the screen stays locked
        control({ t: 'unlock', ...answer });
        log('info', 'unlock sent');
      }
      render();
    });
  }

  // ---- Setting it up: the Mac's password, once ----

  let setup; // the dialog, made the first time
  let made; // the passkey, once there is one: a wrong password doesn't make another

  function build() {
    const dialog = document.createElement('ui-dialog');
    dialog.innerHTML = `
      <ui-dialog-content id="unlock-setup" initial-focus="input" aria-labelledby="unlock-setup-title" aria-describedby="unlock-setup-says" hidden>
        <form>
          <h2 id="unlock-setup-title"></h2>
          <p id="unlock-setup-says" role="status"></p>
          <ui-input><input type="password" autocomplete="off" maxlength="255" required></ui-input>
          <div class="row">
            <ui-dialog-close><button type="button">Cancel</button></ui-dialog-close>
            <ui-button><button type="submit"></button></ui-button>
          </div>
        </form>
      </ui-dialog-content>`;
    document.body.append(dialog);
    const $ = (sel) => dialog.querySelector(sel);
    const [form, title, says, input, submit] = ['form', 'h2', 'p', 'input', '[type=submit]'].map($);
    const say = (text, wrong) => {
      says.textContent = text;
      says.classList.toggle('wrong', wrong);
      submit.disabled = false;
      submit.textContent = made && !made.secret ? 'Continue' : 'Save passkey';
    };
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      if (submit.disabled) return;
      submit.disabled = true;
      save(input.value);
    });
    dialog.addEventListener('openchange', (e) => {
      if (e.detail.value) return;
      input.value = '';
      made = undefined;
    });
    return {
      isOpen: () => dialog.open,
      open() {
        title.textContent = `Unlock ${name()} with a passkey?`;
        input.placeholder = `${name()}’s password`;
        input.setAttribute('aria-label', input.placeholder);
        say('The password is stored encrypted. Only this passkey can open it.', false);
        dialog.open = true;
      },
      close: () => { dialog.open = false; },
      say,
      again() {
        input.value = '';
        input.focus();
      },
    };
  }

  async function save(password) {
    const failed = (text, why) => {
      log('warn', `unlock setup: ${why}`);
      setup.say(text, true);
    };
    if (!made) {
      const { mode, ...passkey } = await answerPasskey({ mode: 'create', challenge: random(), user: `Unlock ${name()}`, uv: true, prf: prf() });
      if (mode === 'error') return failed('No passkey saved.', passkey.error);
      if (passkey.algorithm !== -7) return failed('This kind of passkey won’t work.', `algorithm ${passkey.algorithm}`);
      if (!setup.isOpen()) return;
      made = passkey;
    }
    // Some give their secret only once they exist (and Safari may want another tap for it).
    if (!made.secret) {
      const { mode, secret, error } = await answerPasskey({ mode: 'get', challenge: random(), credentials: [made.id], uv: true, prf: prf() });
      if (!setup.isOpen()) return;
      if (mode === 'error') return failed('Use the new passkey once to finish.', error);
      if (!secret) {
        made = undefined;
        return failed('This passkey can’t do it. Save it in another password manager.', 'no prf');
      }
      made.secret = secret;
    }
    control({ t: 'unlockSetup', origin: location.origin, id: made.id, public_key: made.public_key, secret: made.secret, password });
  }

  return {
    /** The host's `lock`: what to sign, or null once the screen is open. */
    onLock(next) {
      const passkeys = (next?.passkeys ?? []).filter((p) => p.origin === location.origin);
      ask = passkeys.length && window.PublicKeyCredential ? { ...next, passkeys } : undefined;
      render();
    },
    /** Disconnected: the host says again once it's back. */
    reset() {
      ask = undefined;
      setup?.close();
      render();
    },
    /** Can this page have a passkey at all? (Not over plain http, or in some in-app browsers.) */
    available: Boolean(window.PublicKeyCredential && window.isSecureContext),
    /** The owner turns it on for this device. */
    setUp() {
      setup ??= build();
      setup.open();
    },
    /** The host's answer: it's on, or that wasn't the password. */
    onSetUp(on) {
      if (on) {
        setup?.close();
        ui.toast({ text: 'Passkey unlock is on', icon: 'lock' });
      } else if (setup?.isOpen()) {
        setup.say('Wrong password.', true);
        setup.again();
      }
    },
    /** Something went wrong at the host: maybe this. */
    onError(text) {
      if (setup?.isOpen()) setup.say(text, true);
    },
  };
}
