//! Opening a Mac's lock screen from this app (`crate::unlock` is the Mac's side), with a
//! passkey of its own (`super::passkey`): the person confirms with Touch ID, their password
//! or Windows Hello, and the answer goes back as `unlock`, with the secret that opens the
//! password the Mac keeps.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::Target;
use super::passkey::{Key, confirm};
use crate::unlock::passkey::Ask;

/// Where this app's passkey for a computer belongs. No website can have this name, so none can
/// use it; and it's another for each computer, so none can ask for an answer meant for another.
pub fn origin(t: &Target) -> String {
    let computer = t.remote.as_ref().map_or(&t.dns, |(_, key)| key);
    let hash = ring::digest::digest(&ring::digest::SHA256, computer.as_bytes());
    let name: String = hash.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("https://{name}.glass-app.invalid")
}

/// Shown to be the person whose device this is, not just someone at it.
async fn verify(reason: String) -> Result<()> {
    if !confirm(reason).await? {
        bail!("set up Windows Hello first");
    }
    Ok(())
}

/// This app's passkey for the computer at `origin`, among those that may unlock it.
pub fn key<'a>(ask: &'a Ask, origin: &str) -> Option<&'a str> {
    ask.passkeys.iter().filter(|p| p.origin == origin).map(|p| p.id.as_str()).find(|id| Key::open(id).is_ok())
}

/// The `unlock` message that opens the lock screen `ask` is about, once the person confirms.
pub async fn unlock(ask: &Ask, origin: &str, computer: &str) -> Result<Value> {
    let key = Key::open(key(ask, origin).context("no passkey here for it")?)?;
    verify(format!("unlock {computer}")).await?;
    sign(&key, &ask.challenge, origin, key.count()?)
}

fn sign(key: &Key, challenge: &str, origin: &str, counter: u32) -> Result<Value> {
    let mut answer = key.sign(challenge, origin, counter, true)?;
    answer["t"] = "unlock".into();
    answer["secret"] = key.secret(origin).into();
    Ok(answer)
}

/// The `unlockSetup` message with a new passkey, for `computer` to let in. It still needs the
/// computer's `password`.
pub async fn set_up(origin: &str, computer: &str) -> Result<Value> {
    verify(format!("save a passkey for {computer}")).await?;
    Ok(made(&Key::make()?, origin))
}

fn made(key: &Key, origin: &str) -> Value {
    json!({ "t": "unlockSetup", "origin": origin, "id": key.id, "public_key": key.public(), "secret": key.secret(origin) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unlock::passkey::{Answer, NewPasskey, Passkey};

    fn to(link: &str) -> String {
        origin(&Target::from_url(link).unwrap())
    }

    #[test]
    fn this_apps_passkey_opens_only_the_password_of_the_mac_it_was_made_for() {
        let (key, _) = Key::generate().unwrap();
        let mac = to("mac.tail1234.ts.net");
        let mut new = made(&key, &mac);
        new["password"] = "hunter2".into();
        let passkey = Passkey::new(&serde_json::from_value::<NewPasskey>(new).unwrap()).unwrap();
        let answer = |origin: &str| serde_json::from_value::<Answer>(sign(&key, "abc", origin, 1).unwrap()).unwrap();
        let right = answer(&mac);
        passkey.check(&right, "abc").unwrap();
        assert_eq!(&*passkey.password(&right.secret).unwrap(), "hunter2");
        // Another computer that asks for the same passkey gets nothing it could use there.
        for other in [to("evil.tail1234.ts.net"), to("https://glassdesk.dev/app/#r=somekey")] {
            let wrong = answer(&other);
            assert!(passkey.check(&wrong, "abc").is_err());
            assert!(passkey.password(&wrong.secret).is_err());
        }
    }
}
