//! Per-frame cost of the Linux software video path (capture copy, sharp-text copy, colour
//! conversion, OpenH264) on realistic screen content. Run with:
//! `GLASS_BENCH_PNG=desk1080.png cargo test --release -p glass-host perf_bench -- --ignored --nocapture`

use std::time::{Duration, Instant};

use crate::soft_encode::{Encoder, Frame, PixelFormat};

fn load(path: &str) -> Frame {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = info.color_type.samples();
    let mut data = Vec::with_capacity(w * h * 4);
    for px in buf[..w * h * ch].chunks_exact(ch) {
        data.extend_from_slice(&[px[2], px[1], px[0], 0]);
    }
    Frame { width: w, height: h, stride: w * 4, format: PixelFormat::Bgrx, data }
}

/// What changes between frames.
#[derive(Clone, Copy, Debug)]
pub enum Scenario {
    /// A 2×17 caret toggles.
    Caret,
    /// One glyph-sized cell (9×19) appears per frame along a line.
    Typing,
    /// The code pane (x 276..1400, y 35..1058 at 1080p) scrolls one line per frame.
    Scroll,
}

pub fn frames(base: &Frame, s: Scenario, n: usize) -> Vec<Frame> {
    let (w, h) = (base.width, base.height);
    let sx = |v: usize| v * w / 1920;
    let sy = |v: usize| v * h / 1080;
    let mut cur = base.data.clone();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        match s {
            Scenario::Caret => {
                let (x0, y0) = (sx(700), sy(600));
                for y in y0..y0 + 17 {
                    for x in x0..x0 + 2 {
                        let p = (y * w + x) * 4;
                        let v = if i % 2 == 0 { 0xd4 } else { 0x1e };
                        cur[p..p + 3].copy_from_slice(&[v, v, v]);
                    }
                }
            }
            Scenario::Typing => {
                // Copy a glyph cell from the code above to the next cell on a blank row.
                let (cw, chh) = (9, 19);
                let (dx, dy) = (sx(400) + (i % 80) * cw, sy(1040));
                let (gx, gy) = (sx(400) + (i * 7 % 60) * cw, sy(126));
                for r in 0..chh {
                    let s0 = ((gy + r) * w + gx) * 4;
                    let d0 = ((dy + r) * w + dx) * 4;
                    let glyph = base.data[s0..s0 + cw * 4].to_vec();
                    cur[d0..d0 + cw * 4].copy_from_slice(&glyph);
                }
            }
            Scenario::Scroll => {
                let (x0, x1, y0, y1) = (sx(276), sx(1400), sy(35), sy(1058));
                let line = 19;
                let prev = cur.clone();
                for y in y0..y1 {
                    let src = y0 + (y - y0 + line) % (y1 - y0);
                    cur[(y * w + x0) * 4..(y * w + x1) * 4]
                        .copy_from_slice(&prev[(src * w + x0) * 4..(src * w + x1) * 4]);
                }
            }
        }
        out.push(Frame { width: w, height: h, stride: w * 4, format: base.format, data: cur.clone() });
    }
    out
}

pub fn cpu() -> Duration {
    // SAFETY: getrusage fills the struct it is given.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let tv = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

pub struct Stats {
    pub cpu: Duration,
    pub copy: Duration,
    pub sharp: Duration,
    pub encode: Duration,
    pub bytes: usize,
    pub n: usize,
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let per = |d: Duration| d.as_secs_f64() * 1e3 / self.n as f64;
        write!(
            f,
            "capture copy {:.3} ms | sharp copy {:.3} ms | encode {:.3} ms | total {:.3} ms/frame | cpu {:.3} ms/frame | {:.0} B/frame",
            per(self.copy),
            per(self.sharp),
            per(self.encode),
            per(self.copy + self.sharp + self.encode),
            per(self.cpu),
            self.bytes as f64 / self.n as f64
        )
    }
}

/// The encode loop's work per fresh frame (sharp text on: the BGRA copy too).
pub fn run(frames: &[Frame], sharp: bool) -> Stats {
    let f0 = &frames[0];
    let mut enc = Encoder::new(f0.width, f0.height, 60, 8_000_000, 1.0).unwrap();
    // Warm up: first keyframe and slice setup.
    enc.encode(f0, true).unwrap();
    enc.encode(&frames[1], false).unwrap();
    let mut st = Stats { cpu: Duration::ZERO, copy: Duration::ZERO, sharp: Duration::ZERO, encode: Duration::ZERO, bytes: 0, n: 0 };
    let mut buf: Vec<u8> = Vec::with_capacity(f0.data.len());
    let c0 = cpu();
    for f in &frames[2..] {
        // The X11 grab copies the shared-memory segment into the frame's buffer.
        let t = Instant::now();
        buf.clear();
        buf.extend_from_slice(&f.data);
        st.copy += t.elapsed();
        let frame = Frame { width: f.width, height: f.height, stride: f.stride, format: f.format, data: std::mem::take(&mut buf) };
        if sharp {
            let t = Instant::now();
            let b = crate::lossless::to_bgra(&frame.data, frame.width, frame.height, frame.stride, false).unwrap();
            std::hint::black_box(&b);
            st.sharp += t.elapsed();
        }
        let t = Instant::now();
        let out = enc.encode(&frame, false).unwrap();
        st.encode += t.elapsed();
        st.bytes += out.map_or(0, |(d, _)| d.len());
        st.n += 1;
        buf = frame.data;
    }
    st.cpu = cpu() - c0;
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn perf_bench() {
        let paths = std::env::var("GLASS_BENCH_PNG").expect("GLASS_BENCH_PNG");
        for path in paths.split(',') {
            let base = load(path);
            println!("== {path} ({}x{})", base.width, base.height);
            let only = std::env::var("GLASS_BENCH_ONLY").ok();
            for s in [Scenario::Caret, Scenario::Typing, Scenario::Scroll] {
                if only.as_deref().is_some_and(|o| !format!("{s:?}").eq_ignore_ascii_case(o)) {
                    continue;
                }
                let fr = frames(&base, s, 122);
                for sharp in [false, true] {
                    if only.is_some() && sharp {
                        continue;
                    }
                    // Best of 3 runs.
                    let st = (0..3).map(|_| run(&fr, sharp)).min_by_key(|s| s.copy + s.sharp + s.encode).unwrap();
                    println!("{s:?}{} {st}", if sharp { "+sharp" } else { "" });
                }
            }
            // Stage split for a typing frame: conversion alone.
            let fr = frames(&base, Scenario::Typing, 40);
            let (w, h) = ((base.width) & !1, (base.height) & !1);
            let (mut y, mut u, mut v) = (vec![0; w * h], vec![0; w * h / 4], vec![0; w * h / 4]);
            let t = Instant::now();
            for f in &fr {
                crate::soft_encode::to_i420(f, 1, (w, h), &mut y, &mut u, &mut v);
            }
            println!("to_i420 alone {:.3} ms/frame", t.elapsed().as_secs_f64() * 1e3 / fr.len() as f64);
        }
    }
}

#[cfg(test)]
mod dump {
    use super::*;

    /// Writes the encoder's Annex B output for a typing sequence, for inspection.
    #[test]
    #[ignore]
    fn dump_stream() {
        let path = std::env::var("GLASS_BENCH_PNG").unwrap();
        let base = load(path.split(',').next().unwrap());
        let fr = frames(&base, Scenario::Typing, 60);
        let mut enc = Encoder::new(base.width, base.height, 60, 8_000_000, 1.0).unwrap();
        let mut out = Vec::new();
        for (i, f) in fr.iter().enumerate() {
            if let Some((d, _)) = enc.encode(f, i == 0).unwrap() {
                out.extend_from_slice(&d);
            }
        }
        std::fs::write(std::env::var("GLASS_DUMP").unwrap(), out).unwrap();
    }
}

#[cfg(test)]
mod verify {
    use super::*;

    fn psnr(a: &[u8], b: &[u8]) -> f64 {
        let mse = a.iter().zip(b).map(|(&x, &y)| (x as f64 - y as f64).powi(2)).sum::<f64>() / a.len() as f64;
        if mse == 0.0 { 99.0 } else { 10.0 * (255.0f64 * 255.0 / mse).log10() }
    }

    /// Encodes each scenario, decodes it with ffmpeg (errors fatal) and checks every
    /// picture: patched macroblocks exactly the source, the whole close to it.
    #[test]
    #[ignore]
    fn patch_frames_decode() {
        let path = std::env::var("GLASS_BENCH_PNG").unwrap();
        let base = load(path.split(',').next().unwrap());
        let (w, h) = (base.width & !1, base.height & !1);
        let mbw = w.div_ceil(16);
        for (s, patches_on) in [(Scenario::Caret, true), (Scenario::Typing, true), (Scenario::Scroll, true), (Scenario::Typing, false)] {
            let fr = frames(&base, s, 90);
            let mut enc = Encoder::new(base.width, base.height, 60, 8_000_000, 1.0).unwrap();
            if !patches_on {
                enc.patcher = None;
            }
            let mut stream = Vec::new();
            // Per picture sent: source planes, and the macroblocks a patch replaced.
            let mut sent: Vec<(Vec<u8>, Vec<u8>, Vec<u8>, Option<Vec<u32>>)> = Vec::new();
            let mut patch_frames = 0;
            for (i, f) in fr.iter().enumerate() {
                if let Some((d, _)) = enc.encode(f, i == 0).unwrap() {
                    let is_patch = d[4] == 0x01;
                    patch_frames += is_patch as usize;
                    stream.extend_from_slice(&d);
                    sent.push((enc.y.clone(), enc.u.clone(), enc.v.clone(), is_patch.then(|| enc.patched.clone())));
                }
            }
            let dir = std::env::temp_dir();
            let (inp, outp) = (dir.join("v.264"), dir.join("v.yuv"));
            std::fs::write(&inp, &stream).unwrap();
            let st = std::process::Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-err_detect", "explode", "-i"])
                .arg(&inp)
                .args(["-f", "rawvideo", "-pix_fmt", "yuv420p"])
                .arg(&outp)
                .output()
                .unwrap();
            assert!(st.status.success() && st.stderr.is_empty(), "ffmpeg: {}", String::from_utf8_lossy(&st.stderr));
            let yuv = std::fs::read(&outp).unwrap();
            let fsz = w * h * 3 / 2;
            assert_eq!(yuv.len(), fsz * sent.len(), "{s:?}: decoded picture count");
            let mut worst = 99.0f64;
            for (k, (y, u, v, mbs)) in sent.iter().enumerate() {
                let d = &yuv[k * fsz..(k + 1) * fsz];
                let (dy, du, dv) = (&d[..w * h], &d[w * h..w * h * 5 / 4], &d[w * h * 5 / 4..]);
                for &mb in mbs.iter().flatten() {
                    let (mx, my) = ((mb as usize % mbw) * 16, (mb as usize / mbw) * 16);
                    for yy in my..(my + 16).min(h) {
                        for xx in mx..(mx + 16).min(w) {
                            assert_eq!(dy[yy * w + xx], y[yy * w + xx].max(1), "{s:?} pic {k} mb {mb} luma");
                        }
                    }
                    for yy in my / 2..(my / 2 + 8).min(h / 2) {
                        for xx in mx / 2..(mx / 2 + 8).min(w / 2) {
                            assert_eq!(du[yy * w / 2 + xx], u[yy * w / 2 + xx].max(1), "{s:?} pic {k} mb {mb} cb");
                            assert_eq!(dv[yy * w / 2 + xx], v[yy * w / 2 + xx].max(1), "{s:?} pic {k} mb {mb} cr");
                        }
                    }
                }
                worst = worst.min(psnr(dy, y)).min(psnr(du, u)).min(psnr(dv, v));
            }
            println!(
                "{s:?} patches {}: {} pictures, {patch_frames} patch frames, {} bytes, worst PSNR {worst:.1} dB",
                if patches_on { "on" } else { "off" },
                sent.len(),
                stream.len()
            );
        }
    }
}

#[cfg(test)]
mod timeline {
    use super::*;

    /// Ten seconds of a desktop as capture delivers it (a frame per change): typing at
    /// `cps` characters a second (0: none) with the caret blinking every 500 ms.
    fn session(base: &Frame, cps: usize) -> Vec<Frame> {
        let (w, h) = (base.width, base.height);
        let sx = |v: usize| v * w / 1920;
        let sy = |v: usize| v * h / 1080;
        let (cw, chh) = (9, 19);
        let mut cur = base.data.clone();
        let mut out = Vec::new();
        let (mut typed, mut caret_on) = (0usize, true);
        let line = (sx(400), sy(1020));
        let draw_caret = |cur: &mut Vec<u8>, x: usize, on: bool| {
            for y in line.1..line.1 + 17 {
                for xx in x..x + 2 {
                    let p = (y * w + xx) * 4;
                    let v = if on { 0xd4 } else { 0x1e };
                    cur[p..p + 3].copy_from_slice(&[v, v, v]);
                }
            }
        };
        // Events on a 1 ms clock.
        for t in 0..10_000usize {
            let key = cps > 0 && t % (1000 / cps) == 0;
            let blink = t % 500 == 0;
            if !key && !blink {
                continue;
            }
            let x = line.0 + typed * cw;
            if key {
                draw_caret(&mut cur, x, false);
                let (gx, gy) = (sx(400) + (typed * 7 % 60) * cw, sy(126));
                for r in 0..chh {
                    let s0 = ((gy + r) * w + gx) * 4;
                    let d0 = ((line.1 + r) * w + x) * 4;
                    let glyph = base.data[s0..s0 + cw * 4].to_vec();
                    cur[d0..d0 + cw * 4].copy_from_slice(&glyph);
                }
                typed = (typed + 1) % 100;
                caret_on = true;
            } else {
                caret_on = !caret_on;
            }
            draw_caret(&mut cur, line.0 + typed * cw, caret_on);
            out.push(Frame { width: w, height: h, stride: w * 4, format: base.format, data: cur.clone() });
        }
        out
    }

    #[test]
    #[ignore]
    fn timeline_bench() {
        let paths = std::env::var("GLASS_BENCH_PNG").unwrap();
        for path in paths.split(',') {
            let base = load(path);
            println!("== {}x{}", base.width, base.height);
            for (name, cps) in [("caret only", 0), ("typing 8 cps", 8)] {
                let fr = session(&base, cps);
                for budget in [0usize, 8, 16, 32] {
                    let best = (0..3)
                        .map(|_| {
                            let mut enc = Encoder::new(base.width, base.height, 60, 8_000_000, 1.0).unwrap();
                            if budget == 0 {
                                enc.patcher = None;
                            }
                            enc.patch_max = budget;
                            // The first picture (a keyframe) isn't counted.
                            enc.encode(&base, true).unwrap();
                            let (mut bytes, mut full) = (0usize, 0usize);
                            let (c0, t0) = (cpu(), Instant::now());
                            for f in &fr {
                                if let Some((d, _)) = enc.encode(f, false).unwrap() {
                                    bytes += d.len();
                                    full += (d[4] != 0x01) as usize;
                                }
                            }
                            (cpu() - c0, t0.elapsed(), bytes, full)
                        })
                        .min_by_key(|r| r.0)
                        .unwrap();
                    let (c, wall, bytes, full) = best;
                    println!(
                        "{name:13} {:12} frames {:3} | OpenH264 runs {:3} | CPU {:7.1} ms in 10 s ({:5.2} ms/frame) | wall {:6.1} ms | {:7.1} kbit/s",
                        if budget == 0 { "baseline".to_string() } else { format!("patch<={budget}") },
                        fr.len(),
                        full,
                        c.as_secs_f64() * 1e3,
                        c.as_secs_f64() * 1e3 / fr.len() as f64,
                        wall.as_secs_f64() * 1e3,
                        bytes as f64 * 8.0 / 10.0 / 1000.0,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod sharp {
    use super::*;
    use crate::lossless::{RawFrame, dirty_rect, encode_png};

    /// The screenshot as BGRA, tiled `n`×`n` (n 2 of a 2560×1440 one is a 5K Retina screen).
    pub fn raw(base: &Frame, n: usize) -> RawFrame {
        let (w, h) = (base.width * n, base.height * n);
        let mut bgra = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = ((y % base.height) * base.width + x % base.width) * 4;
                let d = (y * w + x) * 4;
                bgra[d..d + 3].copy_from_slice(&base.data[s..s + 3]);
                bgra[d + 3] = 255;
            }
        }
        RawFrame { width: w, height: h, bgra, capture_us: 0 }
    }

    pub fn time<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
        let mut best = f64::MAX;
        let mut last = None;
        for _ in 0..runs {
            let t = Instant::now();
            last = Some(std::hint::black_box(f()));
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
        }
        (best, last.unwrap())
    }

    #[test]
    #[ignore]
    fn sharp_bench() {
        use crate::lossless::{dirty_rects, encode_pngs, strips};
        let paths = std::env::var("GLASS_BENCH_PNG").unwrap();
        for (path, n) in paths.split(',').flat_map(|p| [(p, 1), (p, 2)]) {
            let base = load(path);
            if n == 2 && base.width < 2560 {
                continue;
            }
            let f = raw(&base, n);
            let (w, h) = (f.width, f.height);
            println!("== {w}x{h}");
            let flip = |g: &mut RawFrame, x0: usize, y0: usize, cw: usize, ch: usize| {
                for y in y0..(y0 + ch).min(h) {
                    for x in x0..(x0 + cw).min(w) {
                        g.bgra[(y * w + x) * 4] ^= 0x55;
                    }
                }
            };
            let s = |v: usize| v * w / 1920;
            let scenarios: Vec<(&str, Box<dyn Fn(&mut RawFrame)>)> = vec![
                ("caret + clock", Box::new(|g: &mut RawFrame| {
                    flip(g, s(700), s(600), 2 * n, 17 * n);
                    flip(g, w - s(80), 4, s(60), 14 * n);
                })),
                ("typed word + clock", Box::new(|g: &mut RawFrame| {
                    flip(g, s(400), s(800), s(90), 19 * n);
                    flip(g, w - s(80), 4, s(60), 14 * n);
                })),
                ("dialog + clock", Box::new(|g: &mut RawFrame| {
                    flip(g, s(700), s(300), s(600), s(400));
                    flip(g, w - s(80), 4, s(60), 14 * n);
                })),
                ("editor scrolled", Box::new(|g: &mut RawFrame| {
                    flip(g, s(276), s(35), s(1124), s(1020));
                })),
                ("whole screen", Box::new(|g: &mut RawFrame| flip(g, 0, 0, w, h))),
            ];
            for (name, change) in &scenarios {
                let mut g = RawFrame { width: w, height: h, bgra: f.bgra.clone(), capture_us: 0 };
                change(&mut g);
                let (t_old, png_old) = time(3, || {
                    let r = dirty_rect(Some(&f), &g).unwrap();
                    encode_png(&g, r).unwrap()
                });
                let (t_new, (nparts, bytes)) = time(3, || {
                    let parts = strips(&dirty_rects(Some(&f), &g), (w, h));
                    let pngs = encode_pngs(&g, &parts).unwrap();
                    (parts.len(), pngs.iter().map(Vec::len).sum::<usize>())
                });
                println!(
                    "{name:18} before {t_old:7.1} ms {:7} kB | after {t_new:7.1} ms {:7} kB in {nparts:2} parts | {:5.1}x faster, {:6.1}x fewer bytes",
                    png_old.len() / 1024,
                    bytes / 1024,
                    t_old / t_new,
                    png_old.len() as f64 / bytes as f64
                );
            }
        }
    }
}
