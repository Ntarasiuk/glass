//! Opening a Mac's lock screen from this app (`crate::unlock` is the Mac's side), with a
//! passkey of its own (`super::passkey`): the person confirms with Touch ID, their password
//! or Windows Hello, and the answer goes back as `unlock`.

use anyhow::{Context, Result, bail};
use glass_unlock::ticket::Ask;
use serde_json::{Value, json};

use super::passkey::{Key, confirm};

/// Where this app's unlocking passkeys belong: no website can have this name, so none can
/// use them, and they never sign anything but an unlock.
const ORIGIN: &str = "https://glass-app.invalid";

/// Shown to be the person whose device this is, not just someone at it.
async fn verify(reason: String) -> Result<()> {
    if !confirm(reason).await? {
        bail!("set up Windows Hello first");
    }
    Ok(())
}

/// This app's passkey among those that may unlock the computer.
pub fn key(ask: &Ask) -> Option<&str> {
    ask.passkeys.iter().filter(|p| p.origin == ORIGIN).map(|p| p.id.as_str()).find(|id| Key::open(id).is_ok())
}

/// The `unlock` message that opens the lock screen `ask` is about, once the person confirms.
pub async fn unlock(ask: &Ask, computer: &str) -> Result<Value> {
    let key = Key::open(key(ask).context("no passkey here for it")?)?;
    verify(format!("unlock {computer}")).await?;
    sign(&key, &ask.statement, key.count()?)
}

/// Signs the statement itself, whatever challenge came with it.
fn sign(key: &Key, statement: &str, counter: u32) -> Result<Value> {
    let mut answer = key.sign(&glass_unlock::ticket::challenge(statement), ORIGIN, counter, true)?;
    answer["t"] = "unlock".into();
    answer["statement"] = statement.into();
    Ok(answer)
}

/// The `unlockSetup` message with a new passkey, for `computer` to let in.
pub async fn set_up(computer: &str) -> Result<Value> {
    verify(format!("save a passkey for {computer}")).await?;
    let key = Key::make()?;
    Ok(json!({ "t": "unlockSetup", "origin": ORIGIN, "id": key.id, "public_key": key.public() }))
}

#[cfg(test)]
mod tests {
    use glass_unlock::ticket::{Locked, Pin, Settings, Ticket, check, key_from_spki};

    use super::super::passkey::rp_id;
    use super::*;

    #[test]
    fn this_apps_passkey_unlocks_the_mac_it_was_pinned_on() {
        let (key, _) = Key::generate().unwrap();
        let pin = Pin { uid: 501, cred: key.id.clone(), key: key_from_spki(&key.public()).unwrap(), rp_id: rp_id(ORIGIN).into(), origin: ORIGIN.into() };
        pin.check().unwrap();
        let settings = Settings { host: "mac".into(), pins: vec![pin] };
        let locked = Locked { uid: 501, since: 1000 };
        let ask = Ask::new(&settings, locked, 2000).unwrap();
        let ticket = |v: Value| serde_json::from_value::<Ticket>(v).unwrap();
        check(&ticket(sign(&key, &ask.statement, 1).unwrap()), &settings, locked, 2000).unwrap();
        // A sign-in anywhere else with the same key opens nothing, whatever it was told to sign.
        let mut elsewhere = key.sign(&ask.challenge, "https://glassdesk.dev", 2, true).unwrap();
        elsewhere["statement"] = ask.statement.clone().into();
        assert!(check(&ticket(elsewhere), &settings, locked, 2000).is_err());
    }
}
