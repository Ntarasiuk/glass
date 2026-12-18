// The site's glass. A desktop (hills, a low sun, two windows) is painted once, then a shader looks at it
// through ribbed glass: each rib is a soft lens that bends and frosts what is behind it. On the home page the
// browser window is the one clear pane, so the computer is only in focus inside it. Other pages get a strip of
// the same glass behind the header. Everything is drawn once and again only when the size or the theme changes.
// Without WebGL2 the gradients in style.css stay.

const still = matchMedia('(prefers-reduced-motion: reduce)');
const dark = matchMedia('(prefers-color-scheme: dark)');

const DAY = {
  sky: ['#b9d8dc', '#dcebe8', '#f3efe2'], sun: '#ff6d3f', halo: '255 158 108',
  hills: ['#a9cdc3', '#6fae9f', '#34806f', '#155448', '#0b3a33'],
};
const NIGHT = {
  sky: ['#04100f', '#0a2a2a', '#17504b'], sun: '#ffb07a', halo: '255 150 92',
  hills: ['#1a5149', '#123f39', '#0c2e2a', '#08211e', '#051715'],
};

const vertex = `#version 300 es
in vec2 p; void main() { gl_Position = vec4(p, 0., 1.); }`;

const fragment = `#version 300 es
precision highp float;
uniform sampler2D scene; uniform vec2 res; uniform float rib, ratio, radius, night; uniform vec4 pane;
out vec4 o;

vec3 look(vec2 px, float soft) { return textureLod(scene, clamp(px / res, .001, .999), soft).rgb; }

float box(vec2 p, vec2 half_, float r) { vec2 q = abs(p) - half_ + r; return length(max(q, 0.)) + min(max(q.x, q.y), 0.) - r; }

vec3 ribbed(vec2 px) {
  float wave = px.x / rib * 6.28318;                  // soft, rounded ribs: gentle enough that nothing repeats
  vec2 at = vec2(px.x - sin(wave) * rib * .015, px.y);
  vec3 c = vec3(0.);
  float sum = 0.;
  for (int i = -4; i <= 4; i++) for (int j = -4; j <= 4; j++) {   // frost
    vec2 k = vec2(float(i), float(j));
    float w = exp(-dot(k, k) / 9.);
    c += look(at + k * 6. * ratio, 2.6 + log2(ratio)) * w;
    sum += w;
  }
  c /= sum;
  return c * (1. + cos(wave + .9) * mix(.005, .022, night));  // light barely catching each rib
}

void main() {
  vec2 px = vec2(gl_FragCoord.x, res.y - gl_FragCoord.y);
  vec3 c = ribbed(px);
  if (pane.z > 1.) {
    vec2 mid = pane.xy + pane.zw * .5;
    float d = box(px - mid, pane.zw * .5, radius);
    c *= 1. - .22 * exp(-max(d, 0.) / (22. * ratio)) * step(0., d);   // the pane's shadow on the ribs
    if (d < 1.) {
      float edge = 13. * ratio, t = clamp(-d / edge, 0., 1.);
      vec2 out_ = normalize(px - mid + .001);
      float b = pow(1. - t, 3.);
      vec2 by = -out_ * b * 34. * ratio;                 // the bevel pulls the view inward
      vec3 clear = vec3(look(px + by * 1.12, 0.).r, look(px + by, 0.).g, look(px + by * .9, 0.).b);
      clear = mix(clear, vec3(.36, .74, .64), b * .42);  // float glass is green at its edge
      clear += smoothstep(2.2 * ratio, 0., -d) * .34;
      c = mix(c, clear, smoothstep(1., -1., d));
    }
  }
  o = vec4(c, 1.);
}`;

let glass;
function setup() {
  const canvas = document.createElement('canvas');
  const gl = canvas.getContext('webgl2', { antialias: false, alpha: false });
  if (!gl) throw new Error('no WebGL2');
  const program = gl.createProgram();
  for (const [type, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(shader));
    gl.attachShader(program, shader);
  }
  gl.linkProgram(program);
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  const at = gl.getAttribLocation(program, 'p');
  gl.enableVertexAttribArray(at);
  gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
  const u = Object.fromEntries(['res', 'rib', 'ratio', 'radius', 'night', 'pane'].map((n) => [n, gl.getUniformLocation(program, n)]));
  return { canvas, gl, u };
}

/** Hills, sky and sun. `sun` is { x, y, r } and `ground` the y where the far hills begin, in CSS pixels. */
function landscape(c, w, h, { sun, ground }) {
  const t = dark.matches ? NIGHT : DAY;
  const sky = c.createLinearGradient(0, 0, 0, Math.max(ground + (h - ground) * 0.3, 1));
  t.sky.forEach((s, i) => sky.addColorStop(i / 2, s));
  c.fillStyle = sky;
  c.fillRect(0, 0, w, h);
  const halo = c.createRadialGradient(sun.x, sun.y, sun.r * 0.8, sun.x, sun.y, sun.r * 3.4);
  halo.addColorStop(0, `rgb(${t.halo} / 0.5)`);
  halo.addColorStop(1, `rgb(${t.halo} / 0)`);
  c.fillStyle = halo;
  c.fillRect(0, 0, w, h);
  c.fillStyle = t.sun;
  c.beginPath();
  c.arc(sun.x, sun.y, sun.r, 0, 7);
  c.fill();
  t.hills.forEach((color, i) => {
    const top = ground + (h - ground) * (i * 0.19);
    const tall = (h - ground) * (0.2 - i * 0.02);
    c.fillStyle = color;
    c.beginPath();
    c.moveTo(0, h);
    for (let x = 0; x <= w + 8; x += 8) {
      const k = x / Math.max(w, 700);
      const lean = Math.max(0.55 - k, 0) * (h - ground) * 0.75; // lower on the left, under the words
      c.lineTo(x, top + lean + Math.sin(k * (5 + i * 1.7) + i * 2.1) * tall * 0.55 + Math.sin(k * (13 + i * 3) + i) * tall * 0.14);
    }
    c.lineTo(w, h);
    c.fill();
  });
}

function frame(c, x, y, w, h, s, title, fill) {
  c.save();
  c.shadowColor = 'rgb(0 20 18 / 0.45)';
  c.shadowBlur = 40 * s * c.getTransform().a;
  c.shadowOffsetY = 16 * s * c.getTransform().a;
  c.fillStyle = fill;
  c.beginPath();
  c.roundRect(x, y, w, h, 10 * s);
  c.fill();
  c.restore();
  ['#ff5f57', '#febc2e', '#28c840'].forEach((color, i) => {
    c.fillStyle = color;
    c.beginPath();
    c.arc(x + (16 + i * 17) * s, y + 16 * s, 5 * s, 0, 7);
    c.fill();
  });
  c.fillStyle = 'rgb(225 240 235 / 0.6)';
  c.font = `500 ${11.5 * s}px "Mona Sans", system-ui, sans-serif`;
  c.textAlign = 'center';
  c.fillText(title, x + w / 2, y + 20 * s);
  c.textAlign = 'left';
}

/** The computer's two open windows, placed against the pane so both run past its edge into the ribs. */
function windows(c, p) {
  const s = Math.min(1.15, Math.max(0.56, p.w / 700));
  const code = { x: p.x + p.w * 0.42, y: p.y + p.h * 0.38, w: 420 * s, h: 262 * s };
  frame(c, code.x, code.y, code.w, code.h, s, 'viewer.js', '#12302b');
  const ink = { a: '#58766f', k: '#ff9d7c', f: '#8fd8c4', s: '#e8d59a' };
  [['k14', 'a22', 'f18'], ['_8', 'k10', 's30'], ['_8', 'f24', 'a16'], ['_16', 's20'], [], ['k12', 'a26', 'f12'], ['_8', 'a34'], ['_8', 'k9', 's22'], ['a4']].forEach((row, i) => {
    let x = code.x + 20 * s;
    for (const part of row) {
      const n = Number(part.slice(1)) * 5.2 * s;
      if (part[0] !== '_') {
        c.fillStyle = ink[part[0]];
        c.beginPath();
        c.roundRect(x, code.y + (48 + i * 21) * s, n, 8 * s, 4 * s);
        c.fill();
      }
      x += n + 8 * s;
    }
  });
  const term = { x: p.x - 26 * s, y: p.y + p.h * 0.5, w: 400 * s, h: 250 * s };
  frame(c, term.x, term.y, term.w, term.h, s, 'glass setup', '#071a17');
  const left = Math.max(term.x, p.x) + 22 * s;
  c.font = `${13.5 * s}px "JetBrains Mono", ui-monospace, Menlo, monospace`;
  [['◇', 'Permissions', 0], ['│', 'Screen Recording, Accessibility', 1], ['│', '', 1], ['◇', 'Background service', 0], ['│', 'Running', 1], ['│', '', 1], ['◆', 'Open on your iPad', 0], ['│', 'glassdesk.dev/computers', 1], ['└', 'All set.', 0]].forEach(([mark, text, dim], i) => {
    const y = term.y + (56 + i * 20.5) * s;
    c.fillStyle = mark === '◆' ? '#ff9d7c' : '#5fa795';
    c.fillText(mark, left, y);
    c.fillStyle = dim ? '#9dbab2' : '#f0f8f5';
    c.fillText(text, left + 22 * s, y);
  });
}

function draw(host, open = 1) {
  const w = host.clientWidth, h = host.clientHeight;
  if (!w || !h) return;
  const ratio = Math.min(devicePixelRatio || 1, 2);
  const box = host.getBoundingClientRect();
  const target = host.parentElement.querySelector('[data-pane]');
  const rect = target?.getBoundingClientRect();
  const p = rect && { x: rect.left - box.left, y: rect.top - box.top, w: rect.width, h: rect.height };
  const { canvas, gl, u } = glass;
  const W = Math.round(w * ratio), H = Math.round(h * ratio);
  if (canvas.width !== W || canvas.height !== H) { canvas.width = W; canvas.height = H; }
  if (host.stale !== false) {                          // repaint what is behind the glass
    host.behind ??= document.createElement('canvas');
    host.behind.width = W;
    host.behind.height = H;
    const c = host.behind.getContext('2d');
    c.scale(ratio, ratio);
    const [sx, sy] = ((w < 700 && host.dataset.sunNarrow) || host.dataset.sun || '0.7 0.5').split(' ').map(Number);
    const sun = p ? { x: p.x + p.w * 0.99, y: p.y + p.h * 0.27, r: Math.min(p.w * 0.17, 130) } : { x: w * sx, y: h * sy, r: Math.min(Math.max(h * 0.3, 40), 110) };
    landscape(c, w, h, { sun, ground: p ? p.y + p.h * 0.6 : h * Number(host.dataset.ground ?? 0.5) });
    if (p) windows(c, p);
    host.stale = false;
  }
  gl.viewport(0, 0, W, H);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, host.behind);
  gl.generateMipmap(gl.TEXTURE_2D);                    // the frost reads the smaller copies, so it is smooth
  gl.uniform2f(u.res, W, H);
  gl.uniform1f(u.ratio, ratio);
  gl.uniform1f(u.rib, Math.round((w < 700 ? 40 : 64) * ratio));
  gl.uniform1f(u.radius, 12 * ratio);
  gl.uniform1f(u.night, dark.matches ? 1 : 0);
  const pw = p ? p.w * open : 0;
  gl.uniform4f(u.pane, p ? (p.x + (p.w - pw) / 2) * ratio : 0, (p?.y ?? 0) * ratio, pw * ratio, (p?.h ?? 0) * ratio);
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  if (!host.view) {
    host.view = document.createElement('canvas');
    host.append(host.view);
  }
  if (host.view.width !== W || host.view.height !== H) { host.view.width = W; host.view.height = H; }
  host.view.getContext('2d').drawImage(canvas, 0, 0);
}

function start() {
  glass = setup();
  if (!document.querySelector('[data-glass]')) {       // every page but the home page: a strip behind the header
    const strip = document.createElement('div');
    strip.dataset.glass = '';
    strip.className = 'ribs strip';
    strip.ariaHidden = 'true';
    document.body.prepend(strip);
  }
  const hosts = [...document.querySelectorAll('[data-glass]')];
  const all = () => { for (const host of hosts) { host.stale = true; draw(host); } };
  const hero = hosts.find((h) => h.parentElement.querySelector('[data-pane]'));
  const opens = hero && !still.matches && scrollY < 200;
  for (const host of hosts) draw(host, opens && host === hero ? 0 : 1);
  if (opens) {                                         // once: the pane opens and the computer comes into focus
    const pane = hero.parentElement.querySelector('[data-pane]');
    pane.classList.add('opening');
    let from;
    const step = (now) => {
      from ??= now;
      const t = Math.min((now - from) / 900, 1);
      draw(hero, 1 - (1 - t) ** 4);
      if (t < 1) requestAnimationFrame(step);
      else pane.classList.remove('opening');
    };
    requestAnimationFrame(step);
  }
  // The windows' lettering uses the page's fonts: paint again once they are in.
  if (hero) Promise.all([document.fonts.load('13px "JetBrains Mono"'), document.fonts.load('500 12px "Mona Sans"')]).then(() => { hero.stale = true; if (!document.querySelector('.opening')) draw(hero); }).catch(() => {});
  dark.addEventListener('change', all);
  let timer, width = innerWidth;
  new ResizeObserver(() => {
    // Phones resize the window as the address bar moves: only a real change is worth a redraw.
    if (hosts.every((h) => h.view && Math.abs(h.view.clientWidth - width) < 1 && Math.abs(h.clientHeight - h.drawn) < 2)) return;
    clearTimeout(timer);
    timer = setTimeout(() => { width = innerWidth; for (const h of hosts) h.drawn = h.clientHeight; all(); }, 120);
  }).observe(document.body);
  for (const h of hosts) h.drawn = h.clientHeight;
}

try { start(); } catch (error) { console.warn('glass shader unavailable', error); }
