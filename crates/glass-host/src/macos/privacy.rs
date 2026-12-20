//! Privacy screen on macOS: every display's gamma table goes to zero (the panel shows
//! black, but ScreenCaptureKit captures the framebuffer before gamma, so viewers still see
//! the desktop), and an event tap drops local keyboard and mouse events. Glass's own
//! injected events carry a marker (`INJECTED_MARK`) and pass, and so do those from a
//! computer-use app you run on this Mac (`COMPUTER_USE_TEAMS`: Codex, Skydive), which would
//! otherwise see the screen but not be able to click.
//!
//! Gamma changes revert when the process exits, and the tap dies with it, so a crash can't
//! leave the computer dark or locked.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub const SUPPORTED: bool = true;

/// Set in kCGEventSourceUserData on every event Glass posts.
pub const INJECTED_MARK: i64 = 0x6c61_7373; // "lass"
/// kCGEventSourceUserData
pub const USER_DATA_FIELD: u32 = 42;
/// kCGEventSourceUnixProcessID: who posted an event, 0 for a real keyboard or mouse.
const SOURCE_PID_FIELD: u32 = 41;

/// Apple developer teams whose computer-use apps may click and type while the privacy
/// screen is on. Not every app's posted events: key remappers and mouse utilities post what
/// someone at the computer types and moves.
const COMPUTER_USE_TEAMS: &[&str] = &[
    "2DC432GLL2", // OpenAI: Codex and ChatGPT, with Skydive
];

type CFMachPortRef = *mut c_void;
type CFRunLoopRef = *mut c_void;
type CGEventRef = *mut c_void;
type TapCallback = extern "C" fn(*mut c_void, u32, CGEventRef, *mut c_void) -> CGEventRef;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: TapCallback,
        user_info: *mut c_void,
    ) -> CFMachPortRef;
    fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGSetDisplayTransferByTable(
        display: u32,
        size: u32,
        red: *const f32,
        green: *const f32,
        blue: *const f32,
    ) -> i32;
    fn CGDisplayRestoreColorSyncSettings();
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    fn CFMachPortCreateRunLoopSource(alloc: *const c_void, port: CFMachPortRef, order: isize) -> *mut c_void;
    fn CFMachPortInvalidate(port: CFMachPortRef);
    fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    fn CFRunLoopAddSource(rl: CFRunLoopRef, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRun();
    fn CFRunLoopStop(rl: CFRunLoopRef);
    fn CFRelease(cf: *const c_void);
}

unsafe extern "C" {
    /// What the kernel knows about a process's code signature (libSystem).
    fn csops(pid: i32, op: u32, buffer: *mut c_void, size: usize) -> i32;
}

const SESSION_TAP: u32 = 1; // kCGSessionEventTap: sees hardware and posted events
const HEAD_INSERT: u32 = 0;
const DEFAULT_TAP: u32 = 0; // active filter: may drop events
const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

/// Keyboard, flags, every mouse button, moves, drags and scrolls.
const EVENT_MASK: u64 = {
    let types = [1u32, 2, 3, 4, 5, 6, 7, 10, 11, 12, 22, 25, 26, 27];
    let mut mask = 0u64;
    let mut i = 0;
    while i < types.len() {
        mask |= 1u64 << types[i];
        i += 1;
    }
    mask
};

struct Tap {
    port: usize,
    run_loop: usize,
}

static ENGAGED: AtomicBool = AtomicBool::new(false);
static TAP: Mutex<Option<Tap>> = Mutex::new(None);
/// Which engagement is on: the thread keeping the displays dark belongs to one.
static ENGAGEMENT: AtomicU64 = AtomicU64::new(0);

pub fn set(on: bool) -> anyhow::Result<()> {
    if on {
        engage()
    } else {
        release();
        Ok(())
    }
}

fn engage() -> anyhow::Result<()> {
    if ENGAGED.load(Ordering::SeqCst) {
        return Ok(());
    }
    anyhow::ensure!(
        crate::input::has_accessibility(),
        "privacy mode needs the Accessibility permission (to block local input)"
    );
    // The tap first: without it the person at the computer could still type blind,
    // and a dark screen alone isn't private.
    start_tap()?;
    ENGAGED.store(true, Ordering::SeqCst);
    install_panic_restore();
    blank_all();
    let engagement = ENGAGEMENT.fetch_add(1, Ordering::SeqCst) + 1;
    // Displays come and go (and macOS resets gamma on some changes): keep them dark.
    let kept = std::thread::Builder::new()
        .name("glass-privacy".into())
        .spawn(move || {
            while ENGAGED.load(Ordering::SeqCst) && ENGAGEMENT.load(Ordering::SeqCst) == engagement {
                std::thread::sleep(Duration::from_secs(1));
                if ENGAGED.load(Ordering::SeqCst) && ENGAGEMENT.load(Ordering::SeqCst) == engagement {
                    blank_all();
                    // Released while blanking: its restore came first, so it's on this to redo.
                    if !ENGAGED.load(Ordering::SeqCst) {
                        unsafe { CGDisplayRestoreColorSyncSettings() };
                    }
                }
            }
        });
    if let Err(e) = kept {
        release();
        return Err(e.into());
    }
    Ok(())
}

fn release() {
    let was = ENGAGED.swap(false, Ordering::SeqCst);
    stop_tap();
    if was {
        unsafe { CGDisplayRestoreColorSyncSettings() };
    }
}

fn online_displays() -> Vec<u32> {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    if unsafe { CGGetOnlineDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) } != 0 {
        return Vec::new();
    }
    ids[..count as usize].to_vec()
}

fn blank_all() {
    let zero = [0f32; 2];
    for d in online_displays() {
        let err = unsafe { CGSetDisplayTransferByTable(d, 2, zero.as_ptr(), zero.as_ptr(), zero.as_ptr()) };
        if err != 0 {
            tracing::warn!("privacy: couldn't blank display {d} (error {err})");
        }
    }
}

extern "C" fn on_event(_proxy: *mut c_void, ty: u32, event: CGEventRef, _info: *mut c_void) -> CGEventRef {
    if ty == TAP_DISABLED_BY_TIMEOUT || ty == TAP_DISABLED_BY_USER_INPUT {
        // macOS turns a slow tap off; turn it straight back on.
        if let Some(t) = TAP.lock().ok().as_ref().and_then(|t| t.as_ref().map(|t| t.port)) {
            unsafe { CGEventTapEnable(t as CFMachPortRef, true) };
        }
        return event;
    }
    if !ENGAGED.load(Ordering::Relaxed) {
        return event;
    }
    let (mark, pid) =
        unsafe { (CGEventGetIntegerValueField(event, USER_DATA_FIELD), CGEventGetIntegerValueField(event, SOURCE_PID_FIELD)) };
    if mark == INJECTED_MARK || from_computer_use(pid) {
        event
    } else {
        std::ptr::null_mut()
    }
}

/// Whether a computer-use app posted an event.
fn from_computer_use(pid: i64) -> bool {
    pid > 0 && i32::try_from(pid).ok().and_then(team_of).is_some_and(|team| COMPUTER_USE_TEAMS.contains(&team.as_str()))
}

/// The developer team a running process is signed by, as the kernel checked it at launch.
/// (The Security framework looks at the app on disk, which fails once the app has updated
/// itself while running, as Codex does.) Two quick system calls, so fine for every event.
fn team_of(pid: i32) -> Option<String> {
    const CS_OPS_STATUS: u32 = 0;
    const CS_OPS_TEAMID: u32 = 14;
    const CS_VALID: u32 = 0x1;
    const CS_ADHOC: u32 = 0x2;
    /// The answer starts with a type and a length, 4 bytes each.
    const HEADER: usize = 8;
    let mut status = 0u32;
    let mut team = [0u8; HEADER + 64];
    // SAFETY: the kernel writes at most the sizes given.
    let known = unsafe {
        csops(pid, CS_OPS_STATUS, (&raw mut status).cast(), size_of::<u32>()) == 0
            && csops(pid, CS_OPS_TEAMID, team.as_mut_ptr().cast(), team.len()) == 0
    };
    if !known || status & CS_VALID == 0 || status & CS_ADHOC != 0 {
        return None;
    }
    Some(std::ffi::CStr::from_bytes_until_nul(&team[HEADER..]).ok()?.to_str().ok()?.to_string())
}

fn start_tap() -> anyhow::Result<()> {
    if TAP.lock().unwrap().is_some() {
        return Ok(());
    }
    let (tx, rx) = std::sync::mpsc::channel::<Result<Tap, String>>();
    std::thread::Builder::new()
        .name("glass-privacy-tap".into())
        .spawn(move || unsafe {
            let port = CGEventTapCreate(
                SESSION_TAP,
                HEAD_INSERT,
                DEFAULT_TAP,
                EVENT_MASK,
                on_event,
                std::ptr::null_mut(),
            );
            if port.is_null() {
                let _ = tx.send(Err("couldn't block local input (event tap refused; check Accessibility)".into()));
                return;
            }
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
            let rl = CFRunLoopGetCurrent();
            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
            CGEventTapEnable(port, true);
            let sent = tx.send(Ok(Tap {
                port: port as usize,
                run_loop: rl as usize,
            }));
            // Too late: nobody will ever stop this one.
            if sent.is_ok() {
                CFRunLoopRun();
            } else {
                CGEventTapEnable(port, false);
                CFMachPortInvalidate(port);
            }
            CFRelease(source);
            CFRelease(port);
        })?;
    let tap = rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| anyhow::anyhow!("couldn't start blocking local input"))?
        .map_err(|e| anyhow::anyhow!(e))?;
    *TAP.lock().unwrap() = Some(tap);
    Ok(())
}

fn stop_tap() {
    if let Some(t) = TAP.lock().unwrap().take() {
        unsafe {
            CGEventTapEnable(t.port as CFMachPortRef, false);
            CFMachPortInvalidate(t.port as CFMachPortRef);
            CFRunLoopStop(t.run_loop as CFRunLoopRef);
        }
    }
}

/// A panic elsewhere shouldn't leave the screen dark until the process exits.
fn install_panic_restore() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if ENGAGED.load(Ordering::SeqCst) {
                release();
            }
            previous(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn mask_covers_keys_mouse_and_scroll() {
        let m = super::EVENT_MASK;
        for t in [1, 2, 5, 10, 11, 12, 22] {
            assert!(m & (1 << t) != 0, "event type {t}");
        }
        assert_eq!(m & (1 << 0), 0, "null events aren't blocked");
    }

    #[test]
    fn only_computer_use_apps_pass() {
        assert!(!super::from_computer_use(0), "a real keyboard or mouse");
        assert!(!super::from_computer_use(std::process::id() as i64), "any other app");
        assert!(!super::from_computer_use(i32::MAX as i64), "a process that's gone");
    }

    /// With Codex or Skydive running: `GLASS_TEST_PID=<its pid> cargo test -- --ignored computer_use`
    #[test]
    #[ignore]
    fn a_running_computer_use_app_passes() {
        let pid = std::env::var("GLASS_TEST_PID").unwrap().parse().unwrap();
        assert!(super::from_computer_use(pid));
    }
}
