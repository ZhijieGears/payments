//! Keys made for one run, and what several cases need.

use std::sync::OnceLock;

use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der, PublicKeyX509Der};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::{
    KeyPair as _, RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256, UnparsedPublicKey,
};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http::{Request, Response};
use jiff::Timestamp;
use payments::{Call, Order, Which};

pub struct Pair {
    pub private: String,
    pub public: String,
    key: KeyPair,
}

impl Pair {
    fn make() -> Self {
        let key = KeyPair::generate(KeySize::Rsa2048).unwrap();
        let private: Pkcs8V1Der = key.as_der().unwrap();
        let public: PublicKeyX509Der = key.public_key().as_der().unwrap();
        Self {
            private: STANDARD.encode(private.as_ref()),
            public: STANDARD.encode(public.as_ref()),
            key,
        }
    }

    pub fn sign(&self, message: &str) -> String {
        let mut out = vec![0; self.key.public_modulus_len()];
        let chance = SystemRandom::new();
        let message = message.as_bytes();
        self.key
            .sign(&RSA_PKCS1_SHA256, &chance, message, &mut out)
            .unwrap();
        STANDARD.encode(out)
    }

    pub fn signed(&self, message: &str, signature: &str) -> bool {
        let signature = STANDARD.decode(signature).unwrap();
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, self.key.public_key().as_ref())
            .verify(message.as_bytes(), &signature)
            .is_ok()
    }
}

/// The shop, and the provider.
pub fn pairs() -> &'static (Pair, Pair) {
    static PAIRS: OnceLock<(Pair, Pair)> = OnceLock::new();
    PAIRS.get_or_init(|| (Pair::make(), Pair::make()))
}

pub fn now() -> Timestamp {
    "2026-12-22T10:00:00Z".parse().unwrap()
}

pub fn call() -> Call {
    Call {
        now: now(),
        random: "5K8264ILTKCH16CQ2502SI8ZNMTM67VS".to_owned(),
    }
}

pub fn order(amount: i64, currency: &str) -> Order {
    Order {
        number: "ORDER_1001".to_owned(),
        amount,
        currency: currency.to_owned(),
        title: "Two chairs & a table".to_owned(),
        until: None,
        notify: "https://shop.example/notify".to_owned(),
        back: "https://shop.example/back?order=1001&a=b".to_owned(),
    }
}

pub fn number(number: &str) -> Which {
    Which {
        number: number.to_owned(),
        id: String::new(),
    }
}

pub fn id(id: &str) -> Which {
    Which {
        number: String::new(),
        id: id.to_owned(),
    }
}

pub fn answer(status: u16, body: &str) -> Response<Vec<u8>> {
    let mut out = Response::new(body.as_bytes().to_vec());
    *out.status_mut() = status.try_into().unwrap();
    out
}

pub fn body(request: &Request<Vec<u8>>) -> String {
    String::from_utf8(request.body().clone()).unwrap()
}

pub fn head<'a>(request: &'a Request<Vec<u8>>, name: &str) -> &'a str {
    request.headers()[name].to_str().unwrap()
}

#[test]
fn one_serves_all_threads() {
    fn shared<T: Send + Sync>() {}
    #[cfg(feature = "stripe")]
    shared::<payments::Stripe>();
    #[cfg(feature = "wechat")]
    shared::<payments::WeChat>();
    #[cfg(feature = "alipay")]
    shared::<payments::Alipay>();
}
