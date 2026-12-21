// Packet repair without asking: parity datagrams rebuild a lost fragment (web/video-stream.js).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { VideoStream } from '../../web/video-stream.js';
import { fletcher16, FLAG_KEYFRAME, PARITY_HEADER_LEN, VIDEO_HEADER_LEN } from '../../web/proto.js';

const SIZE = 50;

/** A frame's fragments and parity, as the host sends them (glass_proto::parity). */
function frame(id, len, groups) {
  const data = Uint8Array.from({ length: len }, (_, i) => (i * 31 + id) % 251);
  const payloads = [];
  for (let at = 0; at < len; at += SIZE) payloads.push(data.subarray(at, at + SIZE));
  const h = { frameId: id, fragCount: payloads.length, flags: id === 1 ? FLAG_KEYFRAME : 0, captureUs: id, checksum: fletcher16(data) };
  const lastLen = payloads.at(-1).length;
  return {
    data,
    fragment: (s, i) => {
      const bytes = new Uint8Array(VIDEO_HEADER_LEN + payloads[i].length);
      bytes.set(payloads[i], VIDEO_HEADER_LEN);
      s.onFragment({ ...h, fragIdx: i }, bytes);
    },
    parity: (s, g) => {
      const bytes = new Uint8Array(PARITY_HEADER_LEN + payloads[0].length);
      for (let i = g; i < payloads.length; i += groups) payloads[i].forEach((b, k) => { bytes[PARITY_HEADER_LEN + k] ^= b; });
      s.onParity({ ...h, fragIdx: g }, groups, lastLen, bytes);
    },
    count: payloads.length,
  };
}

function setup() {
  const got = { frames: new Map(), nacks: [] };
  const s = new VideoStream(0, {
    log() {}, post() {}, stats: { bytes: 0, dropped: 0 }, hostNowUs: () => 0,
    requestKeyframe() {}, nackOn: () => true,
    nack: (_, id, fragments) => got.nacks.push([id, fragments]),
  });
  s.decodeFrame = (id, f) => {
    got.frames.set(id, Uint8Array.from(f.parts.flatMap((p) => [...p])));
    s.waitingForKeyframe = false;
    s.lastDecodedId = id;
  };
  return { s, got };
}

test('any one lost fragment of a group is rebuilt, the short last one too', () => {
  for (const len of [30, 50, 51, 480]) {
    const count = Math.ceil(len / SIZE);
    for (let lost = 0; lost < count; lost++) {
      const { s, got } = setup();
      const groups = Math.min(2, count);
      const f = frame(1, len, groups);
      for (let i = 0; i < f.count; i++) if (i !== lost) f.fragment(s, i);
      for (let g = 0; g < groups; g++) f.parity(s, g);
      assert.deepEqual(got.frames.get(1), f.data, `len ${len}, lost ${lost}`);
      assert.deepEqual(got.nacks, []);
      assert.equal(s.pending.size, 0);
    }
  }
});

test('parity that arrives before the fragments still helps, and late datagrams change nothing', () => {
  const { s, got } = setup();
  const f = frame(1, 200, 1);
  f.parity(s, 0);
  for (const i of [3, 1, 0]) f.fragment(s, i);
  assert.deepEqual(got.frames.get(1), f.data);
  f.fragment(s, 2);
  f.parity(s, 0);
  assert.equal(s.pending.size, 0);
  assert.equal(got.frames.size, 1);
});

test('two lost from one group are asked for; a nonsense group is ignored', () => {
  const { s, got } = setup();
  const f = frame(1, 200, 1);
  f.fragment(s, 0);
  f.fragment(s, 1);
  f.parity(s, 0);
  assert.equal(got.frames.size, 0);
  s.onParity({ frameId: 1, fragIdx: 5, fragCount: 4, flags: 0 }, 0, 50, new Uint8Array(PARITY_HEADER_LEN));
  s.onParity({ frameId: 1, fragIdx: 5, fragCount: 4, flags: 0 }, 2, 50, new Uint8Array(PARITY_HEADER_LEN));
  f.fragment(s, 2); // One back: parity does the other.
  assert.deepEqual(got.frames.get(1), f.data);
});
