//! H.264 through MediaCodec, straight onto the app's Surface: a decoded picture never passes
//! through this process's memory. The decoder lives on a thread of its own, so a slow one
//! never holds the network up, and goes before the Surface it draws on does.

use std::collections::HashMap;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ndk::media::media_codec::{DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection};
use ndk::media::media_format::MediaFormat;
use ndk::native_window::NativeWindow;

use crate::viewer::annexb;
use crate::viewer::assemble::Frame;

/// While pictures are on their way out of the decoder, how long to wait for one before
/// looking for new video.
const OUTPUT_WAIT: Duration = Duration::from_millis(2);
/// No video for this long: whatever the decoder still holds comes out with the next frame.
const IDLE: Duration = Duration::from_millis(150);
/// The decoder has had no room for this long: it's stuck.
const STUCK: Duration = Duration::from_millis(1500);
/// Nothing drawn on a new Surface, or by a new decoder, for this long: it needs another
/// whole picture. (Some decoders hold the first until there's a second, or fail over it.)
const BLANK: Duration = Duration::from_millis(1500);
/// Room for the biggest frame (a keyframe of a detailed 4K screen).
const MAX_INPUT: i32 = 6 << 20;

/// A picture went to the screen (or was passed over for a newer one): its frame, how long
/// that took, and how old it was when it arrived.
pub trait Done: Fn(u32, Duration, Option<f64>) + Send + 'static {}
impl<F: Fn(u32, Duration, Option<f64>) + Send + 'static> Done for F {}

/// Where the video goes, while the app has somewhere to show it.
#[derive(Default)]
pub struct Screen {
    now: Mutex<Now>,
    /// There's a picture on the Surface. (Not in `now`: that's held while a decoder ends.)
    pub drawn: AtomicBool,
}

#[derive(Default)]
struct Now {
    // (Dropped in this order: the decoder is done with the window before it's let go.)
    decoder: Option<Decoder>,
    window: Option<NativeWindow>,
    /// When it got this window.
    since: Option<Instant>,
}

impl Screen {
    /// The app's Surface, or `None` when it's going away: by the time this returns nothing
    /// draws on the old one.
    pub fn set_window(&self, window: Option<NativeWindow>) {
        let mut now = self.now.lock().unwrap();
        now.decoder = None;
        now.since = window.is_some().then(Instant::now);
        now.window = window;
        self.drawn.store(false, Ordering::Relaxed);
    }

    /// There's a Surface to show the video on, and what it was sent didn't get there.
    pub fn blank(&self) -> bool {
        let now = self.now.lock().unwrap();
        let since = match &now.decoder {
            Some(d) if d.failed.load(Ordering::Relaxed) => return true,
            Some(d) if d.drew.load(Ordering::Relaxed) => return false,
            Some(d) => Some(d.since),
            None => now.since,
        };
        since.is_some_and(|t| t.elapsed() > BLANK)
    }

    /// Hands a frame to the decoder. False when it can't be shown and a keyframe is needed.
    pub fn decode<D: Done>(&self, f: &Frame, age: Option<f64>, done: impl FnOnce() -> D) -> Result<bool> {
        let mut now = self.now.lock().unwrap();
        if now.decoder.as_ref().is_some_and(|d| d.failed.load(Ordering::Relaxed)) {
            now.decoder = None;
        }
        if f.keyframe {
            let sets = annexb::parameter_sets(&f.data, false).context("a keyframe without its parameter sets")?;
            let sets: Vec<Vec<u8>> = sets.iter().map(|s| [&[0, 0, 0, 1], *s].concat()).collect();
            if now.decoder.as_ref().is_none_or(|d| d.sets != sets) {
                now.decoder = None;
                let Some(window) = now.window.clone() else { return Ok(false) };
                now.decoder = Some(Decoder::start(window, sets, done())?);
            }
        }
        let Some(d) = &now.decoder else { return Ok(false) };
        Ok(d.frames.send(Sent { id: f.id, data: f.data.clone(), at: Instant::now(), age }).is_ok())
    }
}

/// The codec, on its way to its own thread.
struct Codec(MediaCodec);
// SAFETY: AMediaCodec isn't tied to the thread that made it, and only one has it at a time.
unsafe impl Send for Codec {}

impl Codec {
    fn get(&self) -> &MediaCodec {
        &self.0
    }
}

struct Sent {
    id: u32,
    data: Vec<u8>,
    at: Instant,
    age: Option<f64>,
}

struct Decoder {
    /// What it was set up for: another size means another decoder.
    sets: Vec<Vec<u8>>,
    frames: Sender<Sent>,
    failed: Arc<AtomicBool>,
    /// It put a picture on the Surface.
    drew: Arc<AtomicBool>,
    since: Instant,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Decoder {
    fn start(window: NativeWindow, sets: Vec<Vec<u8>>, done: impl Done) -> Result<Self> {
        let (width, height) = crate::sps::size(&sets[0][4..]).context("the video doesn't say its size")?;
        let codec = MediaCodec::from_decoder_type("video/avc").context("this device has no H.264 decoder")?;
        let mut format = MediaFormat::new();
        format.set_str("mime", "video/avc");
        format.set_i32("width", width as i32);
        format.set_i32("height", height as i32);
        format.set_i32("max-input-size", MAX_INPUT.min((width * height * 3 / 2).max(1 << 20) as i32));
        // Each picture out as soon as it's decoded, and ahead of any other app's video.
        format.set_i32("low-latency", 1);
        format.set_i32("priority", 0);
        format.set_buffer("csd-0", &sets[0]);
        format.set_buffer("csd-1", &sets[1]);
        codec.configure(&format, Some(&window), MediaCodecDirection::Decoder).context("set the decoder up")?;
        codec.start().context("start the decoder")?;
        tracing::info!("decoder: {} at {width}x{height}", codec.name().unwrap_or_default());

        let codec = Codec(codec);
        let (frames, rx) = channel();
        let (failed, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (failing, stopping) = (failed.clone(), stop.clone());
        let drew = Arc::new(AtomicBool::new(false));
        let drawing = drew.clone();
        let done = move |id: u32, waited: Duration, age: Option<f64>| {
            drawing.store(true, Ordering::Relaxed);
            done(id, waited, age);
        };
        let thread = std::thread::Builder::new().name("glass-decode".into()).spawn(move || {
            // Dropped after the codec that draws on it.
            let _window = window;
            let codec = codec;
            if let Err(e) = run(codec.get(), &rx, &stopping, done) {
                tracing::warn!("decoder: {e:#}");
                failing.store(true, Ordering::Relaxed);
            }
            let _ = codec.get().stop();
        })?;
        Ok(Self { sets, frames, failed, drew, since: Instant::now(), stop, thread: Some(thread) })
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Its thread may be waiting for a frame: the end of the channel wakes it.
        self.frames = channel().0;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(codec: &MediaCodec, rx: &Receiver<Sent>, stop: &AtomicBool, done: impl Done) -> Result<()> {
    let mut inside: HashMap<u32, (Instant, Option<f64>)> = HashMap::new();
    let mut last = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let next = if inside.is_empty() || last.elapsed() > IDLE {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(f) => Some(f),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            match rx.try_recv() {
                Ok(f) => Some(f),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        };
        if let Some(f) = next {
            last = Instant::now();
            loop {
                match codec.dequeue_input_buffer(OUTPUT_WAIT)? {
                    DequeuedInputBufferResult::Buffer(mut buffer) => {
                        let room = buffer.buffer_mut();
                        anyhow::ensure!(f.data.len() <= room.len(), "a frame of {} bytes doesn't fit", f.data.len());
                        // SAFETY: MaybeUninit<u8> is laid out as u8, and these are initialized.
                        let data = unsafe { std::slice::from_raw_parts(f.data.as_ptr().cast::<MaybeUninit<u8>>(), f.data.len()) };
                        room[..data.len()].copy_from_slice(data);
                        inside.insert(f.id, (f.at, f.age));
                        // Its time is its id: that comes back with the picture.
                        codec.queue_input_buffer(buffer, 0, f.data.len(), f.id as u64, 0)?;
                        break;
                    }
                    DequeuedInputBufferResult::TryAgainLater => {
                        show(codec, Duration::ZERO, &mut inside, &done)?;
                        if stop.load(Ordering::Relaxed) {
                            return Ok(());
                        }
                        anyhow::ensure!(last.elapsed() < STUCK, "it stopped taking video");
                    }
                }
            }
        }
        if !inside.is_empty() {
            show(codec, OUTPUT_WAIT, &mut inside, &done)?;
        }
    }
    Ok(())
}

/// Puts the newest picture that's ready on the screen; older ones ready by now are skipped.
fn show(codec: &MediaCodec, wait: Duration, inside: &mut HashMap<u32, (Instant, Option<f64>)>, done: &impl Done) -> Result<()> {
    let mut newest = None;
    let mut wait = wait;
    loop {
        match codec.dequeue_output_buffer(wait)? {
            DequeuedOutputBufferInfoResult::Buffer(b) => {
                let id = b.info().presentation_time_us() as u32;
                if let Some((_, older)) = newest.replace((id, b)) {
                    codec.release_output_buffer(older, false)?;
                }
                wait = Duration::ZERO;
            }
            DequeuedOutputBufferInfoResult::TryAgainLater => break,
            // Neither needs anything done: the picture goes to the Surface.
            DequeuedOutputBufferInfoResult::OutputFormatChanged | DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
        }
    }
    let Some((id, picture)) = newest else { return Ok(()) };
    codec.release_output_buffer(picture, true)?;
    // Everything up to this one is finished with, whether it was shown or not.
    let mut finished: Vec<u32> = inside.keys().copied().filter(|&i| i <= id).collect();
    finished.sort_unstable();
    for i in finished {
        if let Some((at, age)) = inside.remove(&i) {
            done(i, at.elapsed(), age);
        }
    }
    Ok(())
}
