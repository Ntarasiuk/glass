//! Lossless refresh, the 4:4:4 half of sharp text. Video is 4:2:0 (4:2:2 at best on
//! macOS), so coloured text and thin lines are never quite exact. Once a screen has been
//! still for a moment, a viewer with sharp text on also gets the picture itself, as a PNG:
//! full colour, every pixel exact. After the first whole picture only the part that changed
//! since the last one is sent. The viewer keeps it on top until the screen really changes
//! (video frames that only refine an unchanged picture carry `FLAG_REFRESH`).
//!
//! On macOS capture switches to BGRA while sharp text is on, so the last captured image is
//! the exact picture. Linux sends the BGRx frames PipeWire captured, unconverted.
//! WebRTC viewers get it over the bridged "uni" data channel. RTP (`<video>`) viewers that
//! can tell which picture a frame shows (crate::rtp::stamp) get it too, drawn over the video;
//! each picture names the newest change sent before it (`rtp`), so one overtaken on its way
//! isn't shown.
//!
//! Stream layout (host -> client, unidirectional): `STREAM_LOSSLESS`, u32 LE header length,
//! JSON [`Header`], then the PNG.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;

use crate::control::STREAM_LOSSLESS;

/// A captured picture, 4 bytes per pixel (B, G, R, X), rows packed.
pub struct RawFrame {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
    /// Host clock when it was captured (as video `capture_us`).
    pub capture_us: u64,
}

/// x, y, width, height in pixels.
pub type Rect = [usize; 4];

/// How long a screen must stay unchanged before it's sent losslessly.
pub const STILL: Duration = Duration::from_millis(300);
/// At most this often per stream.
pub const MIN_GAP: Duration = Duration::from_millis(500);
/// Pictures bigger than this (compressed) aren't sent: video is good enough then.
pub const MAX_BYTES: usize = 8 << 20;
const TICK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Header {
    pub stream: u8,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// The whole picture's size (the part goes at x, y of it).
    pub fw: usize,
    pub fh: usize,
    pub capture_us: u64,
    /// RTP viewers: the RTP timestamp of the newest change sent before this picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rtp: Option<u32>,
    /// How many parts this refresh came in (left out for one): viewers show them together, so
    /// none is seen next to what was there before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<usize>,
}

/// The smallest rectangle covering every pixel that differs, `None` when they're the same.
/// A different size (or nothing before) means the whole picture.
#[cfg_attr(not(test), allow(dead_code))]
pub fn dirty_rect(prev: Option<&RawFrame>, cur: &RawFrame) -> Option<Rect> {
    let whole = Some([0, 0, cur.width, cur.height]);
    let Some(prev) = prev else { return whole };
    if prev.width != cur.width || prev.height != cur.height {
        return whole;
    }
    let row = cur.width * 4;
    let rows_differ = |y: usize| prev.bgra[y * row..][..row] != cur.bgra[y * row..][..row];
    let top = (0..cur.height).find(|&y| rows_differ(y))?;
    let bottom = (top..cur.height).rev().find(|&y| rows_differ(y)).unwrap_or(top);
    let (mut left, mut right) = (cur.width, 0);
    for y in top..=bottom {
        let (a, b) = (&prev.bgra[y * row..][..row], &cur.bgra[y * row..][..row]);
        if a == b {
            continue;
        }
        let differs = |x: usize| a[x * 4..x * 4 + 3] != b[x * 4..x * 4 + 3];
        if let Some(l) = (0..left.min(cur.width)).find(|&x| differs(x)) {
            left = l;
        }
        if let Some(r) = (right..cur.width).rev().find(|&x| differs(x)) {
            right = right.max(r);
        }
    }
    if left > right {
        // Only the unused fourth byte changed.
        return None;
    }
    Some([left, top, right - left + 1, bottom - top + 1])
}

/// Same picture (colour bytes only)?
pub fn same(a: &RawFrame, b: &RawFrame) -> bool {
    if a.width != b.width || a.height != b.height {
        return false;
    }
    // Whole rows first (memcmp); only a row that differs is looked at colour by colour.
    let row = a.width * 4;
    a.bgra.chunks_exact(row).zip(b.bgra.chunks_exact(row)).all(|(x, y)| {
        x == y || x.chunks_exact(4).zip(y.chunks_exact(4)).all(|(p, q)| p[..3] == q[..3])
    })
}

/// Side of the tiles changes are found in before they're tightened to the pixel.
const TILE: usize = 32;
/// At most this many rectangles per refresh; more are merged (least added area first).
pub const MAX_RECTS: usize = 8;

/// The parts of `cur` that differ from `prev` (colour bytes only), as up to [`MAX_RECTS`]
/// rectangles, each as tight as the pixels that changed in it; empty when nothing did.
/// One bounding box would cover everything between two changes far apart (a caret and a
/// clock): most of the screen, sent again for a few pixels.
pub fn dirty_rects(prev: Option<&RawFrame>, cur: &RawFrame) -> Vec<Rect> {
    let (w, h) = (cur.width, cur.height);
    let Some(prev) = prev.filter(|p| p.width == w && p.height == h) else {
        return vec![[0, 0, w, h]];
    };
    let row = w * 4;
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut tiles = vec![false; cols * rows];
    for y in 0..h {
        let (a, b) = (&prev.bgra[y * row..][..row], &cur.bgra[y * row..][..row]);
        if a == b {
            continue;
        }
        let ty = y / TILE;
        for tx in 0..cols {
            if tiles[ty * cols + tx] {
                continue;
            }
            let (s, e) = (tx * TILE * 4, ((tx + 1) * TILE * 4).min(row));
            if a[s..e] != b[s..e] && a[s..e].chunks_exact(4).zip(b[s..e].chunks_exact(4)).any(|(p, q)| p[..3] != q[..3]) {
                tiles[ty * cols + tx] = true;
            }
        }
    }
    // Runs of changed tiles in each tile row, then runs with the same columns stacked.
    let mut rects: Vec<[usize; 4]> = Vec::new(); // tile units: x0, y0, x1, y1
    for ty in 0..rows {
        let mut tx = 0;
        while tx < cols {
            if !tiles[ty * cols + tx] {
                tx += 1;
                continue;
            }
            let x0 = tx;
            while tx < cols && tiles[ty * cols + tx] {
                tx += 1;
            }
            match rects.iter_mut().find(|r| r[0] == x0 && r[2] == tx && r[3] == ty) {
                Some(r) => r[3] = ty + 1,
                None => rects.push([x0, ty, tx, ty + 1]),
            }
        }
    }
    while rects.len() > MAX_RECTS {
        let area = |r: &[usize; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        let union = |a: &[usize; 4], b: &[usize; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
        let mut best = (usize::MAX, 0, 1);
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let added = area(&union(&rects[i], &rects[j])).saturating_sub(area(&rects[i]) + area(&rects[j]));
                if added < best.0 {
                    best = (added, i, j);
                }
            }
        }
        let b = rects.swap_remove(best.2);
        rects[best.1] = union(&rects[best.1], &b);
    }
    // Merging can make rectangles overlap; that only sends some pixels twice.
    rects
        .into_iter()
        .filter_map(|[x0, y0, x1, y1]| {
            let px = [x0 * TILE, y0 * TILE, (x1 * TILE).min(w) - x0 * TILE, (y1 * TILE).min(h) - y0 * TILE];
            tighten(prev, cur, px)
        })
        .collect()
}

/// The smallest rectangle inside `r` covering every colour byte that differs.
fn tighten(prev: &RawFrame, cur: &RawFrame, [x, y, w, h]: Rect) -> Option<Rect> {
    let row = cur.width * 4;
    fn line(f: &RawFrame, row: usize, x: usize, w: usize, yy: usize) -> &[u8] {
        &f.bgra[yy * row + x * 4..][..w * 4]
    }
    let line = |f, yy| line(f, row, x, w, yy);
    let differs = |yy: usize, xx: usize| line(prev, yy)[xx * 4..xx * 4 + 3] != line(cur, yy)[xx * 4..xx * 4 + 3];
    let row_differs = |yy: usize| line(prev, yy) != line(cur, yy) && (0..w).any(|xx| differs(yy, xx));
    let top = (y..y + h).find(|&yy| row_differs(yy))?;
    let bottom = (top..y + h).rev().find(|&yy| row_differs(yy))?;
    let (mut left, mut right) = (w, 0);
    for yy in top..=bottom {
        if line(prev, yy) == line(cur, yy) {
            continue;
        }
        if let Some(l) = (0..left).find(|&xx| differs(yy, xx)) {
            left = l;
        }
        if let Some(r) = (right..w).rev().find(|&xx| differs(yy, xx)) {
            right = right.max(r);
        }
    }
    (left <= right).then(|| [x + left, top, right - left + 1, bottom - top + 1])
}

/// Rows per strip a big part is cut into, so strips compress in parallel.
const STRIP_PIXELS: usize = 1 << 19;

/// `rects` cut into horizontal strips of about [`STRIP_PIXELS`] each. A whole picture of
/// `fw`×`fh` stays whole: viewers take parts only on top of a whole picture of that size.
pub fn strips(rects: &[Rect], (fw, fh): (usize, usize)) -> Vec<Rect> {
    let mut out = Vec::new();
    for &[x, y, w, h] in rects {
        if [x, y, w, h] == [0, 0, fw, fh] {
            out.push([x, y, w, h]);
            continue;
        }
        let rows = (STRIP_PIXELS / w.max(1)).max(16);
        let mut y0 = y;
        while y0 < y + h {
            let hh = rows.min(y + h - y0);
            out.push([x, y0, w, hh]);
            y0 += hh;
        }
    }
    out
}

/// PNGs of `rects` of the frame, compressed in parallel.
pub fn encode_pngs(frame: &RawFrame, rects: &[Rect]) -> Result<Vec<Vec<u8>>> {
    if rects.len() < 2 {
        return rects.iter().map(|&r| encode_png(frame, r)).collect();
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut out: Vec<Option<Result<Vec<u8>>>> = (0..rects.len()).map(|_| None).collect();
    let slots: Vec<std::sync::Mutex<&mut Option<Result<Vec<u8>>>>> = out.iter_mut().map(std::sync::Mutex::new).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.min(rects.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&r) = rects.get(i) else { break };
                    **slots[i].lock().unwrap() = Some(encode_png(frame, r));
                }
            });
        }
    });
    drop(slots);
    out.into_iter().map(|o| o.expect("every part is encoded")).collect()
}

/// A PNG (RGB, 8-bit) of `rect` of the frame. Fast compression: this runs per refresh.
pub fn encode_png(frame: &RawFrame, [x, y, w, h]: Rect) -> Result<Vec<u8>> {
    anyhow::ensure!(x + w <= frame.width && y + h <= frame.height && w > 0 && h > 0, "bad rect");
    let mut rgb = vec![0u8; w * h * 3];
    for (row, out) in (y..y + h).zip(rgb.chunks_exact_mut(w * 3)) {
        let line = &frame.bgra[(row * frame.width + x) * 4..][..w * 4];
        for (px, o) in line.chunks_exact(4).zip(out.chunks_exact_mut(3)) {
            o.copy_from_slice(&[px[2], px[1], px[0]]);
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_filter(png::FilterType::Sub);
        enc.write_header()?.write_image_data(&rgb)?;
    }
    Ok(out)
}

/// The PNG with a colour profile (iCCP chunk, right after IHDR), so a browser shows a
/// wide-colour (Display P3) picture as captured instead of reading it as sRGB.
pub fn with_icc(png: &[u8], icc: &[u8]) -> Vec<u8> {
    // Signature (8) + IHDR chunk (4 length + 4 type + 13 data + 4 CRC).
    const AFTER_IHDR: usize = 8 + 25;
    if png.len() < AFTER_IHDR || &png[12..16] != b"IHDR" {
        return png.to_vec();
    }
    let mut data = b"Display P3\0\0".to_vec(); // profile name, then compression method 0
    data.extend_from_slice(&zlib_stored(icc));
    let mut chunk = Vec::with_capacity(data.len() + 12);
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let typed_start = chunk.len();
    chunk.extend_from_slice(b"iCCP");
    chunk.extend_from_slice(&data);
    let crc = crc32(&chunk[typed_start..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    let mut out = Vec::with_capacity(png.len() + chunk.len());
    out.extend_from_slice(&png[..AFTER_IHDR]);
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&png[AFTER_IHDR..]);
    out
}

/// A zlib stream of `bytes` in stored (uncompressed) blocks: a profile is a few hundred
/// bytes, so compressing it isn't worth a dependency.
fn zlib_stored(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = bytes.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + x as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// The bytes of one lossless stream: tag, header length, header, PNG.
pub fn stream_bytes(header: &Header, png: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(header).expect("header serializes");
    let mut out = Vec::with_capacity(5 + json.len() + png.len());
    out.push(STREAM_LOSSLESS);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(png);
    out
}

/// One stream's state for one viewer.
#[derive(Default)]
struct Track {
    /// Which display this stream number shows: another one means starting over.
    display: Option<u32>,
    generation: Option<u64>,
    /// The newest picture seen and when it last changed.
    latest: Option<Arc<RawFrame>>,
    changed: Option<Instant>,
    /// The picture this viewer was last sent (what its copy matches). Set once it has gone.
    sent: Option<Arc<RawFrame>>,
    /// When one last went, or was tried.
    sent_at: Option<Instant>,
    /// This picture came out too big to send: not worth trying again until it changes.
    too_big: bool,
}

impl Track {
    /// What's shown in this stream is `display`, from now on.
    fn showing(&mut self, display: u32) {
        if self.display != Some(display) {
            *self = Track { display: Some(display), ..Track::default() };
        }
    }
}

/// What to send for one stream now, if anything; advances `t`. `t.sent` is for the caller to
/// set, once it has gone.
fn step(t: &mut Track, generation: u64, read: impl FnOnce() -> Option<Arc<RawFrame>>, now: Instant) -> Option<(Arc<RawFrame>, Vec<Rect>)> {
    if t.generation != Some(generation) {
        // (This generation counts as read only once it has been, or it would never be again.)
        let cur = read()?;
        t.generation = Some(generation);
        // A new capture of the same picture (or only the cursor blinking off-screen) isn't a change.
        if !t.latest.as_ref().is_some_and(|l| same(l, &cur)) {
            t.changed = Some(now);
            t.too_big = false;
        }
        t.latest = Some(cur);
    }
    let latest = t.latest.clone()?;
    if t.too_big || now.duration_since(t.changed?) < STILL || t.sent_at.is_some_and(|s| now.duration_since(s) < MIN_GAP) {
        return None;
    }
    let rects = dirty_rects(t.sent.as_deref(), &latest);
    if rects.is_empty() {
        return None;
    }
    t.sent_at = Some(now);
    Some((latest, rects))
}

/// Sends lossless refreshes to one session while `wanted()` says so. Ends with the session.
/// `stamps`: its video goes as RTP, and these are the changes sent.
pub async fn run(
    conn: wtransport::Connection,
    shared: Arc<crate::server::Shared>,
    wanted: impl Fn() -> bool,
    reset: Arc<std::sync::atomic::AtomicBool>,
    stamps: Option<Arc<crate::rtp::Stamps>>,
) {
    let mut tracks: Vec<Track> = Vec::new();
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = conn.closed() => return,
            _ = tick.tick() => {}
        }
        if !wanted() {
            tracks.clear(); // its copy is stale once video takes over again
            continue;
        }
        if reset.swap(false, std::sync::atomic::Ordering::Relaxed) {
            tracks.iter_mut().for_each(|t| t.sent = None);
        }
        let streams = shared.video.streams();
        tracks.resize_with(streams.len(), Track::default);
        for (i, t) in tracks.iter_mut().enumerate() {
            t.showing(streams[i].id);
            let Some(generation) = shared.video.frame_generation(i as u8) else { continue };
            // Read before the picture: a change sent after this is then newer than it.
            let rtp = match &stamps {
                Some(stamps) => match stamps.latest(i as u8) {
                    Some(ts) => Some(ts),
                    None => continue, // nothing of this stream has reached the viewer yet
                },
                None => None,
            };
            let video = shared.video.clone();
            let now = Instant::now();
            let Some((frame, rects)) = step(t, generation, || video.raw_frame(i as u8), now) else { continue };
            let icc = video.icc(i as u8);
            // Big parts in strips, so they compress on several cores at once.
            let parts = strips(&rects, (frame.width, frame.height));
            let encoded = tokio::task::spawn_blocking(move || {
                encode_pngs(&frame, &parts).map(|pngs| {
                    let pngs: Vec<Vec<u8>> = match &icc {
                        Some(icc) => pngs.iter().map(|p| with_icc(p, icc)).collect(),
                        None => pngs,
                    };
                    (frame, parts, pngs)
                })
            })
            .await;
            let Ok(Ok((frame, parts, pngs))) = encoded else { continue };
            if pngs.iter().map(Vec::len).sum::<usize>() > MAX_BYTES {
                // Whole next time, once it has changed: the same picture won't be any smaller.
                t.sent = None;
                t.too_big = true;
                continue;
            }
            let mut failed = None;
            for (rect, png) in parts.iter().zip(&pngs) {
                let header = Header {
                    stream: i as u8,
                    x: rect[0],
                    y: rect[1],
                    w: rect[2],
                    h: rect[3],
                    fw: frame.width,
                    fh: frame.height,
                    capture_us: frame.capture_us,
                    rtp,
                    parts: (parts.len() > 1).then_some(parts.len()),
                };
                if let Err(e) = send(&conn, &stream_bytes(&header, png)).await {
                    failed = Some(e);
                    break;
                }
            }
            match failed {
                None => t.sent = Some(frame),
                Some(e) => {
                    tracing::debug!("lossless refresh: {e:#}");
                    t.sent = None;
                }
            }
        }
    }
}

async fn send(conn: &wtransport::Connection, bytes: &[u8]) -> Result<()> {
    let mut stream = conn.open_uni().await?.await?;
    stream.write_all(bytes).await?;
    stream.finish().await?;
    Ok(())
}

/// A tightly packed BGRA copy of a captured BGRx or RGBx picture (rows `stride` bytes
/// apart), for lossless refresh from capture paths that hand over raw memory (Linux).
pub fn to_bgra(data: &[u8], width: usize, height: usize, stride: usize, rgb: bool) -> Option<Vec<u8>> {
    if stride < width * 4 || data.len() < stride * height.saturating_sub(1) + width * 4 {
        return None;
    }
    // Written into a sized buffer, pixel by pixel with fixed offsets, so it vectorises
    // (pushing a pixel at a time didn't: this runs for every frame while sharp text is on).
    let row_bytes = width * 4;
    let mut out = vec![0u8; row_bytes * height];
    for (row, dst) in data.chunks(stride).take(height).zip(out.chunks_exact_mut(row_bytes)) {
        let src = &row[..row_bytes];
        if rgb {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d.copy_from_slice(&[s[2], s[1], s[0], 255]);
            }
        } else {
            for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d.copy_from_slice(&[s[0], s[1], s[2], 255]);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_bgrx_and_rgbx_rows_into_bgra() {
        // 2×2, stride 12 (4 bytes of padding per row).
        let bgrx = [1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, 7, 8, 9, 0, 10, 11, 12, 0, 9, 9, 9, 9];
        assert_eq!(
            to_bgra(&bgrx, 2, 2, 12, false).unwrap(),
            vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
        assert_eq!(&to_bgra(&bgrx, 2, 2, 12, true).unwrap()[..4], &[3, 2, 1, 255]);
        assert!(to_bgra(&bgrx[..10], 2, 2, 12, false).is_none());
    }

    fn frame(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> RawFrame {
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let [b, g, r] = f(x, y);
                bgra.extend_from_slice(&[b, g, r, 255]);
            }
        }
        RawFrame { width: w, height: h, bgra, capture_us: 1 }
    }

    #[test]
    fn dirty_rect_covers_exactly_the_change() {
        let a = frame(64, 32, |_, _| [10, 20, 30]);
        let b = frame(64, 32, |x, y| if (5..9).contains(&x) && (3..20).contains(&y) { [1, 2, 3] } else { [10, 20, 30] });
        assert_eq!(dirty_rect(None, &a), Some([0, 0, 64, 32]));
        assert_eq!(dirty_rect(Some(&a), &a), None);
        assert_eq!(dirty_rect(Some(&a), &b), Some([5, 3, 4, 17]));
        assert!(same(&a, &a) && !same(&a, &b));
        let small = frame(32, 32, |_, _| [10, 20, 30]);
        assert_eq!(dirty_rect(Some(&a), &small), Some([0, 0, 32, 32]), "new size: all of it");
        let mut x_only = a.bgra.clone();
        x_only[3] = 0;
        let x_only = RawFrame { bgra: x_only, ..frame(64, 32, |_, _| [10, 20, 30]) };
        assert_eq!(dirty_rect(Some(&a), &x_only), None, "the padding byte isn't colour");
    }

    #[test]
    fn changes_far_apart_go_as_separate_tight_rects() {
        let a = frame(256, 128, |x, y| [x as u8, y as u8, 7]);
        let mut b = frame(256, 128, |x, y| [x as u8, y as u8, 7]);
        let mut paint = |x0: usize, y0: usize, w: usize, h: usize| {
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    b.bgra[(y * 256 + x) * 4 + 2] ^= 0xff;
                }
            }
        };
        paint(3, 5, 2, 17); // a caret
        paint(200, 100, 40, 9); // a clock
        let mut rects = dirty_rects(Some(&a), &b);
        rects.sort();
        assert_eq!(rects, vec![[3, 5, 2, 17], [200, 100, 40, 9]]);
        assert!(dirty_rects(Some(&a), &a).is_empty());
        assert_eq!(dirty_rects(None, &a), vec![[0, 0, 256, 128]]);
        let mut x_only = frame(256, 128, |x, y| [x as u8, y as u8, 7]);
        x_only.bgra[3] = 0;
        assert!(dirty_rects(Some(&a), &x_only).is_empty(), "the padding byte isn't colour");
        assert!(same(&a, &x_only) && !same(&a, &b));
    }

    #[test]
    fn many_changes_merge_into_few_rects_that_cover_them_all() {
        let a = frame(640, 320, |_, _| [0, 0, 0]);
        // A grid of dots, one per tile: far more than MAX_RECTS.
        let b = frame(640, 320, |x, y| if x % 40 == 1 && y % 40 == 1 { [255, 255, 255] } else { [0, 0, 0] });
        let rects = dirty_rects(Some(&a), &b);
        assert!(!rects.is_empty() && rects.len() <= MAX_RECTS);
        for y in 0..320 {
            for x in 0..640 {
                if x % 40 == 1 && y % 40 == 1 {
                    assert!(rects.iter().any(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]), "({x},{y}) uncovered");
                }
            }
        }
    }

    #[test]
    fn strips_cover_a_rect_exactly_and_encode_in_parallel() {
        let f = frame(2048, 700, |x, y| [(x * 3) as u8, (y * 5) as u8, (x ^ y) as u8]);
        let parts = strips(&[[10, 20, 2000, 600]], (2048, 700));
        assert_eq!(strips(&[[0, 0, 2048, 700]], (2048, 700)), vec![[0, 0, 2048, 700]], "a whole picture stays whole");
        assert!(parts.len() > 1);
        assert_eq!(parts.iter().map(|p| p[3]).sum::<usize>(), 600);
        assert!(parts.windows(2).all(|w| w[0][1] + w[0][3] == w[1][1]));
        let pngs = encode_pngs(&f, &parts).unwrap();
        for (p, png) in parts.iter().zip(&pngs) {
            assert_eq!(png, &encode_png(&f, *p).unwrap());
        }
    }

    #[test]
    fn png_round_trips_every_pixel() {
        let f = frame(40, 30, |x, y| [(x * 6) as u8, (y * 8) as u8, ((x + y) * 3) as u8]);
        let png = encode_png(&f, [3, 4, 20, 10]).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (20, 10));
        for (i, px) in buf[..info.buffer_size()].chunks_exact(3).enumerate() {
            let (x, y) = (3 + i % 20, 4 + i / 20);
            let src = &f.bgra[(y * 40 + x) * 4..][..3];
            assert_eq!(px, &[src[2], src[1], src[0]], "pixel {x},{y}");
        }
        assert!(encode_png(&f, [30, 0, 20, 10]).is_err());
    }

    #[test]
    fn a_colour_profile_rides_along_and_the_png_still_reads() {
        let f = RawFrame { width: 32, height: 16, bgra: vec![200; 32 * 16 * 4], capture_us: 0 };
        let png = encode_png(&f, [0, 0, 32, 16]).unwrap();
        let icc: Vec<u8> = (0..600u32).map(|i| (i * 7) as u8).collect();
        let tagged = with_icc(&png, &icc);
        let reader = png::Decoder::new(std::io::Cursor::new(&tagged)).read_info().unwrap();
        assert_eq!(reader.info().icc_profile.as_deref(), Some(&icc[..]));
        assert_eq!(reader.info().width, 32);
    }

    #[test]
    fn waits_for_stillness_then_sends_whole_then_only_changes() {
        let a = Arc::new(frame(16, 16, |_, _| [0, 0, 0]));
        let b = Arc::new(frame(16, 16, |x, _| if x == 7 { [9, 9, 9] } else { [0, 0, 0] }));
        let t0 = Instant::now();
        let mut t = Track::default();
        assert!(step(&mut t, 1, || Some(a.clone()), t0).is_none(), "just changed");
        // Same picture captured again: still counts as still.
        assert!(step(&mut t, 2, || Some(a.clone()), t0 + Duration::from_millis(200)).is_none());
        let (sent, rect) = step(&mut t, 2, || None, t0 + STILL).unwrap();
        assert_eq!(rect, vec![[0, 0, 16, 16]]);
        t.sent = Some(sent);
        assert!(step(&mut t, 2, || None, t0 + Duration::from_secs(5)).is_none(), "already sent");
        let t1 = t0 + Duration::from_secs(6);
        assert!(step(&mut t, 3, || Some(b.clone()), t1).is_none());
        let (_, rect) = step(&mut t, 3, || None, t1 + STILL).unwrap();
        assert_eq!(rect, vec![[7, 0, 1, 16]]);
    }

    #[test]
    fn what_never_went_isnt_taken_for_what_the_viewer_has() {
        let a = Arc::new(frame(16, 16, |_, _| [0, 0, 0]));
        let b = Arc::new(frame(16, 16, |x, _| if x == 7 { [9, 9, 9] } else { [0, 0, 0] }));
        let t0 = Instant::now();
        let mut t = Track::default();
        step(&mut t, 1, || Some(a.clone()), t0);
        // The picture was chosen, but encoding it failed: nothing went.
        let (_, rect) = step(&mut t, 1, || None, t0 + STILL).unwrap();
        assert_eq!(rect, vec![[0, 0, 16, 16]]);
        assert!(t.sent.is_none());
        // So the next is compared with what the viewer really has: nothing.
        let t1 = t0 + Duration::from_secs(1);
        step(&mut t, 2, || Some(b.clone()), t1);
        let (_, rect) = step(&mut t, 2, || None, t1 + STILL).unwrap();
        assert_eq!(rect, vec![[0, 0, 16, 16]], "whole, not just what changed since the failed one");
    }

    #[test]
    fn a_picture_that_cant_be_read_is_read_again() {
        let a = Arc::new(frame(16, 16, |_, _| [0, 0, 0]));
        let t0 = Instant::now();
        let mut t = Track::default();
        assert!(step(&mut t, 1, || None, t0).is_none());
        // Same generation, and now it can be: not skipped until the next one.
        assert!(step(&mut t, 1, || Some(a.clone()), t0).is_none());
        assert!(step(&mut t, 1, || None, t0 + STILL).is_some());
    }

    #[test]
    fn a_picture_too_big_to_send_isnt_encoded_over_and_over() {
        let a = Arc::new(frame(16, 16, |_, _| [0, 0, 0]));
        let b = Arc::new(frame(16, 16, |_, _| [9, 9, 9]));
        let t0 = Instant::now();
        let mut t = Track::default();
        step(&mut t, 1, || Some(a.clone()), t0);
        assert!(step(&mut t, 1, || None, t0 + STILL).is_some());
        t.too_big = true;
        assert!(step(&mut t, 1, || None, t0 + Duration::from_secs(60)).is_none());
        // Captured again but the same: still too big.
        assert!(step(&mut t, 2, || Some(a.clone()), t0 + Duration::from_secs(61)).is_none());
        assert!(step(&mut t, 2, || None, t0 + Duration::from_secs(62)).is_none());
        // Changed: worth a try once it's still.
        let t1 = t0 + Duration::from_secs(63);
        step(&mut t, 3, || Some(b.clone()), t1);
        assert!(step(&mut t, 3, || None, t1 + STILL).is_some());
    }

    #[test]
    fn another_display_in_the_stream_starts_over() {
        let a = Arc::new(frame(16, 16, |_, _| [0, 0, 0]));
        let b = Arc::new(frame(16, 16, |x, _| if x == 7 { [9, 9, 9] } else { [0, 0, 0] }));
        let t0 = Instant::now();
        let mut t = Track::default();
        t.showing(1);
        step(&mut t, 1, || Some(a.clone()), t0);
        let (sent, _) = step(&mut t, 1, || None, t0 + STILL).unwrap();
        t.sent = Some(sent);
        t.showing(1);
        assert!(t.sent.is_some(), "the same display carries on");
        // Same size, nearly the same picture: what the viewer has isn't of this one.
        t.showing(2);
        assert!(t.sent.is_none());
        let t1 = t0 + Duration::from_secs(5);
        step(&mut t, 2, || Some(b.clone()), t1);
        let (_, rect) = step(&mut t, 2, || None, t1 + STILL).unwrap();
        assert_eq!(rect, vec![[0, 0, 16, 16]]);
    }

    #[test]
    fn stream_layout() {
        let h = Header { stream: 1, x: 0, y: 0, w: 2, h: 2, fw: 2, fh: 2, capture_us: 5, rtp: None, parts: None };
        let bytes = stream_bytes(&h, b"PNG");
        assert_eq!(bytes[0], STREAM_LOSSLESS);
        let len = u32::from_le_bytes(bytes[1..5].try_into().unwrap()) as usize;
        let json: serde_json::Value = serde_json::from_slice(&bytes[5..5 + len]).unwrap();
        assert_eq!(json["fw"], 2);
        assert!(json.get("rtp").is_none(), "only for RTP viewers");
        assert_eq!(&bytes[5 + len..], b"PNG");
        let rtp = stream_bytes(&Header { rtp: Some(4_000_000_000), ..h }, b"PNG");
        let json: serde_json::Value = serde_json::from_slice(&rtp[5..rtp.len() - 3]).unwrap();
        assert_eq!(json["rtp"], 4_000_000_000u32);
    }
}
