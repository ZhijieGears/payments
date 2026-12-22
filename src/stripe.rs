//! Stripe: payment pages, payments by saved means, transfers to connected accounts.

use std::fmt;

use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign};
use http::{Method, Request, Response};
use jiff::Timestamp;
use jiff::civil::Date;
use serde_json::Value;

use crate::crypto::{hex, plain};
use crate::error::Error;
use crate::kinds::{
    Agree, Agreement, Answer, Back, Call, Collect, Event, Go, Kind, Order, Part, Pay, Payment,
    Payout, Provider, Refund, Row, Said, Sent, Start, State, Step, Then, Way, What, Which, Why,
};
use crate::wire::{
    address, check, day, escape, failed, find, form, header, request, text, unclear, whole,
};

const HOST: &str = "https://api.stripe.com";

/// What all requests are written for. Set the same one for the endpoint of the events.
const VERSION: &str = "2026-12-16.endive";

/// What the dashboard of Stripe shows.
#[derive(Clone, Default)]
pub struct StripeKeys {
    /// The secret key, `sk_...`, or better one with fewer rights, `rk_...`.
    pub secret: String,
    /// The secrets of the endpoint for events, `whsec_...`: two while it is being changed.
    pub events: Vec<String>,
}

/// Stripe. Make it once and keep it.
pub struct Stripe {
    secret: String,
    events: Vec<Key>,
}

impl fmt::Debug for Stripe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Stripe")
    }
}

/// Fields of a form, one after the other.
#[derive(Default)]
struct Form(Vec<(&'static str, String)>);

impl Form {
    fn add(&mut self, name: &'static str, value: impl Into<String>) -> &mut Self {
        let value = value.into();
        if !value.is_empty() {
            self.0.push((name, value));
        }
        self
    }

    fn write(&self) -> String {
        form(self.0.iter().map(|(name, value)| (*name, value.as_str())))
    }
}

impl Stripe {
    /// Reads the keys.
    pub fn new(keys: &StripeKeys) -> Result<Self, Error> {
        let known = keys.secret.starts_with("sk_") || keys.secret.starts_with("rk_");
        if !known || !plain(&keys.secret) {
            return Err(Error::BadKey("secret"));
        }
        if keys
            .events
            .iter()
            .any(|e| e.strip_prefix("whsec_").is_none_or(str::is_empty))
        {
            return Err(Error::BadKey("events"));
        }
        let events = keys.events.iter();
        Ok(Self {
            secret: format!("Bearer {}", keys.secret),
            events: events
                .map(|e| Key::new(HMAC_SHA256, e.as_bytes()))
                .collect(),
        })
    }

    fn ask(&self, path: &str) -> Result<Request<Vec<u8>>, Error> {
        let headers = [
            ("authorization", self.secret.as_str()),
            ("stripe-version", VERSION),
        ];
        request(Method::GET, &format!("{HOST}{path}"), &headers, Vec::new())
    }

    /// The same key means the same request: it is done only once.
    fn send(&self, path: &str, fields: &Form, key: &str) -> Result<Request<Vec<u8>>, Error> {
        let headers = [
            ("authorization", self.secret.as_str()),
            ("stripe-version", VERSION),
            ("content-type", "application/x-www-form-urlencoded"),
            ("idempotency-key", key),
        ];
        let body = fields.write().into_bytes();
        request(Method::POST, &format!("{HOST}{path}"), &headers, body)
    }
}

fn read(answer: &Response<Vec<u8>>) -> Answer<Value> {
    let trace = header(answer.headers(), "request-id");
    let status = answer.status().as_u16();
    let Ok(value) = serde_json::from_slice::<Value>(answer.body()) else {
        return unclear(answer, "damaged", trace);
    };
    if status == 200 {
        return Answer::Done(value);
    }
    let kind = text(&value, "error/type");
    let code = text(&value, "error/code");
    let declined = text(&value, "error/decline_code");
    let why = match (kind.as_str(), code.as_str()) {
        ("", _) => return unclear(answer, "damaged", trace),
        ("card_error", _) => Why::Declined,
        ("idempotency_error", _) => Why::Used,
        (_, "resource_missing") => Why::NotFound,
        (_, "balance_insufficient" | "insufficient_funds") => Why::Funds,
        _ if status == 401 || status == 403 => Why::Rights,
        _ => Why::Wrong,
    };
    let names = [declined, code, kind];
    let said = Said {
        code: names
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or_default(),
        text: text(&value, "error/message"),
        trace: trace.to_owned(),
    };
    // The first one with this key is still being done.
    if status == 409 {
        return Answer::Unknown(said);
    }
    failed(status, why, said)
}

fn told<T>(answer: &Response<Vec<u8>>, of: impl FnOnce(&Value) -> Option<T>) -> Answer<T> {
    match read(answer) {
        Answer::Done(value) => match of(&value) {
            Some(out) => Answer::Done(out),
            None => unclear(answer, "damaged", header(answer.headers(), "request-id")),
        },
        Answer::Refused(why, said) => Answer::Refused(why, said),
        Answer::Unknown(said) => Answer::Unknown(said),
    }
}

/// How many of our units theirs has, and how many of theirs one of ours, where they differ from ISO 4217.
fn rate(currency: &str) -> (i64, i64) {
    match currency {
        // They count hundredths nobody has.
        "ISK" | "UGX" => (100, 1),
        // They count whole ones.
        "MGA" => (1, 100),
        _ => (1, 1),
    }
}

fn to_theirs(amount: i64, currency: &str) -> Result<String, Error> {
    let (more, less) = rate(currency);
    // Of three digits the last one has to be nought.
    let step = if crate::money::decimals(currency) == 3 {
        10
    } else {
        less
    };
    if amount % step != 0 {
        return Err(Error::BadField("amount"));
    }
    let theirs = amount.checked_mul(more).ok_or(Error::BadField("amount"))?;
    Ok((theirs / less).to_string())
}

/// A fee may have parts of our unit where they count finer: rounded.
fn near(amount: i64, currency: &str) -> Option<i64> {
    let (more, less) = rate(currency);
    let half = if amount < 0 { -more / 2 } else { more / 2 };
    Some(amount.checked_mul(less)?.checked_add(half)? / more)
}

fn to_ours(amount: i64, currency: &str) -> Option<i64> {
    let (more, less) = rate(currency);
    Some(amount.checked_mul(less)? / more)
}

fn unit(value: &Value) -> String {
    text(value, "currency").to_ascii_uppercase()
}

fn amount(value: &Value, path: &str) -> Option<i64> {
    to_ours(whole(value, path)?, &unit(value))
}

fn second(value: &Value, path: &str) -> Option<Timestamp> {
    Timestamp::from_second(whole(value, path)?).ok()
}

/// The number of something that may be there itself.
fn id(value: &Value, path: &str) -> String {
    match find(value, path) {
        Some(Value::Object(_)) => text(value, &format!("{path}/id")),
        _ => text(value, path),
    }
}

fn payment(value: &Value) -> Option<Payment> {
    match text(value, "object").as_str() {
        "payment_intent" => intent(value),
        "checkout.session" => session(value),
        _ => None,
    }
}

/// Those of a list that bear this number of ours.
fn listed<'a>(value: &'a Value, number: &str) -> Option<Vec<&'a Value>> {
    let all = find(value, "data")?.as_array()?;
    let ours = |one: &&Value| text(one, "metadata/number") == number;
    Some(all.iter().filter(ours).collect())
}

fn none<T>() -> Answer<T> {
    Answer::Refused(Why::NotFound, Said::default())
}

fn is_list(value: &Value) -> bool {
    matches!(text(value, "object").as_str(), "list" | "search_result")
}

fn intent(value: &Value) -> Option<Payment> {
    let state = match text(value, "status").as_str() {
        "succeeded" => State::Paid,
        "processing" | "requires_action" | "requires_capture" => State::Moving,
        "requires_payment_method" | "requires_confirmation" => State::Open,
        "canceled" => State::Closed,
        _ => return None,
    };
    let last = find(value, "last_payment_error").filter(|e| e.is_object());
    let currency = unit(value);
    let refunded = whole(value, "latest_charge/amount_refunded");
    Some(Payment {
        number: text(value, "metadata/number"),
        id: text(value, "id"),
        state,
        amount: amount(value, "amount"),
        refunded: match state {
            State::Paid => refunded.and_then(|r| to_ours(r, &currency)),
            _ => Some(0),
        },
        currency,
        payer: id(value, "customer"),
        at: if state == State::Paid {
            second(value, "latest_charge/created")
        } else {
            None
        },
        failure: last.filter(|_| state != State::Paid).map(|last| {
            let codes = [text(last, "decline_code"), text(last, "code")];
            Said {
                code: codes
                    .into_iter()
                    .find(|c| !c.is_empty())
                    .unwrap_or_default(),
                text: text(last, "message"),
                trace: String::new(),
            }
        }),
    })
}

fn session(value: &Value) -> Option<Payment> {
    if text(value, "mode") != "payment" {
        return None;
    }
    let inner = find(value, "payment_intent")
        .filter(|i| i.is_object())
        .and_then(intent);
    let paid = text(value, "payment_status") != "unpaid";
    let state = match text(value, "status").as_str() {
        "open" => State::Open,
        "expired" => State::Closed,
        "complete" if paid => State::Paid,
        // The bank said no after all, and this page cannot be used again.
        "complete" if inner.as_ref().is_some_and(|i| i.state == State::Open) => State::Closed,
        "complete" => State::Moving,
        _ => return None,
    };
    let intent = id(value, "payment_intent");
    let inner = inner.as_ref();
    Some(Payment {
        number: text(value, "client_reference_id"),
        id: if intent.is_empty() {
            text(value, "id")
        } else {
            intent
        },
        state,
        amount: amount(value, "amount_total"),
        currency: unit(value),
        refunded: match (state, inner) {
            (State::Paid, inner) => inner.and_then(|i| i.refunded),
            _ => Some(0),
        },
        payer: id(value, "customer"),
        at: inner.and_then(|i| i.at),
        failure: inner.and_then(|i| i.failure.clone()),
    })
}

fn refund(value: &Value) -> Option<Refund> {
    if text(value, "object") != "refund" {
        return None;
    }
    let state = match text(value, "status").as_str() {
        "succeeded" => Sent::Done,
        "pending" => Sent::Moving,
        "requires_action" => Sent::Waiting,
        "failed" | "canceled" => Sent::Failed,
        _ => return None,
    };
    Some(Refund {
        number: text(value, "metadata/number"),
        id: text(value, "id"),
        payment: Which {
            number: String::new(),
            id: id(value, "payment_intent"),
        },
        state,
        amount: amount(value, "amount"),
        currency: unit(value),
        at: if state == Sent::Done {
            second(value, "created")
        } else {
            None
        },
        failure: (state == Sent::Failed).then(|| Said {
            code: text(value, "failure_reason"),
            ..Said::default()
        }),
    })
}

fn payout(value: &Value) -> Option<Payout> {
    if text(value, "object") != "transfer" {
        return None;
    }
    let back = find(value, "reversed").and_then(Value::as_bool)?;
    Some(Payout {
        number: text(value, "metadata/number"),
        id: text(value, "id"),
        state: if back { Sent::Failed } else { Sent::Done },
        amount: amount(value, "amount"),
        currency: unit(value),
        at: second(value, "created"),
        failure: back.then(|| Said {
            code: "reversed".to_owned(),
            ..Said::default()
        }),
        hand: String::new(),
    })
}

/// Of an agreement we need who and with what: `cus_.../pm_...`.
fn agreement(value: &Value) -> Option<Agreement> {
    if text(value, "object") == "payment_method" {
        let customer = id(value, "customer");
        let means = text(value, "id");
        return Some(Agreement {
            number: text(value, "metadata/number"),
            valid: !customer.is_empty(),
            id: if customer.is_empty() {
                means
            } else {
                format!("{customer}/{means}")
            },
            at: None,
        });
    }
    if text(value, "mode") != "setup" {
        return None;
    }
    let customer = id(value, "customer");
    let means = id(value, "setup_intent/payment_method");
    let valid = text(value, "setup_intent/status") == "succeeded"
        && !customer.is_empty()
        && !means.is_empty();
    Some(Agreement {
        number: text(value, "client_reference_id"),
        id: if valid {
            format!("{customer}/{means}")
        } else {
            text(value, "id")
        },
        valid,
        at: None,
    })
}

fn start(value: &Value, way: &Way) -> Option<Start> {
    let id = text(value, "id");
    let go = if text(value, "object") == "payment_intent" {
        let secret = text(value, "client_secret");
        (!secret.is_empty()).then_some(Go::Hand(secret))
    } else {
        let url = text(value, "url");
        let go = if matches!(way, Way::Scan) {
            Go::Show
        } else {
            Go::Open
        };
        (!url.is_empty()).then(|| go(url))
    };
    Some(Start { id, go: go? })
}

/// What a number from outside has to look like to stand in an address.
fn known(id: &str, field: &'static str) -> Result<(), Error> {
    if id.is_empty() || !plain(id) {
        return Err(Error::BadField(field));
    }
    Ok(())
}

impl Provider for Stripe {
    fn collect(&self, order: &Order, way: &Way, call: &Call) -> Result<Collect, Error> {
        check(&order.number, order.amount, &order.currency)?;
        let amount = to_theirs(order.amount, &order.currency)?;
        let currency = order.currency.to_ascii_lowercase();
        let title = order.title.trim();
        if title.is_empty() {
            return Err(Error::BadField("title"));
        }
        let mut fields = Form::default();
        let path = match way {
            Way::App => {
                fields
                    .add("amount", amount)
                    .add("currency", currency)
                    .add("automatic_payment_methods[enabled]", "true")
                    .add("description", title)
                    .add("metadata[number]", order.number.as_str());
                "/v1/payment_intents"
            }
            Way::Web | Way::Phone { .. } | Way::Scan => {
                address(&order.back, "back")?;
                if let Some(until) = order.until {
                    let left = until.as_second() - call.now.as_second();
                    if !(1_800..=86_400).contains(&left) {
                        return Err(Error::BadField("until"));
                    }
                    fields.add("expires_at", until.as_second().to_string());
                }
                fields
                    .add("mode", "payment")
                    .add("line_items[0][quantity]", "1")
                    .add("line_items[0][price_data][currency]", currency)
                    .add("line_items[0][price_data][unit_amount]", amount)
                    .add("line_items[0][price_data][product_data][name]", title)
                    .add("client_reference_id", order.number.as_str())
                    .add("payment_intent_data[description]", title)
                    .add(
                        "payment_intent_data[metadata][number]",
                        order.number.as_str(),
                    )
                    .add("success_url", order.back.as_str())
                    .add("cancel_url", order.back.as_str());
                "/v1/checkout/sessions"
            }
            Way::Shown { .. } => return Err(Error::NotOffered("shown")),
            Way::Inside { .. } => return Err(Error::NotOffered("inside")),
        };
        self.send(path, &fields, &format!("collect-{}", order.number))
            .map(Collect::Send)
    }

    fn collected(
        &self,
        _: &Order,
        way: &Way,
        answer: &Response<Vec<u8>>,
        _: &Call,
    ) -> Answer<Start> {
        told(answer, |value| start(value, way))
    }

    fn find(&self, payment: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        let id = &payment.id;
        if id.is_empty() {
            known(&payment.number, "payment")?;
            let mut query = String::new();
            escape(
                &format!("metadata['number']:'{}'", payment.number),
                &mut query,
            );
            return self.ask(&format!(
                "/v1/payment_intents/search?query={query}&limit=100&expand[]=data.latest_charge"
            ));
        }
        known(id, "payment")?;
        self.ask(&if id.starts_with("cs_") {
            format!("/v1/checkout/sessions/{id}?expand[]=payment_intent.latest_charge")
        } else {
            format!("/v1/payment_intents/{id}?expand[]=latest_charge")
        })
    }

    fn found(&self, answer: &Response<Vec<u8>>) -> Answer<Payment> {
        let value = match read(answer) {
            Answer::Done(value) if is_list(&value) => value,
            _ => return told(answer, payment),
        };
        let all = find(&value, "data").and_then(Value::as_array);
        let all = all.and_then(|all| all.iter().map(payment).collect::<Option<Vec<_>>>());
        let trace = header(answer.headers(), "request-id");
        // Several pages may have been made for one order: what counts is whether one was paid.
        let order = [State::Paid, State::Moving, State::Open, State::Closed];
        match all {
            None => unclear(answer, "damaged", trace),
            Some(all) => all
                .into_iter()
                .min_by_key(|one| order.iter().position(|state| *state == one.state))
                .map_or_else(none, Answer::Done),
        }
    }

    fn close(&self, payment: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        known(&payment.id, "payment")?;
        let id = &payment.id;
        let path = if id.starts_with("cs_") {
            format!("/v1/checkout/sessions/{id}/expire")
        } else {
            format!("/v1/payment_intents/{id}/cancel")
        };
        self.send(&path, &Form::default(), &format!("close-{id}"))
    }

    fn closed(&self, answer: &Response<Vec<u8>>) -> Answer<()> {
        told(answer, |value| {
            let state = payment(value)?.state;
            (state == State::Closed).then_some(())
        })
    }

    fn refund(&self, back: &Back, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        check(&back.number, back.amount, &back.currency)?;
        known(&back.payment.id, "payment")?;
        if back.amount > back.paid {
            return Err(Error::BadField("amount"));
        }
        // The page is not the payment.
        if back.payment.id.starts_with("cs_") {
            return Err(Error::BadField("payment"));
        }
        let mut fields = Form::default();
        fields
            .add("payment_intent", back.payment.id.as_str())
            .add("amount", to_theirs(back.amount, &back.currency)?)
            .add("metadata[number]", back.number.as_str())
            .add(
                "metadata[reason]",
                back.reason.chars().take(500).collect::<String>(),
            );
        self.send("/v1/refunds", &fields, &format!("refund-{}", back.number))
    }

    fn find_refund(
        &self,
        payment: &Which,
        refund: &Which,
        _: &Call,
    ) -> Result<Request<Vec<u8>>, Error> {
        if refund.id.is_empty() {
            known(&refund.number, "refund")?;
            known(&payment.id, "payment")?;
            let payment = &payment.id;
            return self.ask(&format!("/v1/refunds?payment_intent={payment}&limit=100"));
        }
        known(&refund.id, "refund")?;
        self.ask(&format!("/v1/refunds/{}", refund.id))
    }

    fn refunded(&self, number: &str, answer: &Response<Vec<u8>>) -> Answer<Refund> {
        let value = match read(answer) {
            Answer::Done(value) => value,
            Answer::Refused(why, said) => return Answer::Refused(why, said),
            Answer::Unknown(said) => return Answer::Unknown(said),
        };
        let trace = header(answer.headers(), "request-id");
        let more = find(&value, "has_more").and_then(Value::as_bool) == Some(true);
        let one = if is_list(&value) {
            match listed(&value, number) {
                Some(found) if found.is_empty() && !more => return none(),
                Some(found) => found.first().copied(),
                None => None,
            }
        } else {
            Some(&value)
        };
        match one.and_then(refund) {
            Some(one) if one.number.is_empty() || one.number == number => Answer::Done(one),
            _ => unclear(answer, "damaged", trace),
        }
    }

    fn pay_out(&self, pay: &Pay, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        check(&pay.number, pay.amount, &pay.currency)?;
        known(&pay.to, "to")?;
        let mut fields = Form::default();
        fields
            .add("amount", to_theirs(pay.amount, &pay.currency)?)
            .add("currency", pay.currency.to_ascii_lowercase())
            .add("destination", pay.to.as_str())
            // By this it can be found again.
            .add("transfer_group", pay.number.as_str())
            .add("description", pay.title.as_str())
            .add("metadata[number]", pay.number.as_str());
        self.send("/v1/transfers", &fields, &format!("payout-{}", pay.number))
    }

    fn find_payout(&self, payout: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        if payout.id.is_empty() {
            known(&payout.number, "payout")?;
            let number = &payout.number;
            return self.ask(&format!("/v1/transfers?transfer_group={number}&limit=1"));
        }
        known(&payout.id, "payout")?;
        self.ask(&format!("/v1/transfers/{}", payout.id))
    }

    fn paid_out(&self, answer: &Response<Vec<u8>>) -> Answer<Payout> {
        let value = match read(answer) {
            Answer::Done(value) if is_list(&value) => value,
            _ => return told(answer, payout),
        };
        let all = find(&value, "data").and_then(Value::as_array);
        let trace = header(answer.headers(), "request-id");
        match all.map(|all| all.first().map(payout)) {
            Some(None) => none(),
            Some(Some(Some(one))) => Answer::Done(one),
            _ => unclear(answer, "damaged", trace),
        }
    }

    fn agree(&self, agree: &Agree, _: &Way, _: &Call) -> Result<Collect, Error> {
        check(&agree.number, agree.most, &agree.currency)?;
        address(&agree.back, "back")?;
        let title = agree.title.trim();
        if title.is_empty() {
            return Err(Error::BadField("title"));
        }
        let mut fields = Form::default();
        fields
            .add("mode", "setup")
            .add("currency", agree.currency.to_ascii_lowercase())
            .add("customer_creation", "always")
            .add("client_reference_id", agree.number.as_str())
            .add("setup_intent_data[description]", title)
            .add("setup_intent_data[metadata][number]", agree.number.as_str())
            .add(
                "custom_text[submit][message]",
                title.chars().take(1_200).collect::<String>(),
            )
            .add("success_url", agree.back.as_str())
            .add("cancel_url", agree.back.as_str());
        let key = format!("agree-{}", agree.number);
        self.send("/v1/checkout/sessions", &fields, &key)
            .map(Collect::Send)
    }

    fn agreed(&self, answer: &Response<Vec<u8>>) -> Answer<Start> {
        told(answer, |value| start(value, &Way::Web))
    }

    fn find_agreement(&self, agreement: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        if agreement.id.starts_with("cs_") {
            known(&agreement.id, "agreement")?;
            return self.ask(&format!(
                "/v1/checkout/sessions/{}?expand[]=setup_intent",
                agreement.id
            ));
        }
        let (_, means) = pair(&agreement.id)?;
        self.ask(&format!("/v1/payment_methods/{means}"))
    }

    fn end_agreement(&self, agreement: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        let (_, means) = pair(&agreement.id)?;
        self.send(
            &format!("/v1/payment_methods/{means}/detach"),
            &Form::default(),
            &format!("end-{means}"),
        )
    }

    fn agreement(&self, answer: &Response<Vec<u8>>) -> Answer<Agreement> {
        told(answer, agreement)
    }

    fn charge(&self, order: &Order, agreement: &str, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        check(&order.number, order.amount, &order.currency)?;
        let (customer, means) = pair(agreement)?;
        let mut fields = Form::default();
        fields
            .add("amount", to_theirs(order.amount, &order.currency)?)
            .add("currency", order.currency.to_ascii_lowercase())
            .add("customer", customer)
            .add("payment_method", means)
            .add("off_session", "true")
            .add("confirm", "true")
            .add("description", order.title.trim())
            .add("metadata[number]", order.number.as_str())
            .add("expand[]", "latest_charge");
        let key = format!("charge-{}", order.number);
        self.send("/v1/payment_intents", &fields, &key)
    }

    /// The day is that of Greenwich.
    fn bill(&self, date: Date, _: &Call) -> Result<Step, Error> {
        let (from, to) = day(date).ok_or(Error::BadField("day"))?;
        let path = format!(
            "/v1/balance_transactions?created[gte]={from}&created[lt]={to}&limit=100&expand[]=data.source"
        );
        Ok(Step {
            request: self.ask(&path)?,
            then: Then::Page(path),
        })
    }

    fn billed(
        &self,
        step: &Step,
        answer: &Response<Vec<u8>>,
        most: usize,
        _: &Call,
    ) -> Answer<Part> {
        let trace = header(answer.headers(), "request-id");
        if answer.body().len() > most {
            return unclear(answer, "too_large", trace);
        }
        let Then::Page(path) = &step.then else {
            return unclear(answer, "damaged", trace);
        };
        told(answer, |value| {
            let lines = find(value, "data")?.as_array()?;
            let rows: Vec<Row> = lines.iter().map(row).collect::<Option<_>>()?;
            let more = find(value, "has_more")?.as_bool()?;
            let next = if more {
                let last = text(lines.last()?, "id");
                known(&last, "id").ok()?;
                Some(Step {
                    request: self.ask(&format!("{path}&starting_after={last}")).ok()?,
                    then: Then::Page(path.clone()),
                })
            } else {
                None
            };
            Some(Part { rows, next })
        })
    }

    fn event(&self, sent: &Request<Vec<u8>>, now: Timestamp) -> Result<Event, Error> {
        let (mut at, mut signatures) = ("", Vec::new());
        for part in header(sent.headers(), "stripe-signature").split(',') {
            match part.trim().split_once('=') {
                Some(("t", value)) => at = value,
                Some(("v1", value)) => signatures.push(value),
                _ => {}
            }
        }
        let mut message = format!("{at}.").into_bytes();
        message.extend_from_slice(sent.body());
        let fine = self.events.iter().any(|key| {
            let ours = hex(sign(key, &message).as_ref());
            // Takes as long whether the first or the last letter differs.
            signatures.iter().any(|s| {
                aws_lc_rs::constant_time::verify_slices_are_equal(s.as_bytes(), ours.as_bytes())
                    .is_ok()
            })
        });
        if !fine {
            return Err(Error::BadSignature);
        }
        let at: i64 = at.parse().map_err(|_| Error::Damaged)?;
        if now.as_second().abs_diff(at) > 300 {
            return Err(Error::Stale);
        }
        let value: Value = serde_json::from_slice(sent.body()).map_err(|_| Error::Damaged)?;
        let kind = text(&value, "type");
        let thing = find(&value, "data/object").ok_or(Error::Damaged)?;
        let read = match kind.as_str() {
            "payment_intent.succeeded"
            | "payment_intent.processing"
            | "payment_intent.payment_failed"
            | "payment_intent.canceled" => payment(thing).map(What::Payment),
            _ if kind.starts_with("checkout.session.") => match text(thing, "mode").as_str() {
                "payment" => payment(thing).map(|mut one| {
                    // The bank said no, and this page cannot be used again.
                    if kind == "checkout.session.async_payment_failed" {
                        one.state = State::Closed;
                        one.failure = Some(Said {
                            code: "async_payment_failed".to_owned(),
                            ..Said::default()
                        });
                    }
                    What::Payment(one)
                }),
                "setup" => agreement(thing).map(What::Agreement),
                _ => Some(What::Other(kind.clone())),
            },
            "refund.created" | "refund.updated" | "refund.failed" => {
                refund(thing).map(What::Refund)
            }
            "transfer.created" | "transfer.updated" | "transfer.reversed" => {
                payout(thing).map(What::Payout)
            }
            "charge.dispute.created" => dispute(thing),
            _ => Some(What::Other(kind.clone())),
        };
        Ok(Event {
            id: text(&value, "id"),
            at: second(&value, "created"),
            what: read.ok_or(Error::Damaged)?,
        })
    }

    fn heard(&self, stored: bool) -> Response<Vec<u8>> {
        let mut out = Response::new(Vec::new());
        if !stored {
            *out.status_mut() = http::StatusCode::INTERNAL_SERVER_ERROR;
        }
        out
    }
}

fn pair(id: &str) -> Result<(&str, &str), Error> {
    let (customer, means) = id.split_once('/').ok_or(Error::BadField("agreement"))?;
    known(customer, "agreement")?;
    known(means, "agreement")?;
    Ok((customer, means))
}

fn dispute(value: &Value) -> Option<What> {
    Some(What::Dispute {
        payment: Which {
            number: String::new(),
            id: id(value, "payment_intent"),
        },
        amount: amount(value, "amount")?,
        currency: unit(value),
        until: second(value, "evidence_details/due_by"),
        reason: text(value, "reason"),
    })
}

fn row(value: &Value) -> Option<Row> {
    let kind = match text(value, "type").as_str() {
        "charge" | "payment" => Kind::Payment,
        "refund" | "payment_refund" => Kind::Refund,
        _ => Kind::Other,
    };
    let number = text(value, "source/metadata/number");
    let intent = text(value, "source/payment_intent");
    let source = id(value, "source");
    let payment = Which {
        number: if kind == Kind::Refund {
            String::new()
        } else {
            number.clone()
        },
        id: if intent.is_empty() {
            source.clone()
        } else {
            intent.clone()
        },
    };
    Some(Row {
        kind,
        number,
        id: if kind == Kind::Payment {
            payment.id.clone()
        } else if source.is_empty() {
            text(value, "id")
        } else {
            source
        },
        payment,
        amount: amount(value, "amount")?,
        fee: near(whole(value, "fee")?, &unit(value))?,
        currency: unit(value),
        at: second(value, "created")?,
        title: text(value, "description"),
    })
}
