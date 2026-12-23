//! Unlocking this Mac's lock screen from a viewer, with a passkey (`glass unlock`).
//!
//! While someone's viewing and the screen is locked, viewers that may type here get what a
//! passkey must sign (`ServerMsg::Lock`) and send back its answer (`ClientMsg::Unlock`). The
//! passkey is what counts, not who the viewer is: only ones the owner pinned with the Mac's
//! password work. crates/glass-unlock has the rest: every check, and the root helper that
//! opens the screen without Glass ever having the Mac's password.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use glass_unlock::ticket::{Ask, Locked, Pin, Ticket, b64, key_from_spki};
use tokio::sync::broadcast;
use tracing::{info, warn};

use crate::control::ServerMsg;
use crate::mic::Ask as Password;
use crate::server::Shared;

/// How often to look whether the screen is locked, while someone's viewing.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// What a passkey signs is good for two minutes: viewers get a new one well before.
const ASK_AGAIN: Duration = Duration::from_secs(50);

/// What viewers were last told, and about which locking of the screen.
struct Told {
    locked: Locked,
    ask: Option<Ask>,
    at: Instant,
}

static TOLD: Mutex<Option<Told>> = Mutex::new(None);
/// One unlock at a time.
static UNLOCKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Can passkeys be set up here?
pub fn supported() -> bool {
    crate::testmode::enabled() || os::program().is_some()
}

/// How many passkeys can unlock this Mac for this user.
pub fn passkeys() -> usize {
    os::pins().unwrap_or_else(|e| {
        warn!("unlock: {e:#}");
        0
    })
}

/// What a viewer that just joined should know: the screen is locked, and what to sign.
pub fn current() -> Option<ServerMsg> {
    let ask = TOLD.lock().unwrap().as_ref()?.ask.clone()?;
    Some(ServerMsg::Lock { ask: Some(ask) })
}

/// Tells viewers when the screen locks and unlocks, while there are any.
pub fn watch(events: broadcast::Sender<ServerMsg>) {
    if !crate::testmode::enabled() && !cfg!(target_os = "macos") {
        return;
    }
    tokio::spawn(async move {
        let mut viewers = crate::viewers::subscribe();
        loop {
            if viewers.borrow_and_update().is_empty() {
                *TOLD.lock().unwrap() = None;
                if viewers.changed().await.is_err() {
                    return;
                }
                continue;
            }
            let events = events.clone();
            let _ = tokio::task::spawn_blocking(move || look(&events, false)).await;
            tokio::time::sleep(LOOK_EVERY).await;
        }
    });
}

/// Looks at the lock screen, and tells viewers if there's news (or anyway, with `again`).
fn look(events: &broadcast::Sender<ServerMsg>, again: bool) {
    let locked = os::locked().unwrap_or_else(|e| {
        warn!("unlock: {e:#}");
        None
    });
    let mut told = TOLD.lock().unwrap();
    let Some(locked) = locked else {
        if told.take().is_some_and(|t| t.ask.is_some()) {
            let _ = events.send(ServerMsg::Lock { ask: None });
        }
        return;
    };
    let same = told.as_ref().is_some_and(|t| t.locked == locked);
    if same && !again && told.as_ref().is_some_and(|t| t.at.elapsed() < ASK_AGAIN) {
        return;
    }
    let ask = os::ask().unwrap_or_else(|e| {
        if !same {
            warn!("the screen is locked, and a passkey can't unlock it: {e:#}");
        }
        None
    });
    if ask.is_some() || told.as_ref().is_some_and(|t| t.ask.is_some()) {
        let _ = events.send(ServerMsg::Lock { ask: ask.clone() });
    }
    *told = Some(Told { locked, ask, at: Instant::now() });
}

/// Unlocks the screen with a passkey's answer. Either way viewers hear how it stands.
pub async fn unlock(shared: Arc<Shared>, ticket: Ticket, who: String) -> Result<()> {
    let _one = UNLOCKING.try_lock().context("already unlocking")?;
    tokio::task::spawn_blocking(move || {
        let done = os::open(&shared, &ticket);
        match &done {
            Ok(()) => info!("{who} unlocked the screen with passkey {}", ticket.id),
            Err(e) => warn!("{who} couldn't unlock the screen with a passkey: {e:#}"),
        }
        look(&shared.events, true);
        done
    })
    .await?
}

/// Lets a passkey a viewer just made unlock this Mac (its answer to `create`).
pub fn add(origin: &str, id: String, public_key: &str, password: Password) -> Result<String> {
    let origin = origin.trim_end_matches('/');
    let host = origin.split("://").nth(1).unwrap_or_default();
    let rp_id = host.split(':').next().unwrap_or_default();
    pin(vec![Pin { uid: os::uid(), cred: id, key: key_from_spki(public_key)?, rp_id: rp_id.into(), origin: origin.into() }], password)
}

/// Lets the passkeys that open this computer from the owner's account unlock it too.
pub fn add_account(password: Password) -> Result<String> {
    let pins = crate::actions::opener_pins(os::uid());
    ensure!(!pins.is_empty(), "add this Mac to your account first: glass account add");
    pin(pins, password)
}

fn pin(pins: Vec<Pin>, password: Password) -> Result<String> {
    pins.iter().try_for_each(Pin::check)?;
    let list = b64(&serde_json::to_vec(&pins)?);
    os::as_root(&["setup", &list], password, "turn on passkey unlock")?;
    if let Some(shared) = crate::server::shared() {
        look(&shared.events, true);
    }
    Ok("Passkey unlock is on.".into())
}

/// No passkey unlocks this Mac for this user any more.
pub fn off(password: Password) -> Result<String> {
    if passkeys() == 0 {
        return Ok("Passkey unlock is already off.".into());
    }
    os::as_root(&["off", &os::uid().to_string()], password, "turn off passkey unlock")?;
    Ok("Passkey unlock is off.".into())
}

/// The real thing on a Mac; in test mode, a pretend one that makes the same checks.
mod os {
    use std::path::PathBuf;

    use super::*;

    pub fn uid() -> u32 {
        if crate::testmode::enabled() {
            return fake::UID;
        }
        #[cfg(unix)]
        return unsafe { libc::getuid() };
        #[cfg(not(unix))]
        0
    }

    /// The program that sets this up and is the helper, shipped with Glass.
    pub fn program() -> Option<PathBuf> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        if let Some(p) = std::env::var_os("GLASS_UNLOCK_PROGRAM") {
            return Some(p.into());
        }
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        // Installed: bin/glass beside share/glass. A checkout: beside glass-host.
        [exe.parent()?.parent()?.join("share/glass/glass-unlock"), exe.with_file_name("glass-unlock")].into_iter().find(|p| p.is_file())
    }

    pub fn as_root(args: &[&str], password: Password, why: &str) -> Result<()> {
        if crate::testmode::enabled() {
            return fake::as_root(args);
        }
        let program = program().context("this install is missing glass-unlock; reinstall Glass")?;
        let words: Vec<String> = std::iter::once(program.display().to_string()).chain(args.iter().map(|a| a.to_string())).map(|w| crate::mic::sh_quote(&w)).collect();
        crate::mic::as_admin(&words.join(" "), password, why)
    }

    pub fn pins() -> Result<usize> {
        let settings = if crate::testmode::enabled() { fake::settings() } else { real::settings()? };
        Ok(settings.map_or(0, |s| s.pins.iter().filter(|p| p.uid == uid()).count()))
    }

    pub fn locked() -> Result<Option<Locked>> {
        if crate::testmode::enabled() { Ok(fake::locked()) } else { real::locked() }
    }

    pub fn ask() -> Result<Option<Ask>> {
        if crate::testmode::enabled() { fake::ask() } else { real::ask() }
    }

    pub fn open(shared: &Shared, ticket: &Ticket) -> Result<()> {
        if crate::testmode::enabled() {
            return fake::open(ticket);
        }
        real::open(ticket, || {
            const RETURN: u16 = 36;
            // Nothing a viewer is holding down goes with it, and no other key between.
            let mut keys = shared.injector.lock().unwrap();
            keys.release_all();
            keys.handle(glass_proto::InputEvent::KeyDown { keycode: RETURN });
            std::thread::sleep(Duration::from_millis(20));
            keys.handle(glass_proto::InputEvent::KeyUp { keycode: RETURN });
            Ok(())
        })
    }

    #[cfg(target_os = "macos")]
    use glass_unlock::open as real;

    #[cfg(not(target_os = "macos"))]
    mod real {
        use super::*;
        use glass_unlock::ticket::Settings;

        pub fn settings() -> Result<Option<Settings>> {
            Ok(None)
        }
        pub fn locked() -> Result<Option<Locked>> {
            Ok(None)
        }
        pub fn ask() -> Result<Option<Ask>> {
            Ok(None)
        }
        pub fn open(_: &Ticket, _: impl FnMut() -> Result<()>) -> Result<()> {
            anyhow::bail!("only a Mac's lock screen opens with a passkey")
        }
    }
}

/// Test mode's Mac: locked and unlocked by `POST /test/locked?on=`.
pub mod fake {
    use std::time::{SystemTime, UNIX_EPOCH};

    use glass_unlock::ticket::{self, Settings};

    use super::*;

    pub const UID: u32 = 501;
    static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);
    static LOCKED: Mutex<Option<Locked>> = Mutex::new(None);

    fn now() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }

    pub fn lock(on: bool) {
        *LOCKED.lock().unwrap() = on.then(|| Locked { uid: UID, since: now() });
    }

    pub fn locked() -> Option<Locked> {
        *LOCKED.lock().unwrap()
    }

    pub fn settings() -> Option<Settings> {
        SETTINGS.lock().unwrap().clone()
    }

    /// What `glass-unlock` would do as root.
    pub fn as_root(args: &[&str]) -> Result<()> {
        crate::testmode::record("unlock-setup", serde_json::json!(args[0]));
        let mut settings = SETTINGS.lock().unwrap();
        *settings = match args {
            ["setup", list] => {
                let mut s = settings.take().unwrap_or(Settings { host: "test".into(), pins: vec![] });
                s.pins.extend(serde_json::from_slice::<Vec<Pin>>(&ticket::unb64(list)?)?);
                Some(s)
            }
            _ => None,
        };
        Ok(())
    }

    pub fn ask() -> Result<Option<Ask>> {
        match (settings(), locked()) {
            (Some(s), Some(l)) => Ok(Some(Ask::new(&s, l, now())?)),
            _ => Ok(None),
        }
    }

    pub fn open(t: &Ticket) -> Result<()> {
        let locked = locked().context("the screen isn't locked")?;
        ticket::check(t, &settings().context("not set up")?, locked, now())?;
        lock(false);
        crate::testmode::record("unlock", serde_json::json!(t.id));
        Ok(())
    }
}
