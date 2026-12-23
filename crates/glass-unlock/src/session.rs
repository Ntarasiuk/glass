//! Who is at the console and whether their screen is locked, from the kernel's registry:
//! only root (the window server's helper) can write it, and a root process can read it
//! without a desktop session of its own.

use anyhow::{Context, Result};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};

use crate::ticket::Locked;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegistryGetRootEntry(main_port: u32) -> u32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: &CFString, allocator: *const libc::c_void, options: u32) -> *mut CFType;
    fn IOObjectRelease(object: u32) -> i32;
}

/// The locked session on the console; `None` while nobody's is locked.
pub fn locked() -> Result<Option<Locked>> {
    let users = unsafe {
        let root = IORegistryGetRootEntry(0);
        let p = IORegistryEntryCreateCFProperty(root, &CFString::from_static_str("IOConsoleUsers"), std::ptr::null(), 0);
        IOObjectRelease(root);
        CFRetained::from_raw(std::ptr::NonNull::new(p).context("no console sessions")?)
    };
    let users = users.downcast::<CFArray>().ok().context("odd console sessions")?;
    // Property lists hold only CF types.
    let users = unsafe { users.cast_unchecked::<CFType>() };
    for user in users.iter() {
        let Ok(user) = user.downcast::<CFDictionary>() else { continue };
        let user = unsafe { user.cast_unchecked::<CFString, CFType>() };
        let get = |key: &'static str| user.get(&CFString::from_static_str(key));
        let yes = |key| get(key).and_then(|v| v.downcast::<CFBoolean>().ok()).is_some_and(|b| b.as_bool());
        let number = |key| get(key).and_then(|v| v.downcast::<CFNumber>().ok()).and_then(|n| n.as_i64());
        if yes("kCGSSessionOnConsoleKey") && yes("CGSSessionScreenIsLocked") {
            let uid = number("kCGSSessionUserIDKey").and_then(|n| u32::try_from(n).ok()).context("a locked session without a user")?;
            let since = number("CGSSessionScreenLockedTime").and_then(|n| u64::try_from(n).ok()).context("a locked session without a time")?;
            return Ok(Some(Locked { uid, since }));
        }
    }
    Ok(None)
}
