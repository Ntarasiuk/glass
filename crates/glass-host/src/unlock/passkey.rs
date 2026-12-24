//! What a passkey signs to unlock this Mac, the checks on its answer, and the Mac's password
//! sealed so that only that passkey opens it.
//!
//! The answer is an ordinary WebAuthn sign-in over a challenge made for this locking of the
//! screen and good for one try. With it comes the passkey's secret (WebAuthn's `prf`: 32 bytes
//! only that passkey can make, after Face ID, a fingerprint or a PIN). The password is kept
//! encrypted under it, so neither this Mac nor a copy of the file can read it alone.

use anyhow::{Context, Result, anyhow, ensure};
use ring::{aead, digest, hkdf, signature};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::remote::{b64url, b64url_decode};

/// A sealed password says nothing about its length.
const PADDED: usize = 256;
const SECRET_BYTES: usize = 32;

/// A secret, or a password, on its way through: never logged, and wiped when done with.
#[derive(Deserialize)]
#[serde(transparent)]
pub struct Private(String);

impl std::ops::Deref for Private {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Private {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(private)")
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// A passkey that unlocks this Mac, and the Mac's password as only it can open.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Passkey {
    /// Credential id (base64url).
    pub id: String,
    /// Public key: a raw P-256 point (base64url).
    pub key: String,
    /// The page it was made on, and must be used from.
    pub origin: String,
    /// The password: nonce and AES-256-GCM ciphertext (base64url).
    pub sealed: String,
}

/// What a viewer needs to have a passkey answer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ask {
    pub challenge: String,
    pub passkeys: Vec<AskPasskey>,
}

/// A passkey that would do, and the page it can be used from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct AskPasskey {
    pub origin: String,
    pub id: String,
}

/// A passkey just made for this (web/passkey.js), and the Mac's password for it to keep.
#[derive(Deserialize, Debug)]
pub struct NewPasskey {
    pub origin: String,
    pub id: String,
    /// SubjectPublicKeyInfo (what `getPublicKey()` gives).
    pub public_key: String,
    pub secret: Private,
    pub password: Private,
}

/// A passkey's answer to an [`Ask`], in the viewer's own words (web/passkey.js).
#[derive(Deserialize, Debug)]
pub struct Answer {
    pub id: String,
    pub client_data: String,
    pub authenticator_data: String,
    pub signature: String,
    pub secret: Private,
}

impl Passkey {
    pub fn new(n: &NewPasskey) -> Result<Self> {
        let origin = n.origin.trim_end_matches('/');
        ensure!(origin.starts_with("https://") || origin.starts_with("http://localhost"), "that page can't have a passkey");
        ensure!(unb64(&n.id).is_ok_and(|id| !id.is_empty()), "bad credential id");
        let point = crate::passkey::spki_point(&unb64(&n.public_key)?).context("not an ES256 passkey")?;
        let mut p = Self { id: n.id.clone(), key: b64url(&point), origin: origin.into(), sealed: String::new() };
        p.sealed = p.seal(&n.secret, &n.password)?;
        Ok(p)
    }

    /// The website it belongs to: the page's own name.
    fn rp_id(&self) -> &str {
        self.origin.split("://").nth(1).and_then(|h| h.split(':').next()).unwrap_or_default()
    }

    /// Did this passkey, having checked who the person is, sign `challenge` on its own page?
    pub fn check(&self, a: &Answer, challenge: &str) -> Result<()> {
        let client = unb64(&a.client_data)?;
        let auth = unb64(&a.authenticator_data)?;
        let data: serde_json::Value = serde_json::from_slice(&client).context("bad client data")?;
        ensure!(data["type"] == "webauthn.get", "not a sign-in");
        ensure!(data["challenge"] == challenge, "the passkey signed something else");
        ensure!(data["origin"] == self.origin.as_str(), "signed on another website");
        ensure!(data.get("crossOrigin").is_none_or(|c| c == false), "signed inside another website");
        // rpIdHash (32) | flags (1) | signCount (4) | …
        ensure!(auth.len() >= 37, "short authenticator data");
        ensure!(auth[..32] == *sha256(self.rp_id().as_bytes()).as_ref(), "signed for another website");
        ensure!(auth[32] & 0x01 != 0 && auth[32] & 0x04 != 0, "the passkey didn't check who you are");
        let signed = [&auth[..], sha256(&client).as_ref()].concat();
        signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, unb64(&self.key)?)
            .verify(&signed, &unb64(&a.signature)?)
            .map_err(|_| anyhow!("bad signature"))
    }

    fn seal(&self, secret: &str, password: &str) -> Result<String> {
        ensure!(!password.is_empty(), "the Mac needs a password");
        ensure!(password.len() < PADDED && !password.contains('\0'), "that password is too long");
        let mut nonce = [0u8; aead::NONCE_LEN];
        crate::control::getrandom(&mut nonce)?;
        let mut text = Vec::with_capacity(PADDED + aead::MAX_TAG_LEN);
        text.extend_from_slice(password.as_bytes());
        text.resize(PADDED, 0);
        self.cipher(secret)?
            .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), self.about(), &mut text)
            .map_err(|_| anyhow!("couldn't encrypt it"))?;
        Ok(b64url(&[&nonce[..], &text].concat()))
    }

    /// The Mac's password, given this passkey's secret.
    pub fn password(&self, secret: &str) -> Result<Private> {
        let mut bytes = unb64(&self.sealed)?;
        ensure!(bytes.len() == aead::NONCE_LEN + PADDED + aead::AES_256_GCM.tag_len(), "the saved password is damaged");
        let (nonce, text) = bytes.split_at_mut(aead::NONCE_LEN);
        let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| anyhow!("bad nonce"))?;
        let plain = self.cipher(secret)?.open_in_place(nonce, self.about(), text).map_err(|_| anyhow!("this passkey doesn’t open the saved password"))?;
        let end = plain.iter().position(|b| *b == 0).unwrap_or(PADDED);
        let password = std::str::from_utf8(&plain[..end]).map(|p| Private(p.into()));
        bytes.zeroize();
        Ok(password?)
    }

    /// Ties the ciphertext to this passkey and page.
    fn about(&self) -> aead::Aad<String> {
        aead::Aad::from(format!("{}\n{}\n{}", self.id, self.key, self.origin))
    }

    fn cipher(&self, secret: &str) -> Result<aead::LessSafeKey> {
        let mut secret = unb64(secret)?;
        ensure!(secret.len() == SECRET_BYTES, "that passkey can't keep a password");
        let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"glass-unlock-v1");
        let key = salt.extract(&secret).expand(&[b"password"], &aead::AES_256_GCM).map(aead::UnboundKey::from);
        secret.zeroize();
        Ok(aead::LessSafeKey::new(key.map_err(|_| anyhow!("couldn't make the key"))?))
    }
}

fn sha256(bytes: &[u8]) -> digest::Digest {
    digest::digest(&digest::SHA256, bytes)
}

fn unb64(s: &str) -> Result<Vec<u8>> {
    b64url_decode(s).context("bad base64url")
}

#[cfg(test)]
mod tests {
    use ring::signature::KeyPair;
    use serde_json::{Value, json};

    use super::*;

    const ORIGIN: &str = "https://mac.tail1234.ts.net:8080";
    const RP: &str = "mac.tail1234.ts.net";
    const PASSWORD: &str = "pässwörd \"quoted\" 3€";

    /// A phone: signs, and makes the same secret every time.
    struct Phone(signature::EcdsaKeyPair, [u8; 32]);

    impl Phone {
        fn new() -> Self {
            let rng = ring::rand::SystemRandom::new();
            let alg = &signature::ECDSA_P256_SHA256_ASN1_SIGNING;
            let doc = signature::EcdsaKeyPair::generate_pkcs8(alg, &rng).unwrap();
            let mut secret = [0; 32];
            crate::control::getrandom(&mut secret).unwrap();
            Self(signature::EcdsaKeyPair::from_pkcs8(alg, doc.as_ref(), &rng).unwrap(), secret)
        }

        fn made(&self, origin: &str) -> NewPasskey {
            NewPasskey {
                origin: origin.into(),
                id: "Y3JlZA".into(),
                public_key: b64url(&[&crate::passkey::P256_SPKI_PREFIX, self.0.public_key().as_ref()].concat()),
                secret: Private(b64url(&self.1)),
                password: Private(PASSWORD.into()),
            }
        }

        fn sign(&self, client: Value, rp: &str, flags: u8) -> Answer {
            let client = client.to_string().into_bytes();
            let auth = [sha256(rp.as_bytes()).as_ref(), &[flags], &[0; 4]].concat();
            let signed = [&auth[..], sha256(&client).as_ref()].concat();
            let sig = self.0.sign(&ring::rand::SystemRandom::new(), &signed).unwrap();
            Answer {
                id: "Y3JlZA".into(),
                client_data: b64url(&client),
                authenticator_data: b64url(&auth),
                signature: b64url(sig.as_ref()),
                secret: Private(b64url(&self.1)),
            }
        }
    }

    fn client() -> Value {
        json!({"type": "webauthn.get", "challenge": "abc", "origin": ORIGIN, "crossOrigin": false})
    }

    #[test]
    fn only_a_checked_sign_in_on_its_own_page_counts() {
        let (phone, stranger) = (Phone::new(), Phone::new());
        let p = Passkey::new(&phone.made(ORIGIN)).unwrap();
        p.check(&phone.sign(client(), RP, 0x05), "abc").unwrap();
        let with = |key: &str, value: Value| {
            let mut c = client();
            c[key] = value;
            phone.sign(c, RP, 0x05)
        };
        for (answer, why) in [
            (stranger.sign(client(), RP, 0x05), "bad signature"),
            (with("type", json!("webauthn.create")), "not a sign-in"),
            (with("challenge", json!("abd")), "the passkey signed something else"),
            (with("origin", json!("https://glassdesk.dev")), "signed on another website"),
            (with("crossOrigin", json!(true)), "signed inside another website"),
            (phone.sign(client(), "evil.example", 0x05), "signed for another website"),
            (phone.sign(client(), RP, 0x01), "the passkey didn't check who you are"),
            (phone.sign(client(), RP, 0x04), "the passkey didn't check who you are"),
        ] {
            assert_eq!(p.check(&answer, "abc").unwrap_err().to_string(), why);
        }
        for junk in ["", "!", "AAAA"] {
            assert!(p.check(&Answer { client_data: junk.into(), ..phone.sign(client(), RP, 0x05) }, "abc").is_err());
            assert!(p.check(&Answer { authenticator_data: junk.into(), ..phone.sign(client(), RP, 0x05) }, "abc").is_err());
            assert!(p.check(&Answer { signature: junk.into(), ..phone.sign(client(), RP, 0x05) }, "abc").is_err());
        }
    }

    #[test]
    fn only_that_passkeys_secret_opens_the_password() {
        let (phone, stranger) = (Phone::new(), Phone::new());
        let p = Passkey::new(&phone.made(ORIGIN)).unwrap();
        assert_eq!(&*p.password(&b64url(&phone.1)).unwrap(), PASSWORD);
        assert!(p.password(&b64url(&stranger.1)).is_err());
        for bad in ["", "!", &b64url(&[0; 16])] {
            assert!(p.password(bad).is_err());
        }
        // Moved to another passkey or page, or changed: refused.
        assert!(Passkey { id: "b3RoZXI".into(), ..p.clone() }.password(&b64url(&phone.1)).is_err());
        assert!(Passkey { origin: "https://evil.example".into(), ..p.clone() }.password(&b64url(&phone.1)).is_err());
        let mut bytes = unb64(&p.sealed).unwrap();
        bytes[40] ^= 1;
        assert!(Passkey { sealed: b64url(&bytes), ..p.clone() }.password(&b64url(&phone.1)).is_err());
        assert!(Passkey { sealed: "AAAA".into(), ..p.clone() }.password(&b64url(&phone.1)).is_err());
    }

    #[test]
    fn what_is_kept_gives_nothing_away() {
        let phone = Phone::new();
        let kept = |password: &str| {
            let made = NewPasskey { password: Private(password.into()), ..phone.made(ORIGIN) };
            assert!(!format!("{made:?}").contains(password));
            serde_json::to_string(&Passkey::new(&made).unwrap()).unwrap()
        };
        let (short, long) = (kept("hunter2"), kept("correct horse battery staple"));
        assert!(!short.contains("hunter2") && !short.contains(&b64url(b"hunter2")) && !short.contains(&b64url(&phone.1)));
        assert_eq!(short.len(), long.len());
        // The same password twice looks different.
        assert_ne!(short, kept("hunter2"));
    }

    #[test]
    fn odd_passkeys_and_passwords_are_refused() {
        let phone = Phone::new();
        for bad in [
            NewPasskey { origin: "http://mac.example".into(), ..phone.made(ORIGIN) },
            NewPasskey { id: String::new(), ..phone.made(ORIGIN) },
            NewPasskey { public_key: b64url(&[4; 65]), ..phone.made(ORIGIN) },
            NewPasskey { secret: Private(String::new()), ..phone.made(ORIGIN) },
            NewPasskey { password: Private(String::new()), ..phone.made(ORIGIN) },
            NewPasskey { password: Private("x".repeat(PADDED)), ..phone.made(ORIGIN) },
        ] {
            assert!(Passkey::new(&bad).is_err(), "{bad:?}");
        }
        assert_eq!(&*Passkey::new(&NewPasskey { password: Private("x".repeat(PADDED - 1)), ..phone.made(ORIGIN) }).unwrap().password(&b64url(&phone.1)).unwrap(), "x".repeat(PADDED - 1));
    }
}
