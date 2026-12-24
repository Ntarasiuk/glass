//! Your computers at glassdesk.dev: `glass account add` puts this computer on the account
//! you're signed in to there, through a one-time link; `glass account remove` takes it off
//! every account. The introducer only lists a computer when this host signed the claim
//! with its key, so nobody can add a computer they don't control. An account lists
//! computers and whether they're online; getting in still takes this host's own sign-in.
//!
//! The Glass app can sign in to that account too: see `signin`.

pub(crate) mod signin;

use anyhow::{Context, Result, ensure};
use serde_json::json;

use crate::remote::{HostKey, b64url};
use signin::{NAME_MAX, now};
pub(crate) use signin::post;
pub use signin::{Computer, computers, sign_in, sign_out, signed_in};

pub struct Claim {
    /// Opens where you're signed in and adds this computer, once, within minutes.
    pub url: String,
    pub name: String,
    pub expires: u64,
}

/// A one-time link that adds this computer to an account.
pub fn add() -> Result<Claim> {
    ensure!(
        crate::remote::enabled(),
        "remote access is off, and your account opens computers over it. Turn it on with: glass remote on"
    );
    let key = HostKey::load_or_create()?;
    let name: String = crate::support::computer_name().chars().take(NAME_MAX).collect();
    let mut code = [0u8; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut code).map_err(|_| anyhow::anyhow!("random"))?;
    let code = b64url(&code);
    let ts = now();
    let sig = key.sign(format!("glass-claim-v1\n{code}\n{ts}\n{name}").as_bytes())?;
    let v = post(
        "/api/claims",
        json!({ "key": key.public(), "code": code, "ts": ts, "name": name, "sig": sig }),
    )?;
    let mut url = v["url"].as_str().context("no link in the answer")?.to_string();
    // The same link pins the account's passkeys here, so they can open this computer. That
    // part comes after the `#`, which browsers don't send: glassdesk.dev never sees it.
    if !crate::settings::load().account_open_off
        && crate::policy::load().allows("links")
        && let Ok(open) = crate::actions::start_open_enrollment()
    {
        url.push_str(&format!("&open={open}"));
    }
    Ok(Claim {
        url,
        expires: v["expires"].as_u64().unwrap_or_default(),
        name,
    })
}

/// Takes this computer off every account it's on. Whichever passkeys it pinned go first, even
/// if the website can't be reached: it no longer takes commands from what it left.
pub fn remove() -> Result<u64> {
    crate::actions::forget_managers()?;
    crate::actions::forget_openers()?;
    let key = HostKey::load_or_create()?;
    let ts = now();
    let sig = key.sign(format!("glass-unclaim-v1\n{ts}").as_bytes())?;
    let v = post("/api/claims/remove", json!({ "key": key.public(), "ts": ts, "sig": sig }))?;
    Ok(v["removed"].as_u64().unwrap_or_default())
}

/// This computer's own key, to tell it apart in the account's list.
pub fn own_key() -> Option<String> {
    HostKey::load_or_create().ok().map(|k| k.public())
}
