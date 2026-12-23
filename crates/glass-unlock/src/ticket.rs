//! What a passkey signs to unlock this Mac, and the checks on it.
//!
//! The signature is an ordinary WebAuthn sign-in whose challenge is a hash of a [`Statement`].
//! The statement names this Mac, the user, *this* locking of the screen (when it locked) and a
//! nonce, and lasts two minutes, so a signature can't be kept for later or used elsewhere.

use anyhow::{Context, Result, ensure};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::{digest, signature};
use serde::{Deserialize, Serialize};

/// How long a statement may last.
pub const LASTS_SECS: u64 = 120;
const NONCE_BYTES: usize = 16;
/// Keeps these signatures apart from everything else the same passkey signs for Glass.
const DOMAIN: &str = "glass-unlock-v1\n";
/// SubjectPublicKeyInfo header of a P-256 key; the 65-byte point follows.
const SPKI_P256: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

/// A passkey that may unlock this Mac for one user. Only root can add one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub uid: u32,
    /// Credential id (base64url).
    pub cred: String,
    /// Public key: a raw P-256 point (base64url).
    pub key: String,
    /// The website the passkey belongs to, and the page it must be used from.
    pub rp_id: String,
    pub origin: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Names this Mac in statements: random, made when it's set up.
    pub host: String,
    pub pins: Vec<Pin>,
}

impl Pin {
    /// Could this be a passkey's pin at all? Root asks, before trusting it.
    pub fn check(&self) -> Result<()> {
        ensure!(self.uid != 0, "root's screen can't be unlocked this way");
        ensure!(unb64(&self.cred).is_ok_and(|id| !id.is_empty()), "bad credential id");
        ensure!(unb64(&self.key).is_ok_and(|k| k.len() == 65 && k[0] == 4), "not an ES256 passkey");
        // A passkey works on its website's own pages, or a subdomain's.
        let host = self.origin.split_once("://").filter(|(scheme, _)| matches!(*scheme, "https" | "http")).map(|(_, rest)| rest.split(':').next().unwrap_or(rest));
        ensure!(!self.rp_id.is_empty() && host.is_some_and(|h| h == self.rp_id || h.ends_with(&format!(".{}", self.rp_id))), "that page can't use that passkey");
        Ok(())
    }
}

/// The locked session on the console.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Locked {
    pub uid: u32,
    /// When it locked (Unix time).
    pub since: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    v: u8,
    #[serde(rename = "do")]
    act: String,
    host: String,
    uid: u32,
    locked: u64,
    pub nonce: String,
    exp: u64,
}

impl Statement {
    pub fn new(settings: &Settings, locked: Locked, now: u64) -> Result<Self> {
        let mut nonce = [0u8; NONCE_BYTES];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut nonce).map_err(|_| anyhow::anyhow!("no randomness"))?;
        Ok(Self {
            v: 1,
            act: "unlock".into(),
            host: settings.host.clone(),
            uid: locked.uid,
            locked: locked.since,
            nonce: b64(&nonce),
            exp: now + LASTS_SECS,
        })
    }
}

/// What a viewer needs to have a passkey sign, and the statement to send back with it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ask {
    pub statement: String,
    pub challenge: String,
    pub passkeys: Vec<AskPasskey>,
}

/// A passkey that would do, and the page it can be used from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AskPasskey {
    pub origin: String,
    pub id: String,
}

impl Ask {
    pub fn new(settings: &Settings, locked: Locked, now: u64) -> Result<Self> {
        let statement = serde_json::to_string(&Statement::new(settings, locked, now)?)?;
        let passkeys = settings.pins.iter().filter(|p| p.uid == locked.uid).map(|p| AskPasskey { origin: p.origin.clone(), id: p.cred.clone() }).collect();
        Ok(Self { challenge: challenge(&statement), statement, passkeys })
    }
}

/// The WebAuthn challenge for a statement's exact text.
pub fn challenge(statement: &str) -> String {
    b64(sha256(&[DOMAIN.as_bytes(), statement.as_bytes()].concat()).as_ref())
}

/// A statement and the passkey's answer to it, in the viewer's own words (web/passkey.js).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Ticket {
    pub statement: String,
    pub id: String,
    pub client_data: String,
    pub authenticator_data: String,
    pub signature: String,
}

/// May `ticket` open this locked screen now? The statement, for its nonce, if so.
pub fn check(ticket: &Ticket, settings: &Settings, locked: Locked, now: u64) -> Result<Statement> {
    let s: Statement = serde_json::from_str(&ticket.statement).context("bad statement")?;
    ensure!(s.v == 1 && s.act == "unlock", "not an unlock statement");
    ensure!(!settings.host.is_empty() && s.host == settings.host, "for another Mac");
    ensure!(s.uid == locked.uid, "for another user");
    ensure!(s.locked == locked.since, "for another time the screen was locked");
    ensure!(s.exp > now, "expired");
    ensure!(s.exp <= now + LASTS_SECS, "lasts too long");
    ensure!(unb64(&s.nonce).is_ok_and(|n| n.len() == NONCE_BYTES), "bad nonce");

    let pin = settings.pins.iter().find(|p| p.uid == s.uid && p.cred == ticket.id).context("that passkey isn't pinned for this user")?;
    let client = unb64(&ticket.client_data)?;
    let auth = unb64(&ticket.authenticator_data)?;
    let data: serde_json::Value = serde_json::from_slice(&client).context("bad client data")?;
    ensure!(data["type"] == "webauthn.get", "not a sign-in");
    ensure!(data["challenge"] == challenge(&ticket.statement), "the passkey signed something else");
    ensure!(data["origin"] == pin.origin.as_str(), "signed on another website");
    ensure!(data.get("crossOrigin").is_none_or(|c| c == false), "signed inside another website");
    // rpIdHash (32) | flags (1) | signCount (4) | …
    ensure!(auth.len() >= 37, "short authenticator data");
    ensure!(auth[..32] == *sha256(pin.rp_id.as_bytes()).as_ref(), "signed for another website");
    ensure!(auth[32] & 0x01 != 0 && auth[32] & 0x04 != 0, "the passkey didn't check who you are");
    let signed = [&auth[..], sha256(&client).as_ref()].concat();
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, unb64(&pin.key)?)
        .verify(&signed, &unb64(&ticket.signature)?)
        .map_err(|_| anyhow::anyhow!("bad signature"))?;
    Ok(s)
}

/// The raw point of a P-256 SubjectPublicKeyInfo (what `getPublicKey()` gives), as a pin's key.
pub fn key_from_spki(spki: &str) -> Result<String> {
    let spki = unb64(spki)?;
    let point = spki.strip_prefix(&SPKI_P256[..]).filter(|p| p.len() == 65 && p[0] == 4).context("not an ES256 passkey")?;
    Ok(b64(point))
}

fn sha256(bytes: &[u8]) -> digest::Digest {
    digest::digest(&digest::SHA256, bytes)
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(s: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).context("bad base64url")
}

#[cfg(test)]
mod tests {
    use ring::signature::KeyPair;
    use serde_json::json;

    use super::*;

    const NOW: u64 = 1_800_000_000;
    const RP: &str = "glassdesk.dev";
    const ORIGIN: &str = "https://glassdesk.dev";
    const LOCKED: Locked = Locked { uid: 501, since: NOW - 600 };

    struct Passkey(signature::EcdsaKeyPair);

    impl Passkey {
        fn new() -> Self {
            let rng = ring::rand::SystemRandom::new();
            let alg = &signature::ECDSA_P256_SHA256_ASN1_SIGNING;
            let doc = signature::EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
            Self(signature::EcdsaKeyPair::from_pkcs8(alg, doc.as_ref(), &rng).unwrap())
        }

        fn settings(&self) -> Settings {
            let key = b64(self.0.public_key().as_ref());
            Settings { host: "mac-1".into(), pins: vec![Pin { uid: 501, cred: "Y3JlZA".into(), key, rp_id: RP.into(), origin: ORIGIN.into() }] }
        }

        fn sign_as(&self, statement: &str, client: serde_json::Value, rp: &str, flags: u8) -> Ticket {
            let client = client.to_string().into_bytes();
            let auth = [sha256(rp.as_bytes()).as_ref(), &[flags], &[0; 4]].concat();
            let signed = [&auth[..], sha256(&client).as_ref()].concat();
            let sig = self.0.sign(&ring::rand::SystemRandom::new(), &signed).unwrap();
            Ticket { statement: statement.into(), id: "Y3JlZA".into(), client_data: b64(&client), authenticator_data: b64(&auth), signature: b64(sig.as_ref()) }
        }

        fn sign(&self, statement: &str) -> Ticket {
            self.sign_as(statement, client(statement), RP, 0x05)
        }
    }

    fn client(statement: &str) -> serde_json::Value {
        json!({"type": "webauthn.get", "challenge": challenge(statement), "origin": ORIGIN, "crossOrigin": false})
    }

    fn statement(settings: &Settings) -> String {
        serde_json::to_string(&Statement::new(settings, LOCKED, NOW).unwrap()).unwrap()
    }

    fn refusal(t: &Ticket, s: &Settings, l: Locked, now: u64) -> String {
        check(t, s, l, now).unwrap_err().to_string()
    }

    #[test]
    fn a_pinned_passkey_that_checked_you_unlocks() {
        let p = Passkey::new();
        let s = p.settings();
        let t = p.sign(&statement(&s));
        check(&t, &s, LOCKED, NOW).unwrap();
        check(&t, &s, LOCKED, NOW + LASTS_SECS - 1).unwrap();
    }

    #[test]
    fn a_ticket_is_for_this_mac_this_user_this_lock_and_now() {
        let p = Passkey::new();
        let s = p.settings();
        let t = p.sign(&statement(&s));
        assert_eq!(refusal(&t, &s, LOCKED, NOW + LASTS_SECS), "expired");
        assert_eq!(refusal(&t, &s, LOCKED, NOW - 1), "lasts too long");
        assert_eq!(refusal(&t, &s, Locked { since: LOCKED.since + 1, ..LOCKED }, NOW), "for another time the screen was locked");
        assert_eq!(refusal(&t, &s, Locked { uid: 502, ..LOCKED }, NOW), "for another user");
        assert_eq!(refusal(&t, &Settings { host: "mac-2".into(), ..s.clone() }, LOCKED, NOW), "for another Mac");
        // Settings without a name for this Mac open nothing.
        let nameless = Settings { host: String::new(), ..s };
        assert_eq!(refusal(&p.sign(&statement(&nameless)), &nameless, LOCKED, NOW), "for another Mac");
    }

    #[test]
    fn only_a_passkey_pinned_for_the_user_counts() {
        let (p, stranger) = (Passkey::new(), Passkey::new());
        let s = p.settings();
        let text = statement(&s);
        assert_eq!(refusal(&stranger.sign(&text), &s, LOCKED, NOW), "bad signature");
        let unknown = Ticket { id: "b3RoZXI".into(), ..p.sign(&text) };
        assert_eq!(refusal(&unknown, &s, LOCKED, NOW), "that passkey isn't pinned for this user");
        let mut other = s.clone();
        other.pins[0].uid = 502;
        assert_eq!(refusal(&p.sign(&text), &other, LOCKED, NOW), "that passkey isn't pinned for this user");
        assert!(check(&p.sign(&text), &Settings { pins: vec![], ..s }, LOCKED, NOW).is_err());
    }

    #[test]
    fn the_signature_must_be_a_verified_sign_in_on_the_pinned_site() {
        let p = Passkey::new();
        let s = p.settings();
        let text = statement(&s);
        let with = |key: &str, value: serde_json::Value| {
            let mut c = client(&text);
            c[key] = value;
            p.sign_as(&text, c, RP, 0x05)
        };
        for (t, why) in [
            (with("type", json!("webauthn.create")), "not a sign-in"),
            (with("origin", json!("https://evil.example")), "signed on another website"),
            (with("crossOrigin", json!(true)), "signed inside another website"),
            (with("challenge", json!(challenge("something else"))), "the passkey signed something else"),
            // The bare hash is what a fleet command would sign: it must not unlock.
            (with("challenge", json!(b64(sha256(text.as_bytes()).as_ref()))), "the passkey signed something else"),
            (p.sign_as(&text, client(&text), "evil.example", 0x05), "signed for another website"),
            (p.sign_as(&text, client(&text), RP, 0x01), "the passkey didn't check who you are"),
            (p.sign_as(&text, client(&text), RP, 0x04), "the passkey didn't check who you are"),
        ] {
            assert_eq!(refusal(&t, &s, LOCKED, NOW), why);
        }
    }

    #[test]
    fn a_viewer_is_asked_with_its_users_passkeys_only() {
        let p = Passkey::new();
        let mut s = p.settings();
        s.pins.push(Pin { uid: 502, cred: "b3RoZXI".into(), ..s.pins[0].clone() });
        let ask = Ask::new(&s, LOCKED, NOW).unwrap();
        assert_eq!(ask.passkeys, [AskPasskey { origin: ORIGIN.into(), id: "Y3JlZA".into() }]);
        assert_eq!(ask.challenge, challenge(&ask.statement));
        check(&p.sign(&ask.statement), &s, LOCKED, NOW).unwrap();
    }

    #[test]
    fn a_pin_must_be_a_passkey_of_the_pages_own_website() {
        let good = Passkey::new().settings().pins.remove(0);
        good.check().unwrap();
        Pin { rp_id: "localhost".into(), origin: "http://localhost:9000".into(), ..good.clone() }.check().unwrap();
        Pin { origin: "https://mac.glassdesk.dev:8443".into(), ..good.clone() }.check().unwrap();
        for bad in [
            Pin { uid: 0, ..good.clone() },
            Pin { cred: String::new(), ..good.clone() },
            Pin { cred: "not base64".into(), ..good.clone() },
            Pin { key: b64(&[2; 33]), ..good.clone() },
            Pin { rp_id: String::new(), ..good.clone() },
            Pin { origin: "https://evilglassdesk.dev".into(), ..good.clone() },
            Pin { origin: "https://glassdesk.dev.evil.example".into(), ..good.clone() },
            Pin { origin: "glassdesk.dev".into(), ..good.clone() },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_changed_ticket_is_refused() {
        let p = Passkey::new();
        let s = p.settings();
        let good = p.sign(&statement(&s));
        // A later expiry, a flipped byte in each part, and parts that aren't base64url.
        let later = good.statement.replace(&format!("{}", NOW + LASTS_SECS), &format!("{}", NOW + LASTS_SECS + 60));
        assert!(check(&Ticket { statement: later, ..good.clone() }, &s, LOCKED, NOW + 60).is_err());
        let flip = |v: &str| {
            let mut b = unb64(v).unwrap();
            *b.last_mut().unwrap() ^= 1;
            b64(&b)
        };
        assert!(check(&Ticket { client_data: flip(&good.client_data), ..good.clone() }, &s, LOCKED, NOW).is_err());
        assert!(check(&Ticket { authenticator_data: flip(&good.authenticator_data), ..good.clone() }, &s, LOCKED, NOW).is_err());
        assert!(check(&Ticket { signature: flip(&good.signature), ..good.clone() }, &s, LOCKED, NOW).is_err());
        for junk in ["", "!", "AAAA"] {
            assert!(check(&Ticket { client_data: junk.into(), ..good.clone() }, &s, LOCKED, NOW).is_err());
            assert!(check(&Ticket { authenticator_data: junk.into(), ..good.clone() }, &s, LOCKED, NOW).is_err());
            assert!(check(&Ticket { signature: junk.into(), ..good.clone() }, &s, LOCKED, NOW).is_err());
            assert!(check(&Ticket { statement: junk.into(), ..good.clone() }, &s, LOCKED, NOW).is_err());
        }
        let extra = good.statement.replacen('{', "{\"also\":1,", 1);
        assert!(check(&p.sign(&extra), &s, LOCKED, NOW).is_err());
    }
}
