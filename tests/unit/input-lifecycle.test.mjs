// What stays pressed on the host (web/input.js), with just enough of a page to run it.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { setMaxListeners } from 'node:events';
import { Input } from '../../web/proto.js';
import { MAC_KEYCODES as K } from '../../web/keymap.js';

const realInterval = globalThis.setInterval;
globalThis.setInterval = (...a) => realInterval(...a).unref(); // log.js flushes on a timer
const win = new EventTarget();
setMaxListeners(0, win);
globalThis.window = win;
globalThis.addEventListener = win.addEventListener.bind(win);
const doc = new EventTarget();
setMaxListeners(0, doc);
const cursorEl = { classList: { add: (c) => cursorEl.classes.add(c), remove: (c) => cursorEl.classes.delete(c), toggle() {} }, classes: new Set(), style: {} };
doc.getElementById = () => cursorEl;
doc.activeElement = undefined;
globalThis.document = doc;
globalThis.location = { hash: '', href: 'https://x/' };
globalThis.screen = { width: 1, height: 1 };
globalThis.devicePixelRatio = 1;
globalThis.ResizeObserver = class { observe() {} };
globalThis.requestAnimationFrame = () => 1;
globalThis.fetch = async () => ({});
const { attachInput } = await import('../../web/input.js');

function setup(options = {}) {
  const canvas = {
    dataset: { stream: '0' },
    setPointerCapture() {},
    getBoundingClientRect: () => ({ left: 0, top: 0, width: 100, height: 100 }),
  };
  const screens = new EventTarget();
  screens.closest = () => canvas;
  screens.querySelectorAll = () => [canvas];
  screens.contains = (el) => el === screens || el === canvas;
  screens.style = {};
  const keySink = Object.assign(new EventTarget(), { focus() {}, blur() {} });
  const sent = [];
  const input = attachInput({
    screens, keySink, control() {}, nextClipboard: async () => ({}), onPaste: (c) => sent.push(['paste', c.text]),
    onLocalShortcut() {}, onZoom() {}, send: (kind, f) => sent.push([kind, f.button ?? f.keycode]),
    ...options,
  });
  input.setVideoSize(0, 100, 100);
  const pointer = (target, type, fields = {}) => target.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), { clientX: 10, clientY: 10, pointerId: 1, button: 0, pointerType: 'mouse', ...fields }));
  const key = (type, code, fields = {}) => win.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), { code, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...fields }));
  const of = (kind) => sent.filter(([k]) => k === kind).map(([, v]) => v);
  return { input, screens, sent, pointer, key, of };
}

test('a cancelled pen doesn\'t leave the button down', () => {
  const { screens, pointer, of } = setup();
  pointer(screens, 'pointerdown', { pointerType: 'pen' });
  assert.deepEqual(of(Input.DOWN), [0]);
  pointer(screens, 'pointercancel', { pointerType: 'pen' });
  assert.deepEqual(of(Input.UP), [0]);
});

test('every button comes up with the last release', () => {
  const { screens, pointer, of } = setup();
  pointer(screens, 'pointerdown');
  pointer(screens, 'pointerup', { button: 2 }); // a chord ends naming the last button only
  assert.deepEqual(of(Input.UP), [0]);
  pointer(screens, 'pointerup');
  assert.deepEqual(of(Input.UP), [0], 'nothing was down any more');
});

test('leaving the window lets go of the mouse too', () => {
  const { screens, pointer, of } = setup();
  pointer(screens, 'pointerdown');
  win.dispatchEvent(new Event('blur'));
  assert.deepEqual(of(Input.UP), [0]);
});

test('a mouse let go away from the screens comes up', () => {
  const { screens, pointer, of } = setup();
  pointer(screens, 'pointerdown');
  pointer(win, 'pointerup');
  assert.deepEqual(of(Input.UP), [0]);
});

test('a touch that ended away from the screens isn\'t a finger still down', () => {
  const { screens, pointer, of } = setup();
  const touch = { pointerType: 'touch', pointerId: 7 };
  pointer(screens, 'pointerdown', touch);
  pointer(win, 'pointerup', touch); // capture failed: it never came back to the screens
  assert.deepEqual(of(Input.UP), []);
  // The next touch is one finger, not a second: a tap, not a two-finger gesture.
  pointer(screens, 'pointerdown', { pointerType: 'touch', pointerId: 8 });
  pointer(screens, 'pointerup', { pointerType: 'touch', pointerId: 8 });
  assert.deepEqual(of(Input.DOWN), [0]);
  assert.deepEqual(of(Input.UP), [0]);
});

test('switching touch modes mid-press lets go', async () => {
  const { input, screens, pointer, of } = setup();
  const touch = { pointerType: 'touch', pointerId: 1, clientX: 10, clientY: 10 };
  pointer(screens, 'pointerdown', touch);
  pointer(screens, 'pointermove', { ...touch, clientX: 60 }); // a drag: pressed at once
  assert.deepEqual(of(Input.DOWN), [0]);
  input.setTrackpad(true);
  assert.deepEqual(of(Input.UP), [0]);
});

test('switching out of trackpad mode mid-drag lets go, and the pointer stops looking pressed', async () => {
  const { input, screens, pointer, of } = setup();
  input.setTrackpad(true);
  const touch = { pointerType: 'touch', pointerId: 1 };
  pointer(screens, 'pointerdown', touch);
  await new Promise((r) => setTimeout(r, 520)); // held still: a drag
  assert.deepEqual(of(Input.DOWN), [0]);
  assert.ok(cursorEl.classes.has('down'));
  input.setTrackpad(false);
  assert.deepEqual(of(Input.UP), [0]);
  assert.ok(!cursorEl.classes.has('down'));
});

test('a long press is a right click, with nothing left to release after it', async () => {
  const { screens, pointer, of } = setup();
  const touch = { pointerType: 'touch', pointerId: 1 };
  pointer(screens, 'pointerdown', touch);
  await new Promise((r) => setTimeout(r, 520));
  assert.deepEqual(of(Input.DOWN), [0, 2]);
  assert.deepEqual(of(Input.UP), [0, 2]);
  pointer(screens, 'pointerup', touch);
  assert.deepEqual(of(Input.UP), [0, 2]);
});

test('editing keys are the computer\'s own: ⌘ on a Mac, Ctrl elsewhere', () => {
  const { input, of } = setup();
  input.setHostOs('macos');
  input.edit('KeyA');
  assert.deepEqual(of(Input.KEY_DOWN), [K.MetaLeft, K.KeyA]);
  input.setHostOs('windows');
  input.edit('KeyX');
  assert.deepEqual(of(Input.KEY_DOWN).slice(2), [K.ControlLeft, K.KeyX]);
});

test('Ctrl standing in for ⌘: it comes up with Ctrl, however Ctrl got there', () => {
  const { key, of } = setup();
  // Held since before this page had focus: the host never saw it go down.
  key('keydown', 'Tab', { ctrlKey: true });
  assert.deepEqual(of(Input.KEY_DOWN), [K.MetaLeft, K.Tab]);
  key('keyup', 'Tab', { ctrlKey: true });
  key('keyup', 'ControlLeft');
  assert.deepEqual(of(Input.KEY_UP), [K.Tab, K.MetaLeft]);
});

test('Ctrl standing in for ⌘: with both Ctrl keys, it stays until the last is up', () => {
  const { key, of } = setup();
  key('keydown', 'ControlLeft', { ctrlKey: true });
  key('keydown', 'ControlRight', { ctrlKey: true });
  key('keydown', 'Tab', { ctrlKey: true });
  key('keyup', 'Tab', { ctrlKey: true });
  key('keyup', 'ControlLeft', { ctrlKey: true });
  assert.ok(!of(Input.KEY_UP).includes(K.MetaLeft));
  key('keyup', 'ControlRight');
  assert.ok(of(Input.KEY_UP).includes(K.MetaLeft));
});

test('every keyboard setting ends a Ctrl stand-in, so it can start again', () => {
  for (const change of [(i) => i.setSwapCmdOption(false), (i) => i.setPcKeyboard(false), (i) => i.setCtrlAsCmd(true), (i) => i.setHostOs('macos')]) {
    const { input, key, of } = setup();
    key('keydown', 'ControlLeft', { ctrlKey: true });
    key('keydown', 'Tab', { ctrlKey: true });
    change(input);
    assert.ok(of(Input.KEY_UP).includes(K.MetaLeft));
    key('keydown', 'Space', { ctrlKey: true });
    assert.equal(of(Input.KEY_DOWN).filter((k) => k === K.MetaLeft).length, 2);
  }
});

const paste = (text) => doc.dispatchEvent(Object.assign(new Event('paste', { cancelable: true }), { clipboardData: { getData: (t) => (t === 'text/plain' ? text : ''), files: [] } }));
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

test('⌘V: a paste event in time is the paste, with no keystroke', async () => {
  const { key, sent, of } = setup();
  key('keydown', 'KeyV', { metaKey: true });
  paste('hi');
  await pause(170);
  assert.deepEqual(sent.filter(([k]) => k === 'paste'), [['paste', 'hi']]);
  assert.ok(!of(Input.KEY_DOWN).includes(K.KeyV));
});

test('⌘V: a paste event after the keystroke went doesn\'t paste a second time', async () => {
  const { key, sent, of } = setup();
  key('keydown', 'KeyV', { metaKey: true });
  await pause(170);
  assert.ok(of(Input.KEY_DOWN).includes(K.KeyV));
  paste('late');
  assert.deepEqual(sent.filter(([k]) => k === 'paste'), []);
  // The next one is its own paste.
  key('keydown', 'KeyV', { metaKey: true });
  paste('next');
  assert.deepEqual(sent.filter(([k]) => k === 'paste'), [['paste', 'next']]);
  await pause(170);
});

test('a shifted key with no Shift down (an on-screen keyboard) brings its own Shift', () => {
  const { key, sent } = setup();
  const keys = () => sent.filter(([k]) => k === Input.KEY_DOWN || k === Input.KEY_UP).map(([k, v]) => [k === Input.KEY_DOWN ? 'down' : 'up', v]);
  key('keydown', 'Slash', { shiftKey: true });
  key('keydown', 'Slash', { shiftKey: true }); // repeating
  key('keyup', 'Slash', { shiftKey: true });
  assert.deepEqual(keys(), [['down', K.ShiftLeft], ['down', K.Slash], ['down', K.Slash], ['up', K.Slash], ['up', K.ShiftLeft]]);
  // A real Shift is the user's: nothing is added, and it stays down until they let go.
  sent.length = 0;
  key('keydown', 'ShiftRight', { shiftKey: true });
  key('keydown', 'KeyA', { shiftKey: true });
  key('keyup', 'KeyA', { shiftKey: true });
  assert.deepEqual(keys(), [['down', K.ShiftRight], ['down', K.KeyA], ['up', K.KeyA]]);
  key('keyup', 'ShiftRight');
  // Left held when the window goes: the Shift comes up with the key.
  sent.length = 0;
  key('keydown', 'Digit1', { shiftKey: true });
  win.dispatchEvent(new Event('blur'));
  assert.deepEqual(keys(), [['down', K.ShiftLeft], ['down', K.Digit1], ['up', K.Digit1], ['up', K.ShiftLeft]]);
});

test('viewer typing is gated to a capable Windows host and a Mac viewer', () => {
  for (const [os, macViewer, capability, text] of [
    ['windows', true, true, true], ['macos', true, true, false],
    ['linux', true, true, false], ['windows', false, true, false], ['windows', true, false, false],
  ]) {
    const events = [];
    const { input, key } = setup({ macViewer, send: (kind, fields) => events.push(kind === Input.TEXT
      ? new TextDecoder().decode(fields.bytes.slice(2, 2 + (fields.bytes[1] & 127))) : [kind, fields.keycode]) });
    input.setHostOs(os);
    input.setViewerTyping(capability);
    key('keydown', 'KeyY', { key: 'z' });
    key('keyup', 'KeyY', { key: 'z' });
    assert.deepEqual(events, text ? ['z'] : [[Input.KEY_DOWN, 16], [Input.KEY_UP, 16]]);
  }
});

test('a shifted character typed as text brings no Shift with it', () => {
  const events = [];
  const { input, key } = setup({ macViewer: true, send: (kind, fields) => events.push(kind === Input.TEXT
    ? new TextDecoder().decode(fields.bytes.slice(2, 2 + (fields.bytes[1] & 127))) : [kind, fields.keycode]) });
  input.setHostOs('windows');
  input.setViewerTyping(true);
  // An on-screen keyboard: shifted, with no Shift key event.
  key('keydown', 'Slash', { key: '?', shiftKey: true });
  key('keyup', 'Slash', { key: '?', shiftKey: true });
  assert.deepEqual(events, ['?']);
});

test('a shifted character from a keyboard that reports no Shift (iPhone `@`) brings its own Shift', () => {
  const { key, sent } = setup();
  const keys = () => sent.filter(([k]) => k === Input.KEY_DOWN || k === Input.KEY_UP).map(([k, v]) => [k === Input.KEY_DOWN ? 'down' : 'up', v]);
  key('keydown', 'Digit2', { key: '@' });
  key('keyup', 'Digit2', { key: '@' });
  assert.deepEqual(keys(), [['down', K.ShiftLeft], ['down', K.Digit2], ['up', K.Digit2], ['up', K.ShiftLeft]]);
  // The plain digit stays plain.
  sent.length = 0;
  key('keydown', 'Digit2', { key: '2' });
  key('keyup', 'Digit2', { key: '2' });
  assert.deepEqual(keys(), [['down', K.Digit2], ['up', K.Digit2]]);
});

// ---- Shift on the Mac is the one held here, whatever was pressed around it ----

/** Presses and lets go as told, and names the keys that reached the Mac with Shift down. */
function shiftedOnMac(options, press) {
  const { key, sent } = setup({ macViewer: false, ...options });
  press(key);
  const down = new Set();
  const typed = [];
  for (const [kind, code] of sent) {
    if (kind === Input.KEY_UP) down.delete(code);
    if (kind !== Input.KEY_DOWN) continue;
    down.add(code);
    if (code !== K.ShiftLeft && code !== K.ShiftRight) typed.push([code, down.has(K.ShiftLeft) || down.has(K.ShiftRight)]);
  }
  return { typed, down: [...down] };
}

for (const shift of ['ShiftLeft', 'ShiftRight']) {
  test(`Caps Lock: ${shift} pressed before the last letter is up still makes a bracket`, () => {
    const { typed, down } = shiftedOnMac({}, (key) => {
      key('keydown', 'KeyA', { key: 'A' });
      key('keydown', shift, { key: 'Shift', shiftKey: true });
      key('keyup', 'KeyA', { key: 'a', shiftKey: true });
      key('keydown', 'Digit9', { key: '(', shiftKey: true });
      key('keyup', 'Digit9', { key: '(', shiftKey: true });
      key('keyup', shift, { key: 'Shift' });
    });
    assert.deepEqual(typed, [[K.KeyA, true], [K.Digit9, true]]);
    assert.deepEqual(down, []);
  });

  test(`Caps Lock: a letter after ${shift} came up is still a capital`, () => {
    const { typed, down } = shiftedOnMac({}, (key) => {
      key('keydown', 'KeyA', { key: 'A' });
      key('keydown', shift, { key: 'Shift', shiftKey: true });
      key('keyup', shift, { key: 'Shift' });
      key('keydown', 'KeyB', { key: 'B' });
      key('keyup', 'KeyA', { key: 'A' });
      key('keyup', 'KeyB', { key: 'B' });
    });
    assert.deepEqual(typed, [[K.KeyA, true], [K.KeyB, true]]);
    assert.deepEqual(down, []);
  });

  test(`${shift} whose release never came doesn't stay down on the Mac`, () => {
    // Windows says nothing of the first of two Shifts let go.
    const { typed, down } = shiftedOnMac({}, (key) => {
      key('keydown', shift, { key: 'Shift', shiftKey: true });
      key('keydown', 'BracketLeft', { key: '[' });
      key('keyup', 'BracketLeft', { key: '[' });
    });
    assert.deepEqual(typed, [[K.BracketLeft, false]]);
    assert.deepEqual(down, []);
  });
}

test('Caps Lock: a digit pressed before the last letter is up is a digit', () => {
  const { typed, down } = shiftedOnMac({}, (key) => {
    key('keydown', 'KeyA', { key: 'A' });
    key('keydown', 'Digit0', { key: '0' });
    key('keyup', 'KeyA', { key: 'A' });
    key('keyup', 'Digit0', { key: '0' });
  });
  assert.deepEqual(typed, [[K.KeyA, true], [K.Digit0, false]]);
  assert.deepEqual(down, []);
});

test('Caps Lock: AltGr makes a Polish capital', () => {
  const { typed, down } = shiftedOnMac({ windowsViewer: true, pcKeyboard: true }, (key) => {
    key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
    key('keydown', 'AltRight', { key: 'AltGraph', ctrlKey: true, altKey: true });
    key('keydown', 'KeyC', { key: 'Ć' });
    key('keyup', 'KeyC', { key: 'Ć' });
    key('keyup', 'ControlLeft', { key: 'Control' });
    key('keyup', 'AltRight', { key: 'AltGraph' });
  });
  assert.deepEqual(typed, [[K.AltRight, false], [K.KeyC, true]]);
  assert.deepEqual(down, []);
});

// ---- AltGr on Windows: a Ctrl nobody pressed, and right after it the right Alt ----

const windowsPC = () => {
  const t = setup({ windowsViewer: true, pcKeyboard: true });
  t.input.setHostOs('macos');
  return t;
};
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

test('AltGr types what ⌥ does on the Mac, with no ⌘ in it', () => {
  const { key, of } = windowsPC();
  for (const letter of ['KeyA', 'KeyZ']) {
    key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
    key('keydown', 'AltRight', { key: 'AltGraph', ctrlKey: true, altKey: true });
    key('keydown', letter, { key: 'ą' });
    key('keyup', letter, { key: 'ą' });
    key('keyup', 'ControlLeft', { key: 'Control', altKey: true });
    key('keyup', 'AltRight', { key: 'AltGraph' });
  }
  assert.deepEqual(of(Input.KEY_DOWN), [K.AltRight, K.KeyA, K.AltRight, K.KeyZ]);
  assert.deepEqual(of(Input.KEY_UP), [K.KeyA, K.AltRight, K.KeyZ, K.AltRight]);
});

test('AltGr held down repeats its Ctrl too, and none goes', () => {
  const { key, of } = windowsPC();
  for (let i = 0; i < 3; i++) {
    key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true, repeat: i > 0 });
    key('keydown', 'AltRight', { key: 'AltGraph', ctrlKey: true, altKey: true, repeat: i > 0 });
  }
  // A key AltGr makes nothing of still has Ctrl and Alt down: no paste, no copy.
  key('keydown', 'KeyV', { key: 'v', ctrlKey: true, altKey: true });
  assert.deepEqual([...new Set(of(Input.KEY_DOWN))], [K.AltRight, K.KeyV]);
});

test('AltGr let go in one of Glass\'s own fields is let go of, and Ctrl works after it', () => {
  const { key, of } = windowsPC();
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  key('keydown', 'AltRight', { key: 'AltGraph', ctrlKey: true, altKey: true });
  const up = Object.assign(new Event('keyup', { cancelable: true }), { code: 'AltRight', key: 'AltGraph' });
  Object.defineProperty(up, 'target', { value: { matches: () => true } });
  win.dispatchEvent(up);
  assert.deepEqual(of(Input.KEY_UP), [K.AltRight]);
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  key('keydown', 'KeyC', { key: 'c', ctrlKey: true });
  assert.deepEqual(of(Input.KEY_DOWN), [K.AltRight, K.MetaLeft, K.KeyC]);
});

test('AltGr while the mouse moves has no ⌘ in it', () => {
  const { key, screens, pointer, of } = windowsPC();
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  pointer(screens, 'pointermove', { ctrlKey: true });
  key('keydown', 'AltRight', { key: 'AltGraph', ctrlKey: true, altKey: true });
  key('keydown', 'KeyA', { key: 'ą' });
  assert.deepEqual(of(Input.KEY_DOWN), [K.AltRight, K.KeyA]);
});

test('Ctrl is still ⌘: with a key, on its own, and with the right Alt pressed later', async () => {
  const { key, of } = windowsPC();
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  key('keydown', 'KeyS', { key: 's', ctrlKey: true });
  assert.deepEqual(of(Input.KEY_DOWN), [K.MetaLeft, K.KeyS]);
  key('keyup', 'KeyS', { key: 's', ctrlKey: true });
  key('keyup', 'ControlLeft', { key: 'Control' });
  assert.deepEqual(of(Input.KEY_UP), [K.KeyS, K.MetaLeft]);
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  key('keyup', 'ControlLeft', { key: 'Control' });
  assert.deepEqual(of(Input.KEY_DOWN).slice(2), [K.MetaLeft], 'a tap');
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  await wait(130);
  assert.deepEqual(of(Input.KEY_DOWN).slice(3), [K.MetaLeft], 'held');
  key('keydown', 'AltRight', { key: 'Alt', ctrlKey: true, altKey: true });
  assert.deepEqual(of(Input.KEY_DOWN).slice(4), [K.AltRight]);
});

test('Ctrl and a click at once: Ctrl goes first', () => {
  const { key, screens, pointer, sent } = windowsPC();
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  pointer(screens, 'pointerdown', { ctrlKey: true });
  assert.deepEqual(sent.filter(([k]) => k === Input.KEY_DOWN || k === Input.DOWN), [[Input.KEY_DOWN, K.MetaLeft], [Input.DOWN, 0]]);
});

test('elsewhere than on Windows nothing waits', () => {
  const { input, key, of } = setup({ pcKeyboard: true });
  input.setHostOs('macos');
  key('keydown', 'ControlLeft', { key: 'Control', ctrlKey: true });
  assert.deepEqual(of(Input.KEY_DOWN), [K.MetaLeft]);
});

test('one of Glass\'s own shortcuts, held down, runs once', () => {
  const ran = [];
  const { key, of } = setup({ localShortcut: () => 'fullscreen', onLocalShortcut: (a) => ran.push(a) });
  for (const repeat of [false, true, true]) key('keydown', 'KeyF', { ctrlKey: true, shiftKey: true, repeat });
  assert.deepEqual(ran, ['fullscreen']);
  assert.deepEqual(of(Input.KEY_DOWN), []);
});
