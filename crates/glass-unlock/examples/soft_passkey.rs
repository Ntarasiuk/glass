//! A passkey in a file, for tests: answers like web/passkey.js, and can answer wrongly.
//!
//!   soft_passkey pin <key-file> <uid> <origin>              -> makes one; what `setup` takes
//!   soft_passkey get <key-file> <origin> [uv|no-uv]  < ask  -> an `answer` ticket

use anyhow::{Context, Result, bail};
use glass_unlock::ticket::{Pin, b64};
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING as ALG, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};

fn load(path: &str) -> Result<EcdsaKeyPair> {
    EcdsaKeyPair::from_pkcs8(&ALG, &std::fs::read(path)?, &SystemRandom::new()).ok().context("bad key file")
}

fn id(k: &EcdsaKeyPair) -> String {
    b64(&digest(&SHA256, k.public_key().as_ref()).as_ref()[..16])
}

fn rp_id(origin: &str) -> Result<&str> {
    origin.split("://").nth(1).and_then(|h| h.split(':').next()).context("origin")
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rng = SystemRandom::new();
    let out = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["pin", file, uid, origin] => {
            std::fs::write(file, EcdsaKeyPair::generate_pkcs8(&ALG, &rng).ok().context("key")?)?;
            let k = load(file)?;
            let pin = Pin { uid: uid.parse()?, cred: id(&k), key: b64(k.public_key().as_ref()), rp_id: rp_id(origin)?.into(), origin: origin.into() };
            println!("{}", b64(&serde_json::to_vec(&[pin])?));
            return Ok(());
        }
        ["get", file, origin, ref rest @ ..] => {
            let k = load(file)?;
            let ask: Value = serde_json::from_reader(std::io::stdin())?;
            let client = json!({"type": "webauthn.get", "challenge": ask["challenge"], "origin": origin, "crossOrigin": false}).to_string();
            let flags = if rest == ["no-uv"] { 0x01 } else { 0x05 };
            let auth = [digest(&SHA256, rp_id(origin)?.as_bytes()).as_ref(), &[flags], &[0; 4]].concat();
            let signed = [&auth[..], digest(&SHA256, client.as_bytes()).as_ref()].concat();
            let sig = k.sign(&rng, &signed).ok().context("sign")?;
            json!({"mode": "get", "statement": ask["statement"], "id": id(&k), "client_data": b64(client.as_bytes()), "authenticator_data": b64(&auth), "signature": b64(sig.as_ref())})
        }
        _ => bail!("soft_passkey pin|get …"),
    };
    println!("{out}");
    Ok(())
}
