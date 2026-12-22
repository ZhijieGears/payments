//! WeChat Pay, interface 3, for merchants in mainland China who have their own number.

use std::fmt;

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use aws_lc_rs::rsa::KeyPair;
use http::{Method, Request, Response};
use jiff::Timestamp;
use jiff::civil::Date;
use serde_json::{Value, json};

use crate::crypto::{PublicKey, from_64, hex, plain, private_key, sign};
use crate::error::Error;
use crate::kinds::{
    Agree, Agreement, Answer, Back, Call, Collect, Event, Go, Kind, Order, Part, Pay, Payment,
    Payout, Provider, Refund, Row, Said, Sent, Start, State, Step, Then, Way, What, Which, Why,
};
use crate::money::units;
use crate::wire::{
    address, check, china, chinese, escape, failed, header, request, text, time, unclear, whole,
};

const HOST: &str = "https://api.mch.weixin.qq.com";

/// What the merchant platform of WeChat Pay shows, under account and interface security.
#[derive(Clone, Default)]
pub struct WeChatKeys {
    /// The number of the merchant: `mchid`.
    pub merchant: String,
    /// The number of the app, account or small program that is bound to it: `appid`.
    pub app: String,
    /// The private key of the merchant: `apiclient_key.pem`.
    pub key: String,
    /// The number of the certificate that belongs to it.
    pub serial: String,
    /// The key of interface 3: 32 letters.
    pub secret: String,
    /// The public keys of WeChat Pay, each with its number (`PUB_KEY_ID_...`), or its certificates with theirs. The first one seals names.
    pub theirs: Vec<(String, String)>,
}

/// WeChat Pay. Make it once and keep it: reading the keys takes longer than using them.
pub struct WeChat {
    merchant: String,
    app: String,
    key: KeyPair,
    serial: String,
    secret: LessSafeKey,
    theirs: Vec<(String, PublicKey)>,
}

impl fmt::Debug for WeChat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WeChat({})", self.merchant)
    }
}

impl WeChat {
    /// Reads the keys.
    pub fn new(keys: &WeChatKeys) -> Result<Self, Error> {
        for (text, field) in [
            (&keys.merchant, "merchant"),
            (&keys.app, "app"),
            (&keys.serial, "serial"),
        ] {
            if text.is_empty() || !plain(text) {
                return Err(Error::BadKey(field));
            }
        }
        let secret = UnboundKey::new(&AES_256_GCM, keys.secret.as_bytes());
        let mut theirs = Vec::new();
        for (number, key) in &keys.theirs {
            let key = PublicKey::read(key).ok_or(Error::BadKey("theirs"))?;
            theirs.push((number.clone(), key));
        }
        if theirs.is_empty() {
            return Err(Error::BadKey("theirs"));
        }
        Ok(Self {
            merchant: keys.merchant.clone(),
            app: keys.app.clone(),
            key: private_key(&keys.key).ok_or(Error::BadKey("key"))?,
            serial: keys.serial.clone(),
            secret: LessSafeKey::new(secret.map_err(|_| Error::BadKey("secret"))?),
            theirs,
        })
    }

    /// A signed request; `path` with everything behind the host.
    fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        sealed: Option<&str>,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error> {
        if !(16..=32).contains(&call.random.len()) || !plain(&call.random) {
            return Err(Error::BadField("random"));
        }
        let body = body.map(Value::to_string).unwrap_or_default();
        let (now, random) = (call.now.as_second(), &call.random);
        let message = format!("{method}\n{path}\n{now}\n{random}\n{body}\n");
        let signature = sign(&self.key, message.as_bytes()).ok_or(Error::BadKey("key"))?;
        let who = format!(
            "WECHATPAY2-SHA256-RSA2048 mchid=\"{}\",nonce_str=\"{random}\",signature=\"{signature}\",timestamp=\"{now}\",serial_no=\"{}\"",
            self.merchant, self.serial
        );
        let mut headers = vec![("authorization", who.as_str())];
        if !body.is_empty() {
            headers.push(("content-type", "application/json"));
        }
        if let Some(number) = sealed {
            headers.push(("wechatpay-serial", number));
        }
        request(
            method,
            &format!("{HOST}{path}"),
            &headers,
            body.into_bytes(),
        )
    }

    /// Whether WeChat Pay has signed this body, by the headers that came with it.
    fn signed(&self, headers: &http::HeaderMap, body: &[u8]) -> bool {
        let number = header(headers, "wechatpay-serial");
        let Some((_, key)) = self.theirs.iter().find(|(n, _)| n == number) else {
            return false;
        };
        let mut message = Vec::with_capacity(body.len() + 64);
        for part in ["wechatpay-timestamp", "wechatpay-nonce"] {
            message.extend_from_slice(header(headers, part).as_bytes());
            message.push(b'\n');
        }
        message.extend_from_slice(body);
        message.push(b'\n');
        key.signed(&message, header(headers, "wechatpay-signature"))
    }

    /// The answer, if it was done and is signed.
    fn read(&self, answer: &Response<Vec<u8>>) -> Answer<Value> {
        let trace = header(answer.headers(), "request-id");
        let status = answer.status().as_u16();
        if status == 204 || (status == 200 && answer.body().is_empty()) {
            return if self.signed(answer.headers(), answer.body()) {
                Answer::Done(Value::Null)
            } else {
                unclear(answer, "bad_signature", trace)
            };
        }
        let value: Option<Value> = serde_json::from_slice(answer.body()).ok();
        if status == 200 {
            return match value {
                _ if !self.signed(answer.headers(), answer.body()) => {
                    unclear(answer, "bad_signature", trace)
                }
                Some(value) => Answer::Done(value),
                None => unclear(answer, "damaged", trace),
            };
        }
        // What was refused is not always signed.
        let Some(value) = value.filter(|v| v.get("code").is_some()) else {
            return unclear(answer, "damaged", trace);
        };
        let said = Said {
            code: text(&value, "code"),
            text: text(&value, "message"),
            trace: trace.to_owned(),
        };
        let why = match said.code.as_str() {
            "ORDER_NOT_EXIST" | "RESOURCE_NOT_EXISTS" | "NOT_FOUND" => Why::NotFound,
            "OUT_TRADE_NO_USED" | "ALREADY_EXISTS" | "ORDER_CLOSED" | "ORDERPAID" => Why::Used,
            "NOT_ENOUGH" | "NOTENOUGH" => Why::Funds,
            "USER_ACCOUNT_ABNORMAL" => Why::Declined,
            "SIGN_ERROR" | "NO_AUTH" | "NOAUTH" | "APPID_MCHID_NOT_MATCH" | "MCH_NOT_EXISTS" => {
                Why::Rights
            }
            "SYSTEM_ERROR" | "SYSTEMERROR" => return Answer::Unknown(said),
            _ if status == 401 => Why::Rights,
            _ => Why::Wrong,
        };
        failed(status, why, said)
    }

    /// What `resource` in a message holds.
    fn open(&self, message: &Value) -> Option<Value> {
        let resource = message.get("resource")?;
        let part = |name| text(resource, name);
        if part("algorithm") != "AEAD_AES_256_GCM" {
            return None;
        }
        let mut sealed = from_64(&part("ciphertext"))?;
        let nonce = Nonce::try_assume_unique_for_key(part("nonce").as_bytes()).ok()?;
        let more = part("associated_data");
        let open = self
            .secret
            .open_in_place(nonce, Aad::from(more.as_bytes()), &mut sealed)
            .ok()?;
        serde_json::from_slice(open).ok()
    }

    /// What the program at the customer needs to open WeChat.
    fn hand(&self, prepaid: &str, app: bool, call: &Call) -> Option<String> {
        let (now, random) = (call.now.as_second().to_string(), &call.random);
        let package = if app {
            prepaid.to_owned()
        } else {
            format!("prepay_id={prepaid}")
        };
        let message = format!("{}\n{now}\n{random}\n{package}\n", self.app);
        let signature = sign(&self.key, message.as_bytes())?;
        let out = if app {
            json!({"appId": self.app, "partnerId": self.merchant, "prepayId": prepaid,
                "packageValue": "Sign=WXPay", "nonceStr": random, "timeStamp": now, "sign": signature})
        } else {
            json!({"appId": self.app, "timeStamp": now, "nonceStr": random,
                "package": package, "signType": "RSA", "paySign": signature})
        };
        Some(out.to_string())
    }
}

fn yuan(currency: &str) -> Result<(), Error> {
    if currency == "CNY" {
        Ok(())
    } else {
        Err(Error::BadField("currency"))
    }
}

/// No longer than they take it.
fn cut(text: &str, letters: usize) -> String {
    text.chars().take(letters).collect()
}

fn payment(value: &Value) -> Option<Payment> {
    let code = text(value, "trade_state");
    let state = match code.as_str() {
        "SUCCESS" | "REFUND" => State::Paid,
        "NOTPAY" => State::Open,
        "USERPAYING" | "ACCEPT" => State::Moving,
        "CLOSED" | "REVOKED" | "PAYERROR" => State::Closed,
        _ => return None,
    };
    Some(Payment {
        number: text(value, "out_trade_no"),
        id: text(value, "transaction_id"),
        state,
        amount: whole(value, "amount/total"),
        currency: text(value, "amount/currency"),
        // How much of it was paid back is not said here.
        refunded: (code != "REFUND").then_some(0),
        payer: text(value, "payer/openid"),
        at: time(value, "success_time"),
        failure: (code == "PAYERROR").then(|| Said {
            text: text(value, "trade_state_desc"),
            code,
            trace: String::new(),
        }),
    })
}

fn refund(value: &Value) -> Option<Refund> {
    // Asked for it is called otherwise than sent.
    let code = [text(value, "status"), text(value, "refund_status")].concat();
    let state = match code.as_str() {
        "SUCCESS" => Sent::Done,
        "PROCESSING" => Sent::Moving,
        "CLOSED" => Sent::Failed,
        // The card does not take it: we have to do it by hand, on their pages.
        "ABNORMAL" => Sent::Waiting,
        _ => return None,
    };
    Some(Refund {
        number: text(value, "out_refund_no"),
        id: text(value, "refund_id"),
        payment: Which {
            number: text(value, "out_trade_no"),
            id: text(value, "transaction_id"),
        },
        state,
        amount: whole(value, "amount/refund"),
        currency: "CNY".to_owned(),
        at: time(value, "success_time"),
        failure: (code == "CLOSED" || code == "ABNORMAL").then(|| Said {
            code,
            ..Said::default()
        }),
    })
}

impl Provider for WeChat {
    fn collect(&self, order: &Order, way: &Way, call: &Call) -> Result<Collect, Error> {
        check(&order.number, order.amount, &order.currency)?;
        yuan(&order.currency)?;
        if order.number.len() < 6 {
            return Err(Error::BadField("number"));
        }
        address(&order.notify, "notify")?;
        let mut body = json!({
            "appid": self.app,
            "mchid": self.merchant,
            // In their statement it stands between two of these.
            "description": cut(&order.title.replace(['`', '\r', '\n'], " "), 127),
            "out_trade_no": order.number,
            "notify_url": order.notify,
            "amount": {"total": order.amount, "currency": "CNY"},
        });
        let mut add = |name: &str, value: Value| {
            if let Some(body) = body.as_object_mut() {
                body.insert(name.to_owned(), value);
            }
        };
        if let Some(until) = order.until {
            let until = until.to_zoned_datetime(china());
            let written = until.strftime("%Y-%m-%dT%H:%M:%S+08:00").to_string();
            add("time_expire", Value::String(written));
        }
        let path = match way {
            Way::Scan => "native",
            Way::App => "app",
            Way::Inside { payer } => {
                if payer.is_empty() {
                    return Err(Error::BadField("payer"));
                }
                add("payer", json!({"openid": payer}));
                "jsapi"
            }
            Way::Phone { ip } => {
                if ip.parse::<std::net::IpAddr>().is_err() {
                    return Err(Error::BadField("ip"));
                }
                if !order.back.is_empty() {
                    address(&order.back, "back")?;
                }
                add(
                    "scene_info",
                    json!({"payer_client_ip": ip, "h5_info": {"type": "Wap"}}),
                );
                "h5"
            }
            Way::Web => return Err(Error::NotOffered("web")),
            Way::Shown { .. } => return Err(Error::NotOffered("shown")),
        };
        let path = format!("/v3/pay/transactions/{path}");
        self.send(Method::POST, &path, Some(&body), None, call)
            .map(Collect::Send)
    }

    fn collected(
        &self,
        order: &Order,
        way: &Way,
        answer: &Response<Vec<u8>>,
        call: &Call,
    ) -> Answer<Start> {
        let value = match self.read(answer) {
            Answer::Done(value) => value,
            Answer::Refused(why, said) => return Answer::Refused(why, said),
            Answer::Unknown(said) => return Answer::Unknown(said),
        };
        let prepaid = text(&value, "prepay_id");
        let go = match way {
            Way::Scan => Some(text(&value, "code_url"))
                .filter(|u| !u.is_empty())
                .map(Go::Show),
            Way::Phone { .. } => {
                let mut open = text(&value, "h5_url");
                if !order.back.is_empty() && !open.is_empty() {
                    open.push_str("&redirect_url=");
                    escape(&order.back, &mut open);
                }
                Some(open).filter(|u| !u.is_empty()).map(Go::Open)
            }
            _ if prepaid.is_empty() => None,
            _ => self
                .hand(&prepaid, matches!(way, Way::App), call)
                .map(Go::Hand),
        };
        match go {
            Some(go) => Answer::Done(Start {
                id: String::new(),
                go,
            }),
            None => unclear(answer, "damaged", header(answer.headers(), "request-id")),
        }
    }

    fn find(&self, payment: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        let (kind, number) = if payment.number.is_empty() {
            ("id", &payment.id)
        } else {
            ("out-trade-no", &payment.number)
        };
        if number.is_empty() || !plain(number) {
            return Err(Error::BadField("payment"));
        }
        let path = format!(
            "/v3/pay/transactions/{kind}/{number}?mchid={}",
            self.merchant
        );
        self.send(Method::GET, &path, None, None, call)
    }

    fn found(&self, answer: &Response<Vec<u8>>) -> Answer<Payment> {
        told(answer, self.read(answer), payment)
    }

    fn close(&self, payment: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        if payment.number.is_empty() || !plain(&payment.number) {
            return Err(Error::BadField("payment"));
        }
        let path = format!("/v3/pay/transactions/out-trade-no/{}/close", payment.number);
        let body = json!({"mchid": self.merchant});
        self.send(Method::POST, &path, Some(&body), None, call)
    }

    fn closed(&self, answer: &Response<Vec<u8>>) -> Answer<()> {
        self.read(answer).map(|_| ())
    }

    fn refund(&self, back: &Back, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        check(&back.number, back.amount, &back.currency)?;
        yuan(&back.currency)?;
        if back.amount > back.paid {
            return Err(Error::BadField("amount"));
        }
        let mut body = json!({
            "out_refund_no": back.number,
            "amount": {"refund": back.amount, "total": back.paid, "currency": "CNY"},
        });
        if let Some(body) = body.as_object_mut() {
            let (name, number) = if back.payment.id.is_empty() {
                ("out_trade_no", &back.payment.number)
            } else {
                ("transaction_id", &back.payment.id)
            };
            if number.is_empty() {
                return Err(Error::BadField("payment"));
            }
            body.insert(name.to_owned(), json!(number));
            if !back.reason.is_empty() {
                // 80 bytes, not letters.
                let mut end = back.reason.len().min(80);
                while !back.reason.is_char_boundary(end) {
                    end -= 1;
                }
                body.insert("reason".to_owned(), json!(back.reason.get(..end)));
            }
            if !back.notify.is_empty() {
                address(&back.notify, "notify")?;
                body.insert("notify_url".to_owned(), json!(back.notify));
            }
        }
        self.send(
            Method::POST,
            "/v3/refund/domestic/refunds",
            Some(&body),
            None,
            call,
        )
    }

    fn find_refund(
        &self,
        _: &Which,
        refund: &Which,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error> {
        if refund.number.is_empty() || !plain(&refund.number) {
            return Err(Error::BadField("refund"));
        }
        let path = format!("/v3/refund/domestic/refunds/{}", refund.number);
        self.send(Method::GET, &path, None, None, call)
    }

    fn refunded(&self, number: &str, answer: &Response<Vec<u8>>) -> Answer<Refund> {
        told(answer, self.read(answer), |value| {
            refund(value).filter(|one| one.number.is_empty() || one.number == number)
        })
    }

    fn pay_out(&self, pay: &Pay, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        check(&pay.number, pay.amount, &pay.currency)?;
        yuan(&pay.currency)?;
        if pay.number.contains(['-', '_']) {
            return Err(Error::BadField("number"));
        }
        if pay.to.is_empty() {
            return Err(Error::BadField("to"));
        }
        if pay.scene.is_empty() || pay.facts.is_empty() {
            return Err(Error::BadField("scene"));
        }
        // From 2000.00 on they want to know whose it is.
        if pay.name.is_empty() && pay.amount >= 200_000 {
            return Err(Error::BadField("name"));
        }
        let facts: Vec<Value> = pay
            .facts
            .iter()
            .map(|(name, value)| json!({"info_type": name, "info_content": value}))
            .collect();
        let mut body = json!({
            "appid": self.app,
            "out_bill_no": pay.number,
            "transfer_scene_id": pay.scene,
            "openid": pay.to,
            "transfer_amount": pay.amount,
            "transfer_remark": cut(&pay.title, 32),
            "transfer_scene_report_infos": facts,
        });
        let mut sealed = None;
        if let Some(body) = body.as_object_mut() {
            if !pay.name.is_empty() {
                let (number, key) = self.theirs.first().ok_or(Error::BadKey("theirs"))?;
                let name = key.seal(&pay.name).ok_or(Error::BadField("name"))?;
                body.insert("user_name".to_owned(), json!(name));
                sealed = Some(number.as_str());
            }
            if !pay.notify.is_empty() {
                address(&pay.notify, "notify")?;
                body.insert("notify_url".to_owned(), json!(pay.notify));
            }
        }
        self.send(
            Method::POST,
            "/v3/fund-app/mch-transfer/transfer-bills",
            Some(&body),
            sealed,
            call,
        )
    }

    fn find_payout(&self, payout: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        if payout.number.is_empty() || !plain(&payout.number) {
            return Err(Error::BadField("payout"));
        }
        let path = format!(
            "/v3/fund-app/mch-transfer/transfer-bills/out-bill-no/{}",
            payout.number
        );
        self.send(Method::GET, &path, None, None, call)
    }

    fn paid_out(&self, answer: &Response<Vec<u8>>) -> Answer<Payout> {
        told(answer, self.read(answer), |value| self.payout(value))
    }

    fn agree(&self, _: &Agree, _: &Way, _: &Call) -> Result<Collect, Error> {
        Err(Error::NotOffered("agreement"))
    }

    fn agreed(&self, answer: &Response<Vec<u8>>) -> Answer<Start> {
        unclear(answer, "not_offered", "")
    }

    fn find_agreement(&self, _: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        Err(Error::NotOffered("agreement"))
    }

    fn end_agreement(&self, _: &Which, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        Err(Error::NotOffered("agreement"))
    }

    fn agreement(&self, answer: &Response<Vec<u8>>) -> Answer<Agreement> {
        unclear(answer, "not_offered", "")
    }

    fn charge(&self, _: &Order, _: &str, _: &Call) -> Result<Request<Vec<u8>>, Error> {
        Err(Error::NotOffered("agreement"))
    }

    fn bill(&self, day: Date, call: &Call) -> Result<Step, Error> {
        let path = format!("/v3/bill/tradebill?bill_date={day}&bill_type=ALL");
        Ok(Step {
            request: self.send(Method::GET, &path, None, None, call)?,
            then: Then::Address,
        })
    }

    fn billed(
        &self,
        step: &Step,
        answer: &Response<Vec<u8>>,
        most: usize,
        call: &Call,
    ) -> Answer<Part> {
        let trace = header(answer.headers(), "request-id");
        let Then::File(sum) = &step.then else {
            let value = match self.read(answer) {
                Answer::Done(value) => value,
                // Nothing moved on that day.
                Answer::Refused(_, said) if said.code == "NO_STATEMENT_EXIST" => {
                    return Answer::Done(Part {
                        rows: Vec::new(),
                        next: None,
                    });
                }
                Answer::Refused(_, said) if said.code == "STATEMENT_CREATING" => {
                    return Answer::Unknown(said);
                }
                Answer::Refused(why, said) => return Answer::Refused(why, said),
                Answer::Unknown(said) => return Answer::Unknown(said),
            };
            let file = text(&value, "download_url");
            let next = file
                .strip_prefix(HOST)
                .and_then(|path| self.send(Method::GET, path, None, None, call).ok());
            return match next {
                Some(request) => Answer::Done(Part {
                    rows: Vec::new(),
                    next: Some(Step {
                        request,
                        then: Then::File(text(&value, "hash_value")),
                    }),
                }),
                None => unclear(answer, "damaged", trace),
            };
        };
        if answer.status() != 200 {
            return self.read(answer).map(|_| Part {
                rows: Vec::new(),
                next: None,
            });
        }
        if answer.body().len() > most {
            return unclear(answer, "too_large", trace);
        }
        let found = hex(digest(&SHA1_FOR_LEGACY_USE_ONLY, answer.body()).as_ref());
        let rows = std::str::from_utf8(answer.body()).ok().and_then(rows);
        match rows {
            Some(rows) if found.eq_ignore_ascii_case(sum) => {
                Answer::Done(Part { rows, next: None })
            }
            _ => unclear(answer, "damaged", trace),
        }
    }

    fn event(&self, sent: &Request<Vec<u8>>, now: Timestamp) -> Result<Event, Error> {
        if !self.signed(sent.headers(), sent.body()) {
            return Err(Error::BadSignature);
        }
        let at = header(sent.headers(), "wechatpay-timestamp").parse::<i64>();
        if at.map_or(true, |at| now.as_second().abs_diff(at) > 300) {
            return Err(Error::Stale);
        }
        let message: Value = serde_json::from_slice(sent.body()).map_err(|_| Error::Damaged)?;
        let kind = text(&message, "event_type");
        let mut event = Event {
            id: text(&message, "id"),
            at: time(&message, "create_time"),
            what: What::Other(kind.clone()),
        };
        type Read = fn(&WeChat, &Value) -> Option<What>;
        let read: Read = match kind.split_once('.').map_or("", |k| k.0) {
            "TRANSACTION" => |_, v| payment(v).map(What::Payment),
            "REFUND" => |_, v| refund(v).map(What::Refund),
            "MCHTRANSFER" => |me, v| me.payout(v).map(What::Payout),
            _ => return Ok(event),
        };
        let value = self.open(&message).ok_or(Error::Damaged)?;
        let merchant = [text(&value, "mchid"), text(&value, "mch_id")].concat();
        if merchant != self.merchant {
            return Err(Error::NotOurs);
        }
        event.what = read(self, &value).ok_or(Error::Damaged)?;
        Ok(event)
    }

    fn heard(&self, stored: bool) -> Response<Vec<u8>> {
        let mut out = Response::new(Vec::new());
        if stored {
            *out.status_mut() = http::StatusCode::NO_CONTENT;
        } else {
            *out.status_mut() = http::StatusCode::INTERNAL_SERVER_ERROR;
            *out.body_mut() = br#"{"code":"FAIL","message":"not stored"}"#.to_vec();
        }
        out
    }
}

impl WeChat {
    fn payout(&self, value: &Value) -> Option<Payout> {
        let state = match text(value, "state").as_str() {
            "SUCCESS" => Sent::Done,
            "WAIT_USER_CONFIRM" => Sent::Waiting,
            "ACCEPTED" | "PROCESSING" | "TRANSFERING" | "CANCELING" => Sent::Moving,
            "FAIL" | "CANCELLED" => Sent::Failed,
            _ => return None,
        };
        let package = text(value, "package_info");
        let reason = text(value, "fail_reason");
        Some(Payout {
            number: text(value, "out_bill_no"),
            id: text(value, "transfer_bill_no"),
            state,
            amount: whole(value, "transfer_amount"),
            currency: "CNY".to_owned(),
            at: time(value, "update_time").or_else(|| time(value, "create_time")),
            failure: (state == Sent::Failed).then(|| Said {
                code: if reason.is_empty() {
                    text(value, "state")
                } else {
                    reason
                },
                ..Said::default()
            }),
            hand: if state == Sent::Waiting && !package.is_empty() {
                json!({"mchId": self.merchant, "appId": self.app, "package": package}).to_string()
            } else {
                String::new()
            },
        })
    }
}

/// What was done, read; if it cannot be read, nobody knows.
fn told<T>(
    answer: &Response<Vec<u8>>,
    read: Answer<Value>,
    of: impl FnOnce(&Value) -> Option<T>,
) -> Answer<T> {
    match read {
        Answer::Done(value) => match of(&value) {
            Some(out) => Answer::Done(out),
            None => unclear(answer, "damaged", header(answer.headers(), "request-id")),
        },
        Answer::Refused(why, said) => Answer::Refused(why, said),
        Answer::Unknown(said) => Answer::Unknown(said),
    }
}

/// The lines of a statement: values begin with a back tick and are separated by commas. If there are more or fewer than there should be, somebody has put such signs into a title, and nothing can be believed.
fn rows(file: &str) -> Option<Vec<Row>> {
    let mut lines = file.trim_start_matches('\u{FEFF}').lines();
    let names: Vec<&str> = lines.next()?.split(',').map(str::trim).collect();
    let place = |name: &str| names.iter().position(|n| *n == name);
    let (at, state) = (place("交易时间")?, place("交易状态")?);
    let (order, order_id) = (place("商户订单号")?, place("微信订单号")?);
    let (back, back_id) = (place("商户退款单号")?, place("微信退款单号")?);
    let currency = place("货币种类")?;
    // Old statements have other names for them.
    let paid = place("订单金额").or_else(|| place("总金额"))?;
    let returned = place("申请退款金额").or_else(|| place("退款金额"))?;
    let (fee, title) = (place("手续费")?, place("商品名称")?);
    let mut out = Vec::new();
    for line in lines {
        // Then come the sums, under names of their own.
        let Some(line) = line.strip_prefix('`') else {
            return line.starts_with("总交易单数").then_some(out);
        };
        let values: Vec<&str> = line.split(",`").collect();
        if values.len() != names.len() {
            return None;
        }
        let value = |n: usize| values.get(n).copied().unwrap_or("").trim();
        let unit = value(currency);
        let payment = Which {
            number: value(order).to_owned(),
            id: value(order_id).to_owned(),
        };
        let is_payment = value(state) == "SUCCESS";
        let (number, id, amount) = if is_payment {
            let amount = units(value(paid), unit)?;
            (payment.number.clone(), payment.id.clone(), amount)
        } else {
            let amount = units(value(returned), unit)?;
            (value(back).to_owned(), value(back_id).to_owned(), -amount)
        };
        out.push(Row {
            kind: if is_payment {
                Kind::Payment
            } else {
                Kind::Refund
            },
            number,
            id,
            payment,
            amount,
            // Finer than a cent if the rate makes it so.
            fee: cents(value(fee))?,
            currency: unit.to_owned(),
            at: chinese(value(at))?,
            title: value(title).to_owned(),
        });
    }
    // The sums are missing: it was cut off.
    None
}

/// A fee: rounded to cents, for old statements have five digits.
fn cents(text: &str) -> Option<i64> {
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let near = units(&format!("{whole}.{}", part.get(..2).unwrap_or(part)), "CNY")?;
    let up = part.as_bytes().get(2).is_some_and(|b| *b >= b'5');
    let step = if text.starts_with('-') { -1 } else { 1 };
    Some(if up { near + step } else { near })
}
