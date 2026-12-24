//! Unlocking this Mac's lock screen from a viewer, with a passkey (`glass unlock`).
//!
//! The owner makes a passkey in a viewer and types the Mac's password once. It's kept here
//! encrypted under a secret only that passkey can make ([`passkey`]), so Glass can't read it
//! until the person unlocks. While someone's viewing and the screen is locked, viewers that
//! may type here get a challenge (`ServerMsg::Lock`); the passkey's answer
//! (`ClientMsg::Unlock`) brings the secret, and the password is entered at the lock screen
//! ([`mac`]) as if typed. So macOS opens the keychain and the rest as it always does.
//!
//! It was tried without the password first: a root helper that had macOS's rules
//! (`system.login.screensaver`) say yes. The screen opens, but the keychain and the keys kept
//! for an unlocked Mac stay closed until the password is typed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use tokio::sync::broadcast;
use tracing::{info, warn};

use crate::control::ServerMsg;
use crate::server::Shared;

#[cfg(target_os = "macos")]
mod mac;
pub mod passkey;

use passkey::{Answer, Ask, AskPasskey, NewPasskey, Passkey};

/// How often to look whether the screen is locked, while someone's viewing.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// One locking of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Locked {
    /// When it locked (Unix time).
    pub since: u64,
}

/// What viewers were last told, and about which locking of the screen.
static TOLD: Mutex<Option<(Locked, Ask)>> = Mutex::new(None);
/// One unlock at a time.
static UNLOCKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Can passkeys be set up here?
pub fn supported() -> bool {
    crate::testmode::enabled() || cfg!(target_os = "macos")
}

// ---- The passkeys, each with the password as only it can open ----

fn file() -> PathBuf {
    crate::config_dir().join("unlock.json")
}

fn load() -> Vec<Passkey> {
    let Ok(bytes) = std::fs::read(file()) else { return vec![] };
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        warn!("{}: {e}", file().display());
        vec![]
    })
}

/// How many passkeys can unlock this Mac.
pub fn passkeys() -> usize {
    load().len()
}

/// Forgets every passkey, and the password with them.
pub fn off() -> Result<()> {
    match std::fs::remove_file(file()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).context("couldn't turn off passkey unlock"),
        _ => Ok(()),
    }
}

/// Lets a passkey a viewer just made unlock this Mac. False if that isn't its password.
pub fn add(new: &NewPasskey) -> Result<bool> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let made = Passkey::new(new)?;
    if !os::is_password(&new.password)? {
        // No faster to guess at than the lock screen.
        std::thread::sleep(Duration::from_secs(1));
        return Ok(false);
    }
    let mut all = load();
    all.retain(|p| p.id != made.id);
    all.push(made);
    crate::settings::write_private(&file(), &serde_json::to_vec_pretty(&all)?)?;
    if let Some(shared) = crate::server::shared() {
        look(&shared.events, false);
    }
    Ok(true)
}

// ---- The lock screen, and viewers ----

/// What a viewer that just joined should know: the screen is locked, and what to sign.
pub fn current() -> Option<ServerMsg> {
    TOLD.lock().unwrap().as_ref().map(|(_, ask)| ServerMsg::Lock { ask: Some(ask.clone()) })
}

/// Tells viewers when the screen locks and unlocks, while there are any.
pub fn watch(events: broadcast::Sender<ServerMsg>) {
    if !supported() {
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
    let now = locked.and_then(|lock| {
        let passkeys: Vec<_> = load().into_iter().map(|p| AskPasskey { origin: p.origin, id: p.id }).collect();
        let challenge = match &*told {
            _ if passkeys.is_empty() => return None,
            Some((l, ask)) if *l == lock => ask.challenge.clone(),
            _ => challenge()?,
        };
        Some((lock, Ask { challenge, passkeys }))
    });
    if again || now != *told {
        let _ = events.send(ServerMsg::Lock { ask: now.as_ref().map(|(_, ask)| ask.clone()) });
    }
    *told = now;
}

fn challenge() -> Option<String> {
    let mut bytes = [0u8; 32];
    crate::control::getrandom(&mut bytes).ok()?;
    Some(crate::remote::b64url(&bytes))
}

/// Unlocks the screen with a passkey's answer. Either way viewers hear how it stands.
pub async fn unlock(shared: Arc<Shared>, answer: Answer, who: String) -> Result<()> {
    let _one = UNLOCKING.try_lock().context("already unlocking")?;
    tokio::task::spawn_blocking(move || {
        let done = open(&shared, &answer);
        match &done {
            Ok(()) => info!("{who} unlocked the screen with passkey {}", answer.id),
            Err(e) => warn!("{who} couldn't unlock the screen with a passkey: {e:#}"),
        }
        look(&shared.events, true);
        done
    })
    .await?
}

fn open(shared: &Shared, answer: &Answer) -> Result<()> {
    let (lock, asked) = {
        let mut told = TOLD.lock().unwrap();
        let (lock, ask) = told.as_mut().context("the screen isn't locked")?;
        // Good for one try: the next needs another answer.
        let next = challenge().context("no randomness")?;
        (*lock, std::mem::replace(&mut ask.challenge, next))
    };
    let passkeys = load();
    let passkey = passkeys.iter().find(|p| p.id == answer.id).context("that passkey isn't set up here")?;
    passkey.check(answer, &asked)?;
    let password = passkey.password(&answer.secret)?;
    // Asked first, so a password that changed is never tried at the lock screen.
    if !os::is_password(&password)? {
        off()?;
        bail!("this Mac's password changed. Set up passkey unlock again");
    }
    // Nothing a viewer is holding down goes with it.
    shared.injector.lock().unwrap().release_all();
    ensure!(os::locked()? == Some(lock), "the screen isn't locked any more");
    os::enter(&password, lock)
}

/// The real thing on a Mac; in test mode, a pretend one.
mod os {
    use super::*;

    #[cfg(target_os = "macos")]
    use super::mac as real;

    #[cfg(not(target_os = "macos"))]
    mod real {
        use super::*;
        pub fn locked() -> Result<Option<Locked>> {
            Ok(None)
        }
        pub fn is_password(_: &str) -> Result<bool> {
            bail!("only a Mac can be unlocked with a passkey")
        }
        pub fn enter(_: &str, _: Locked) -> Result<()> {
            bail!("only a Mac can be unlocked with a passkey")
        }
    }

    pub fn locked() -> Result<Option<Locked>> {
        if crate::testmode::enabled() { Ok(fake::locked()) } else { real::locked() }
    }

    pub fn is_password(password: &str) -> Result<bool> {
        if crate::testmode::enabled() { Ok(fake::is_password(password)) } else { real::is_password(password) }
    }

    pub fn enter(password: &str, lock: Locked) -> Result<()> {
        if crate::testmode::enabled() { fake::enter(password) } else { real::enter(password, lock) }
    }
}

/// Test mode's Mac: locked and unlocked by `POST /test/locked?on=`, its password set by
/// `POST /test/password?is=`.
pub mod fake {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    static PASSWORD: Mutex<String> = Mutex::new(String::new());
    static LOCKED: Mutex<Option<Locked>> = Mutex::new(None);

    pub fn lock(on: bool) {
        let now = || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        *LOCKED.lock().unwrap() = on.then(|| Locked { since: now() });
    }

    pub fn set_password(to: String) {
        *PASSWORD.lock().unwrap() = to;
    }

    pub fn locked() -> Option<Locked> {
        *LOCKED.lock().unwrap()
    }

    pub fn is_password(password: &str) -> bool {
        *PASSWORD.lock().unwrap() == password
    }

    pub fn enter(password: &str) -> Result<()> {
        ensure!(is_password(password), "the lock screen didn't take the password");
        lock(false);
        crate::testmode::record("unlock", serde_json::json!("password"));
        Ok(())
    }
}
