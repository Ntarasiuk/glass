//! What the shared viewer asks of the device it's on, as the Kotlin app told it at startup.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use tokio::sync::oneshot;

pub struct Device {
    /// The app's private folder.
    pub dir: PathBuf,
    /// What the person calls this phone or tablet.
    pub name: String,
    /// The website accounts and remote access go through.
    pub base: String,
}

static DEVICE: OnceLock<Device> = OnceLock::new();
/// The screen's refresh rate (an f32's bits; 0: not known).
static HZ: AtomicU32 = AtomicU32::new(0);

pub fn set(device: Device) {
    let _ = DEVICE.set(device);
}

pub fn set_screen_hz(hz: f32) {
    HZ.store(hz.to_bits(), Ordering::Relaxed);
}

pub fn screen_hz() -> Option<f64> {
    Some(f32::from_bits(HZ.load(Ordering::Relaxed)) as f64).filter(|&hz| hz > 1.0)
}

pub fn config_dir() -> PathBuf {
    DEVICE.get().map(|d| d.dir.clone()).unwrap_or_default()
}

pub fn computer_name() -> String {
    DEVICE.get().map(|d| d.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Android".into())
}

pub fn base() -> String {
    DEVICE.get().map(|d| d.base.clone()).unwrap_or_default()
}

// ---- Confirming it's them (a link's passkey) ----

struct Ask {
    reason: String,
    shown: bool,
    answer: oneshot::Sender<bool>,
}

static ASK: Mutex<Option<Ask>> = Mutex::new(None);

/// Has the app ask for a fingerprint, face or the screen lock; true once it's them.
pub async fn confirm(reason: String) -> bool {
    let (answer, answered) = oneshot::channel();
    // One asked before and not answered: that one is a no (its sender goes).
    *ASK.lock().unwrap() = Some(Ask { reason, shown: false, answer });
    answered.await.unwrap_or(false)
}

/// Something to ask that hasn't been put on the screen yet.
pub fn take_ask() -> Option<String> {
    let mut ask = ASK.lock().unwrap();
    let ask = ask.as_mut().filter(|a| !a.shown)?;
    ask.shown = true;
    Some(ask.reason.clone())
}

pub fn answer(yes: bool) {
    if let Some(ask) = ASK.lock().unwrap().take() {
        let _ = ask.answer.send(yes);
    }
}
