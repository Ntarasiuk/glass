//! What the host and every native viewer agree on beyond the packets themselves
//! (`glass-proto`): ids and signatures, the streams' tags, and which addresses are private.
//! No state and nothing platform-specific, so the Android app (`crates/glass-android`)
//! compiles this same file.

use std::net::IpAddr;

// ---- Streams: the first byte says what it carries ----

pub const STREAM_INPUT: u8 = b'I';
pub const STREAM_FILE: u8 = b'F';
/// host -> client: a lossless (PNG) picture of part of a stream, see `lossless`.
pub const STREAM_LOSSLESS: u8 = b'P';
/// Either way: a clipboard with an image, see `clip` (header, then the image bytes).
pub const STREAM_CLIPBOARD: u8 = b'C';

// ---- Identity ----

pub fn id_for(public_key: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, public_key);
    b64url(&digest.as_ref()[..16])
}

/// What a host signs to vouch for its self-signed certificate (by its SHA-256): a viewer
/// that saved this computer's direct key then knows the address still leads to it.
pub fn direct_payload(cert_hash: &[u8]) -> Vec<u8> {
    let hex: String = cert_hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("glass-direct-v1\n{hex}").into_bytes()
}

/// Whether `sig` is `key`'s signature over `msg` (both base64url, as [`HostKey`] gives them).
pub fn verify(key: &str, msg: &[u8], sig: &str) -> bool {
    let (Some(key), Some(sig)) = (b64url_decode(key), b64url_decode(sig)) else { return false };
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &key).verify(msg, &sig).is_ok()
}

/// What the host signs for an answer: both SDPs, so neither side can be swapped.
pub fn signed_payload(offer_sdp: &str, answer_sdp: &str) -> Vec<u8> {
    format!("glass-rtc-v1\n{offer_sdp}\n--\n{answer_sdp}").into_bytes()
}

/// What an owner's passkey says yes to: a hash of the viewer's secret.
pub fn grant_hash(secret: &str) -> String {
    b64url(ring::digest::digest(&ring::digest::SHA256, format!("glass-open-grant-v1\n{secret}").as_bytes()).as_ref())
}

/// The id a computer with this public key announces itself by on its network (`nearby`).
pub fn nearby_id(key: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, format!("glass-nearby-v1\n{key}").as_bytes());
    digest.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

// ---- base64url ----

pub fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// Decodes base64url (padding optional; standard `+/` accepted too).
pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ---- Addresses ----

pub fn link_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
    }
}

/// Home and office address ranges: an ISP that hands every customer a public address on
/// one big subnet doesn't make its other customers "nearby".
pub fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        // Unique local (fc00::/7) and link-local.
        IpAddr::V6(v6) => v6.segments()[0] & 0xfe00 == 0xfc00 || link_local(ip),
    }
}
