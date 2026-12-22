#![cfg_attr(
    all(feature = "stripe", feature = "wechat", feature = "alipay", feature = "sepa"),
    doc = include_str!("../README.md")
)]
#![cfg_attr(
    not(all(
        feature = "stripe",
        feature = "wechat",
        feature = "alipay",
        feature = "sepa"
    )),
    doc = "Collect, refund and pay out."
)]

#[cfg(feature = "alipay")]
mod alipay;
#[cfg(feature = "online")]
#[cfg_attr(
    not(all(feature = "stripe", feature = "wechat", feature = "alipay")),
    allow(dead_code, unused_imports, reason = "each provider needs only a part")
)]
mod crypto;
mod error;
#[cfg(feature = "online")]
#[cfg_attr(
    not(all(feature = "stripe", feature = "wechat", feature = "alipay")),
    allow(dead_code, unused_imports, reason = "each provider needs only a part")
)]
mod kinds;
#[cfg(any(feature = "online", feature = "sepa"))]
#[cfg_attr(
    not(all(feature = "stripe", feature = "wechat", feature = "alipay")),
    allow(dead_code, unused_imports, reason = "each provider needs only a part")
)]
mod money;
#[cfg(feature = "sepa")]
mod sepa;
#[cfg(feature = "stripe")]
mod stripe;
#[cfg(feature = "wechat")]
mod wechat;
#[cfg(feature = "online")]
#[cfg_attr(
    not(all(feature = "stripe", feature = "wechat", feature = "alipay")),
    allow(dead_code, unused_imports, reason = "each provider needs only a part")
)]
mod wire;

#[cfg(feature = "alipay")]
pub use alipay::{Alipay, AlipayContract, AlipayKeys};
pub use error::Error;
#[cfg(feature = "online")]
pub use kinds::{
    Agree, Agreement, Answer, Back, Call, Collect, Event, Every, Go, Kind, Order, Part, Pay,
    Payment, Payout, Provider, Refund, Row, Said, Sent, Start, State, Step, Way, What, Which, Why,
};
#[cfg(feature = "sepa")]
pub use sepa::{
    About, Account, Address, Batch, Debit, Reply, Scheme, Transfer, Turn, Verdict, debits, is_iban,
    replies, transfers,
};
#[cfg(feature = "stripe")]
pub use stripe::{Stripe, StripeKeys};
#[cfg(feature = "wechat")]
pub use wechat::{WeChat, WeChatKeys};
