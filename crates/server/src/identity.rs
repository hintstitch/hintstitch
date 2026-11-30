//! Project-scoped visitor assertions signed by the host application's backend.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use lettre::Address;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::Deserialize;

pub fn public_key(encoded: &str) -> Option<[u8; 32]> {
    URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    alg: String,
    typ: String,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: String,
    sub: String,
    iat: i64,
    exp: i64,
    nbf: Option<i64>,
}

pub fn verify(token: &str, key: &str, issuer: &str, audience: &str, now: i64) -> Option<String> {
    if token.len() > 4096 {
        return None;
    }
    let (signed, sig) = token.rsplit_once('.')?;
    let (header, payload) = signed.split_once('.')?;
    let header: Header = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).ok()?).ok()?;
    if header.alg != "EdDSA" || header.typ != "JWT" {
        return None;
    }
    UnparsedPublicKey::new(&ED25519, public_key(key)?)
        .verify(signed.as_bytes(), &URL_SAFE_NO_PAD.decode(sig).ok()?)
        .ok()?;
    let c: Claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    if c.iss != issuer
        || c.aud != audience
        || c.iat > now
        || c.exp <= now
        || c.exp.checked_sub(c.iat)? > 300
        || c.nbf.is_some_and(|t| t > now)
    {
        return None;
    }
    let address: Address = c.sub.parse().ok()?;
    Some(format!(
        "{}@{}",
        address.user(),
        address.domain().to_ascii_lowercase()
    ))
}
