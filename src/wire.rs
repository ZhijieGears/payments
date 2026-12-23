//! Requests put together and answers taken apart.

use http::{HeaderMap, HeaderValue, Method, Request, Response};
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone};
use serde_json::Value;

use crate::error::Error;
use crate::kinds::{Answer, Said, Why};
use crate::money;

/// What we call ourselves.
const AGENT: &str = concat!("payments/", env!("CARGO_PKG_VERSION"));

/// A request with headers whose values may come from a caller; what stands behind `authorization` is not shown by `Debug`.
pub(crate) fn request(
    method: Method,
    address: &str,
    headers: &[(&'static str, &str)],
    body: Vec<u8>,
) -> Result<Request<Vec<u8>>, Error> {
    let mut out = Request::builder()
        .method(method)
        .uri(address)
        .header("accept", "application/json")
        .header("user-agent", AGENT);
    for (name, value) in headers {
        let mut value = HeaderValue::from_str(value).map_err(|_| Error::BadField("number"))?;
        value.set_sensitive(*name == "authorization");
        out = out.header(*name, value);
    }
    out.body(body).map_err(|_| Error::BadField("number"))
}

/// Joined as a form is sent: `a=1&b=2`, everything but letters, digits and `-._~` as `%20`.
pub(crate) fn form<'a>(fields: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let mut out = String::new();
    for (name, value) in fields {
        if !out.is_empty() {
            out.push('&');
        }
        escape(name, &mut out);
        out.push('=');
        escape(value, &mut out);
    }
    out
}

pub(crate) fn escape(text: &str, out: &mut String) {
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let digit = |n: u8| char::from_digit(u32::from(n), 16).unwrap_or('0');
            out.push('%');
            out.push(digit(byte >> 4).to_ascii_uppercase());
            out.push(digit(byte & 15).to_ascii_uppercase());
        }
    }
}

/// The fields of a form that was sent to us.
#[cfg(feature = "alipay")]
pub(crate) fn unform(body: &[u8]) -> Option<Vec<(String, String)>> {
    let plain = |text: &[u8]| -> Option<String> {
        let mut out = Vec::with_capacity(text.len());
        let mut bytes = text.iter();
        while let Some(byte) = bytes.next() {
            match byte {
                b'+' => out.push(b' '),
                b'%' => {
                    let mut digit = || char::from(*bytes.next()?).to_digit(16);
                    out.push(u8::try_from(digit()? * 16 + digit()?).ok()?);
                }
                _ => out.push(*byte),
            }
        }
        String::from_utf8(out).ok()
    };
    body.split(|b| *b == b'&')
        .filter(|f| !f.is_empty())
        .map(|field| {
            let cut = field.iter().position(|b| *b == b'=').unwrap_or(field.len());
            let (name, value) = field.split_at_checked(cut)?;
            Some((plain(name)?, plain(value.get(1..).unwrap_or(&[]))?))
        })
        .collect()
}

pub(crate) fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
}

/// A text in a JSON value, by names with `/` between; empty if there is none. Numbers count, too.
pub(crate) fn text(value: &Value, path: &str) -> String {
    match find(value, path) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn whole(value: &Value, path: &str) -> Option<i64> {
    find(value, path)?.as_i64()
}

pub(crate) fn find<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('/')
        .try_fold(value, |value, name| value.get(name))
}

/// `2015-05-20T13:29:35+08:00`
#[cfg(feature = "wechat")]
pub(crate) fn time(value: &Value, path: &str) -> Option<Timestamp> {
    text(value, path).parse().ok()
}

/// The clock of China: no summer time since 1991.
#[cfg(any(feature = "wechat", feature = "alipay"))]
pub(crate) fn china() -> TimeZone {
    TimeZone::fixed(Offset::constant(8))
}

/// `2026-12-01 10:00:00` by the clock of China.
#[cfg(any(feature = "wechat", feature = "alipay"))]
pub(crate) fn chinese(text: &str) -> Option<Timestamp> {
    let time: DateTime = text.trim().parse().ok()?;
    Some(time.to_zoned_datetime(china()).ok()?.timestamp())
}

/// From when to when a day is, in seconds.
#[cfg(feature = "stripe")]
pub(crate) fn day(day: Date) -> Option<(i64, i64)> {
    let begin = day
        .to_zoned_datetime(TimeZone::UTC)
        .ok()?
        .timestamp()
        .as_second();
    Some((begin, begin + 86_400))
}

/// An answer that was not understood: nobody knows.
pub(crate) fn unclear<T>(answer: &Response<Vec<u8>>, code: &str, trace: &str) -> Answer<T> {
    Answer::Unknown(Said {
        code: code.to_owned(),
        text: format!("status {}", answer.status().as_u16()),
        trace: trace.to_owned(),
    })
}

/// What was refused, or not known, by what the status says.
pub(crate) fn failed<T>(status: u16, why: Why, said: Said) -> Answer<T> {
    if status == 429 || status == 202 || status == 408 || status >= 500 {
        Answer::Unknown(said)
    } else {
        Answer::Refused(why, said)
    }
}

/// Checks what every order has to have.
pub(crate) fn check(number: &str, amount: i64, currency: &str) -> Result<(), Error> {
    if !(1..=32).contains(&number.len()) || !crate::crypto::plain(number) {
        return Err(Error::BadField("number"));
    }
    if amount <= 0 {
        return Err(Error::BadField("amount"));
    }
    if !money::is_currency(currency) {
        return Err(Error::BadField("currency"));
    }
    Ok(())
}

/// An address customers are sent to, or that is called: with https and nothing in it that would end it.
pub(crate) fn address(text: &str, field: &'static str) -> Result<(), Error> {
    let fine = text.starts_with("https://") && text.bytes().all(|b| b.is_ascii_graphic());
    if fine {
        Ok(())
    } else {
        Err(Error::BadField(field))
    }
}
