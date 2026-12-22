//! All cases.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test may fail"
)]

#[cfg(feature = "alipay")]
mod alipay;
#[cfg(feature = "online")]
#[allow(dead_code, reason = "each provider needs only a part")]
mod both;
#[cfg(feature = "sepa")]
mod sepa;
#[cfg(feature = "stripe")]
mod stripe;
#[cfg(feature = "wechat")]
mod wechat;
