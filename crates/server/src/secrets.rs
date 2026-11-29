use anyhow::{Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::{Rng, RngCore, rngs::OsRng};
use ring::{aead, digest, hmac};

pub fn token() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn code() -> String {
    format!("{:06}", OsRng.gen_range(0..1_000_000))
}
pub fn hash(value: &str) -> Vec<u8> {
    digest::digest(&digest::SHA256, value.as_bytes())
        .as_ref()
        .into()
}

pub struct Secrets {
    otp: hmac::Key,
    mail: aead::LessSafeKey,
}

impl Secrets {
    pub fn new(master: &[u8]) -> Result<Self> {
        anyhow::ensure!(master.len() == 32, "expected a 32-byte master key");
        let root = hmac::Key::new(hmac::HMAC_SHA256, master);
        let derive = |purpose| hmac::sign(&root, purpose);
        let mail = aead::UnboundKey::new(
            &aead::CHACHA20_POLY1305,
            derive(b"hintstitch/v1/mail").as_ref(),
        )
        .map_err(|_| anyhow!("invalid mail key"))?;
        Ok(Self {
            otp: hmac::Key::new(hmac::HMAC_SHA256, derive(b"hintstitch/v1/otp").as_ref()),
            mail: aead::LessSafeKey::new(mail),
        })
    }
    pub fn verifier(&self, id: &str, code: &str) -> Vec<u8> {
        hmac::sign(&self.otp, format!("{id}:{code}").as_bytes())
            .as_ref()
            .into()
    }
    pub fn verify(&self, id: &str, code: &str, expected: &[u8]) -> bool {
        hmac::verify(&self.otp, format!("{id}:{code}").as_bytes(), expected).is_ok()
    }
    pub fn seal(&self, mut bytes: Vec<u8>) -> Result<Vec<u8>> {
        let mut nonce = [0; 12];
        OsRng.fill_bytes(&mut nonce);
        self.mail
            .seal_in_place_append_tag(
                aead::Nonce::assume_unique_for_key(nonce),
                aead::Aad::empty(),
                &mut bytes,
            )
            .map_err(|_| anyhow!("cannot seal delivery"))?;
        Ok([nonce.as_slice(), &bytes].concat())
    }
    pub fn open(&self, envelope: &mut [u8]) -> Result<Vec<u8>> {
        let (prefix, body) = envelope
            .split_at_mut_checked(12)
            .ok_or_else(|| anyhow!("invalid delivery"))?;
        let nonce = aead::Nonce::try_assume_unique_for_key(prefix)
            .map_err(|_| anyhow!("invalid delivery nonce"))?;
        self.mail
            .open_in_place(nonce, aead::Aad::empty(), body)
            .map(|s| s.to_vec())
            .map_err(|_| anyhow!("invalid delivery"))
    }
}
