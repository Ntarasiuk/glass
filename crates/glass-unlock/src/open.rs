//! Unlocking, as the user: what a passkey must sign, and opening the screen with its answer.
//! The Glass host does this for a viewer.

use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use objc2_core_foundation::CFString;

use crate::store::Store;
use crate::ticket::{self, Ask, Locked, Settings, Ticket};
use crate::{DAEMON, HELPER, OPEN_FOR, authdb, session};

/// macOS ignores Return for a moment while it turns a password down, or wakes.
const PRESS_AGAIN: Duration = Duration::from_secs(1);

pub fn uid() -> u32 {
    unsafe { libc::getuid() }
}

pub fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

/// The settings, if this user has passkeys pinned and the helper is there. Cheap.
pub fn settings() -> Result<Option<Settings>> {
    if !Path::new(HELPER).exists() || !Path::new(DAEMON).exists() {
        return Ok(None);
    }
    let s = Store::default().settings()?;
    Ok(s.pins.iter().any(|p| p.uid == uid()).then_some(s))
}

/// This user's locked screen.
pub fn locked() -> Result<Option<Locked>> {
    Ok(session::locked()?.filter(|l| l.uid == uid()))
}

/// What a passkey must sign to open the screen now; `None` when it isn't locked, or this
/// isn't set up. Runs a few system tools.
pub fn ask() -> Result<Option<Ask>> {
    let (Some(settings), Some(locked)) = (settings()?, locked()?) else { return Ok(None) };
    ensure!(authdb::listed()?, "another app removed it from macOS; turn it on again");
    Ok(Some(Ask::new(&settings, locked, now()?)?))
}

/// Opens the lock screen with a passkey's answer. `press` presses Return on it.
pub fn open(t: &Ticket, mut press: impl FnMut() -> Result<()>) -> Result<()> {
    let store = Store::default();
    let locked = locked()?.context("the screen isn't locked")?;
    // The helper decides; checking here too says why it would refuse.
    ticket::check(t, &store.settings()?, locked, now()?)?;
    wake();
    store.put_ticket(uid(), t)?;

    let end = Instant::now() + OPEN_FOR + Duration::from_secs(2);
    let mut pressed: Option<Instant> = None;
    while Instant::now() < end {
        if session::locked()?.is_none() {
            return Ok(());
        }
        // macOS asks its rules when the password field is submitted, empty or not.
        if pressed.is_none_or(|p| p.elapsed() > PRESS_AGAIN) && authdb::is_open()? && session::locked()?.is_some() {
            press()?;
            pressed = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    store.drop_ticket(uid());
    bail!("the screen is still locked{}", if pressed.is_none() { ": Glass's helper didn't take the passkey" } else { "" })
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionDeclareUserActivity(name: &CFString, user_type: u32, id: *mut u32) -> i32;
}

/// Turns the display on: keys posted to a sleeping one go nowhere.
fn wake() {
    const LOCAL: u32 = 0; // kIOPMUserActiveLocal: the remote kind isn't enough at the lock screen
    let mut id = 0;
    unsafe { IOPMAssertionDeclareUserActivity(&CFString::from_static_str("Glass unlock"), LOCAL, &mut id) };
}
