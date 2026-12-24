//! The Mac's side of unlocking: whether its screen is locked, whether a password is right, and
//! entering it at the lock screen.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFError, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGEvent, CGEventFlags};

use super::Locked;

/// Only this can be the lock screen: the system's own, on its sealed volume.
const LOGIN_WINDOW: &str = "/System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow";
const KVK_A: u16 = 0;
const KVK_RETURN: u16 = 36;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegistryGetRootEntry(main_port: u32) -> u32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: &CFString, allocator: *const c_void, options: u32) -> *mut CFType;
    fn IOObjectRelease(object: u32) -> i32;
}

#[link(name = "OpenDirectory", kind = "framework")]
unsafe extern "C" {
    static kODRecordTypeUsers: &'static CFString;
    fn ODNodeCreateWithNodeType(allocator: *const c_void, session: *const c_void, kind: u32, error: *mut *mut CFError) -> *mut CFType;
    fn ODNodeCopyRecord(node: &CFType, kind: &CFString, name: &CFString, attributes: *const c_void, error: *mut *mut CFError) -> *mut CFType;
    fn ODRecordVerifyPassword(record: &CFType, password: &CFString, error: *mut *mut CFError) -> bool;
}

/// The console's session, from the kernel's registry: only the window server can write it.
struct Console {
    locked: Option<Locked>,
    /// Who has the keyboard to itself, as a password field does.
    secure_input: Option<i32>,
}

fn console() -> Result<Console> {
    let users = unsafe {
        let root = IORegistryGetRootEntry(0);
        let p = IORegistryEntryCreateCFProperty(root, &CFString::from_static_str("IOConsoleUsers"), std::ptr::null(), 0);
        IOObjectRelease(root);
        CFRetained::from_raw(std::ptr::NonNull::new(p).context("no console sessions")?)
    };
    let users = users.downcast::<CFArray>().ok().context("odd console sessions")?;
    // SAFETY: property lists hold only CF types, and their dictionaries' keys are strings.
    let users = unsafe { users.cast_unchecked::<CFType>() };
    for user in users.iter() {
        let Ok(user) = user.downcast::<CFDictionary>() else { continue };
        let user = unsafe { user.cast_unchecked::<CFString, CFType>() };
        let get = |key: &'static str| user.get(&CFString::from_static_str(key));
        let yes = |key| get(key).and_then(|v| v.downcast::<CFBoolean>().ok()).is_some_and(|b| b.as_bool());
        let number = |key| get(key).and_then(|v| v.downcast::<CFNumber>().ok()).and_then(|n| n.as_i64());
        if !yes("kCGSSessionOnConsoleKey") {
            continue;
        }
        let ours = number("kCGSSessionUserIDKey") == Some(unsafe { libc::getuid() }.into());
        let since = number("CGSSessionScreenLockedTime").and_then(|n| u64::try_from(n).ok());
        return Ok(Console {
            locked: since.filter(|_| ours && yes("CGSSessionScreenIsLocked")).map(|since| Locked { since }),
            secure_input: number("kCGSSessionSecureInputPID").and_then(|n| i32::try_from(n).ok()),
        });
    }
    Ok(Console { locked: None, secure_input: None })
}

/// This user's screen, if it's the one showing and it's locked.
pub fn locked() -> Result<Option<Locked>> {
    Ok(console()?.locked)
}

/// Is this the password of the person whose Mac this is? An error if macOS can't say.
pub fn is_password(password: &str) -> Result<bool> {
    const AUTHENTICATION: u32 = 0x2201; // kODNodeTypeAuthentication: where sign-ins are looked up
    const WRONG: isize = 5000; // kODErrorCredentialsInvalid
    let user = unsafe {
        let p = libc::getpwuid(libc::getuid());
        ensure!(!p.is_null(), "no such user");
        std::ffi::CStr::from_ptr((*p).pw_name).to_str()?.to_owned()
    };
    let mut error: *mut CFError = std::ptr::null_mut();
    let own = |p: *mut CFType, error: *mut CFError| match std::ptr::NonNull::new(p) {
        // SAFETY: made or copied for us: ours to release.
        Some(p) => Ok(unsafe { CFRetained::from_raw(p) }),
        None => Err(said(error)),
    };
    unsafe {
        let node = ODNodeCreateWithNodeType(std::ptr::null(), std::ptr::null(), AUTHENTICATION, &mut error);
        let node = own(node, error)?;
        let record = ODNodeCopyRecord(&node, kODRecordTypeUsers, &CFString::from_str(&user), std::ptr::null(), &mut error);
        let record = own(record, error)?;
        if ODRecordVerifyPassword(&record, &CFString::from_str(password), &mut error) {
            return Ok(true);
        }
    }
    let wrong = std::ptr::NonNull::new(error).is_some_and(|e| unsafe { e.as_ref() }.code() == WRONG);
    if wrong { Ok(false) } else { Err(said(error)) }
}

fn said(error: *mut CFError) -> anyhow::Error {
    // SAFETY: null, or an error returned to us to release.
    match std::ptr::NonNull::new(error).map(|e| unsafe { CFRetained::from_raw(e) }) {
        Some(e) => anyhow::anyhow!("macOS couldn't check the password: {}", e.description().map(|d| d.to_string()).unwrap_or_default()),
        None => anyhow::anyhow!("macOS couldn't check the password"),
    }
}

/// Enters the password at the lock screen, as if typed, and waits for it to open.
///
/// The keys go to macOS's login window alone, and only while its password field has the
/// keyboard: if the screen opens meanwhile, nothing else can get them.
pub fn enter(password: &str, lock: Locked) -> Result<()> {
    crate::platform::input::declare_user_active();
    let end = Instant::now() + Duration::from_secs(8);
    let mut entered: Option<Instant> = None;
    while Instant::now() < end {
        let now = console()?;
        if now.locked != Some(lock) {
            // Open, or it's been opened and locked again since: not ours to open.
            ensure!(now.locked.is_none(), "it was locked again meanwhile");
            return Ok(());
        }
        // A field not quite ready (the display just woke) can miss it: again, then. It's known
        // to be right, so this can't run up wrong tries.
        if entered.is_none_or(|t| t.elapsed() > Duration::from_millis(2500))
            && let Some(login) = now.secure_input.filter(|pid| is_login_window(*pid))
        {
            type_to(login, password);
            entered = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    bail!(if entered.is_some() { "the lock screen didn't take the password" } else { "the lock screen's password field isn't there" })
}

fn is_login_window(pid: i32) -> bool {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: a buffer of the size given.
    let n = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    n > 0 && path[..n as usize] == *LOGIN_WINDOW.as_bytes()
}

/// Replaces what's in the field with `text`, in one event so it can't arrive in part, and
/// presses Return.
fn type_to(pid: i32, text: &str) {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    for (key, flags, text) in [(KVK_A, CGEventFlags::MaskCommand, &[][..]), (KVK_A, CGEventFlags(0), &units), (KVK_RETURN, CGEventFlags(0), &[])] {
        for down in [true, false] {
            let ev = CGEvent::new_keyboard_event(None, key, down);
            if !text.is_empty() {
                // SAFETY: `text` outlives the call, and its length is passed with it.
                unsafe { CGEvent::keyboard_set_unicode_string(ev.as_deref(), text.len() as _, text.as_ptr()) };
            }
            CGEvent::set_flags(ev.as_deref(), flags);
            CGEvent::post_to_pid(pid, ev.as_deref());
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    zeroize::Zeroize::zeroize(&mut units);
}
