// Sharp text: a refresh in several parts is shown once all of them are in.
import assert from 'node:assert/strict';
import test from 'node:test';
import { LosslessParts } from '../../web/lossless-parts.js';

const bitmap = () => ({ closed: false, close() { this.closed = true; } });

test('one picture is a refresh by itself; several wait for each other', () => {
  const parts = new LosslessParts();
  assert.equal(parts.add({ stream: 0, capture_us: 1 }, bitmap()).length, 1);
  assert.equal(parts.add({ stream: 0, capture_us: 2, parts: 2, x: 5 }, bitmap()), undefined);
  assert.equal(parts.add({ stream: 1, capture_us: 2, parts: 2, x: 6 }, bitmap()), undefined, 'another display');
  assert.deepEqual(parts.add({ stream: 0, capture_us: 2, parts: 2, x: 7 }, bitmap()).map((p) => p.h.x), [5, 7]);
});

test('what a lost connection left behind is let go', () => {
  const parts = new LosslessParts();
  const b = bitmap();
  parts.add({ stream: 0, capture_us: 2, parts: 2 }, b);
  parts.clear();
  assert.ok(b.closed);
  assert.equal(parts.add({ stream: 0, capture_us: 2, parts: 2 }, bitmap()), undefined);
});
