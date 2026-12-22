//! Signing, checking, sealing. The arithmetic is that of aws-lc.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeyPair;
use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256, UnparsedPublicKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

pub(crate) fn to_64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub(crate) fn from_64(text: &str) -> Option<Vec<u8>> {
    STANDARD.decode(text.trim()).ok()
}

/// Whether a number is one that can stand between quotes and slashes: letters, digits, `-` and `_`.
pub(crate) fn plain(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// What is inside a text with or without `-----BEGIN ...-----` around it.
fn unwrapped(text: &str) -> Option<Vec<u8>> {
    let mut inside: String = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("-----END") {
            break;
        }
        if !line.starts_with("-----") {
            inside.push_str(line);
        }
    }
    from_64(&inside)
}

/// Our private key: RSA, PKCS#8 or PKCS#1, with or without lines around it.
pub(crate) fn private_key(text: &str) -> Option<KeyPair> {
    let bytes = unwrapped(text)?;
    KeyPair::from_pkcs8(&bytes)
        .or_else(|_| KeyPair::from_der(&bytes))
        .ok()
}

/// All certificates in a text, one after the other.
pub(crate) fn certificates(text: &str) -> Option<Vec<Vec<u8>>> {
    let parts = text.split("-----BEGIN CERTIFICATE-----").skip(1);
    parts.map(unwrapped).collect()
}

/// What we need of a certificate (X.509). Its signature is not checked: the shop gives it to us itself.
pub(crate) struct Certificate<'a> {
    /// The public key, with the kind of key before it.
    pub key: &'a [u8],
    /// Its number, the first byte first.
    pub serial: &'a [u8],
    /// Who made it: numbers of the kinds of names, and the names.
    pub issuer: Vec<(&'a [u8], &'a str)>,
    /// The number of the kind of signature.
    pub signed: &'a [u8],
}

/// A value of DER: its kind, what is in it, all of it, and what comes after it.
type Der<'a> = (u8, &'a [u8], &'a [u8], &'a [u8]);

fn value(bytes: &[u8]) -> Option<Der<'_>> {
    let (kind, first) = (*bytes.first()?, usize::from(*bytes.get(1)?));
    let (head, long) = if first < 0x80 {
        (2, first)
    } else {
        // So many bytes say how long it is.
        let count = first & 0x7f;
        if !(1..=4).contains(&count) {
            return None;
        }
        let long = bytes.get(2..2 + count)?;
        let long = long.iter().fold(0, |all, b| all << 8 | usize::from(*b));
        (2 + count, long)
    };
    let end = head.checked_add(long)?;
    let (all, rest) = bytes.split_at_checked(end)?;
    Some((kind, all.get(head..)?, all, rest))
}

impl<'a> Certificate<'a> {
    pub fn read(bytes: &'a [u8]) -> Option<Self> {
        const LIST: u8 = 0x30;
        let list = |bytes: &'a [u8]| value(bytes).filter(|v| v.0 == LIST);
        let (_, all, ..) = list(bytes)?;
        let (_, mut inside, ..) = list(all)?;
        // The version is only there if it is not the first one.
        if let (0xa0, _, _, rest) = value(inside)? {
            inside = rest;
        }
        let (_, serial, _, rest) = value(inside).filter(|v| v.0 == 2)?;
        let (_, kind, _, rest) = list(rest)?;
        let (_, signed, ..) = value(kind).filter(|v| v.0 == 6)?;
        let (_, mut names, _, rest) = list(rest)?;
        let mut issuer = Vec::new();
        while !names.is_empty() {
            let (_, mut set, _, others) = value(names).filter(|v| v.0 == 0x31)?;
            names = others;
            while !set.is_empty() {
                let (_, pair, _, more) = list(set)?;
                set = more;
                let (_, kind, _, name) = value(pair).filter(|v| v.0 == 6)?;
                let (_, name, ..) = value(name)?;
                issuer.push((kind, std::str::from_utf8(name).ok()?));
            }
        }
        // From when to when it is valid, and whose it is.
        let (_, _, _, rest) = list(rest)?;
        let (_, _, _, rest) = list(rest)?;
        let (_, _, key, _) = list(rest)?;
        Some(Self {
            key,
            serial,
            issuer,
            signed,
        })
    }
}

/// A number of any length in decimal digits.
pub(crate) fn decimal(number: &[u8]) -> String {
    let mut digits = vec![0_u8];
    for byte in number {
        let mut more = u32::from(*byte);
        for digit in &mut digits {
            more += u32::from(*digit) * 256;
            *digit = u8::try_from(more % 10).unwrap_or(0);
            more /= 10;
        }
        while more > 0 {
            digits.push(u8::try_from(more % 10).unwrap_or(0));
            more /= 10;
        }
    }
    digits.iter().rev().map(|d| char::from(b'0' + d)).collect()
}

/// Their public key as it is, or out of a certificate.
#[derive(Clone)]
pub(crate) struct PublicKey(Vec<u8>);

impl PublicKey {
    pub fn read(text: &str) -> Option<Self> {
        let bytes = unwrapped(text)?;
        let bytes = if text.contains("BEGIN CERTIFICATE") {
            Certificate::read(&bytes)?.key.to_vec()
        } else {
            bytes
        };
        // Whatever is no key is found out here and not with the first message.
        aws_lc_rs::rsa::PublicEncryptingKey::from_der(&bytes).ok()?;
        Some(Self(bytes))
    }

    /// Whether it signed this, by RSA with SHA-256; the signature in base64.
    pub fn signed(&self, message: &[u8], signature: &str) -> bool {
        let Some(signature) = from_64(signature) else {
            return false;
        };
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, &self.0)
            .verify(message, &signature)
            .is_ok()
    }

    /// Seals a short text so that only they can read it: RSA-OAEP with SHA-1, in base64.
    #[cfg(feature = "wechat")]
    pub fn seal(&self, text: &str) -> Option<String> {
        use aws_lc_rs::rsa::{OAEP_SHA1_MGF1SHA1, OaepPublicEncryptingKey, PublicEncryptingKey};
        let key =
            OaepPublicEncryptingKey::new(PublicEncryptingKey::from_der(&self.0).ok()?).ok()?;
        let mut out = vec![0; key.ciphertext_size()];
        let sealed = key
            .encrypt(&OAEP_SHA1_MGF1SHA1, text.as_bytes(), &mut out, None)
            .ok()?;
        Some(to_64(sealed))
    }
}

/// Signs with RSA and SHA-256, in base64. The same message always gets the same signature.
pub(crate) fn sign(key: &KeyPair, message: &[u8]) -> Option<String> {
    let mut out = vec![0; key.public_modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), message, &mut out)
        .ok()?;
    Some(to_64(&out))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
    let digits = bytes.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]);
    digits.collect()
}
