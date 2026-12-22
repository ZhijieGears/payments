//! Alipay for merchants in mainland China, the interface with `method` and `biz_content`.

use std::fmt;
use std::io::Read as _;

use aws_lc_rs::rsa::KeyPair;
use http::{Method, Request, Response};
use jiff::Timestamp;
use jiff::civil::Date;
use md5::{Digest, Md5};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use crate::crypto::{self, Certificate, PublicKey, certificates, hex, plain, private_key, sign};
use crate::error::Error;
use crate::kinds::{
    Agree, Agreement, Answer, Back, Call, Collect, Event, Every, Go, Kind, Order, Part, Pay,
    Payment, Payout, Provider, Refund, Row, Said, Sent, Start, State, Step, Then, Way, What, Which,
    Why,
};
use crate::money::{decimal, units};
use crate::wire::{address, check, china, chinese, failed, form, request, text, unclear, unform};

/// What the open platform of Alipay shows for an app.
#[derive(Clone, Default)]
pub struct AlipayKeys {
    /// The number of the app: `app_id`.
    pub app: String,
    /// The private key of the app.
    pub key: String,
    /// The public key of Alipay, or its certificate if the app works with certificates. It is not that of the app.
    pub theirs: String,
    /// The certificate of the app, if it works with certificates: to pay money out it has to.
    pub certificate: String,
    /// The root certificates of Alipay that belong to it.
    pub root: String,
    /// What was agreed on collecting again and again, if it was.
    pub contract: AlipayContract,
    /// Whether it is the sandbox.
    pub sandbox: bool,
}

/// What was agreed with Alipay on collecting again and again. The people there say what goes in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlipayContract {
    /// `product_code`, usually `CYCLE_PAY_AUTH`.
    pub product: String,
    /// `personal_product_code`, usually `CYCLE_PAY_AUTH_P`.
    pub personal: String,
    /// `sign_scene`, as `INDUSTRY|DIGITAL_MEDIA`. Empty if nothing was agreed.
    pub scene: String,
}

impl Default for AlipayContract {
    fn default() -> Self {
        Self {
            product: "CYCLE_PAY_AUTH".to_owned(),
            personal: "CYCLE_PAY_AUTH_P".to_owned(),
            scene: String::new(),
        }
    }
}

/// Alipay. Make it once and keep it: reading the keys takes longer than using them.
pub struct Alipay {
    app: String,
    key: KeyPair,
    theirs: PublicKey,
    /// The numbers of our certificate and of the roots.
    certificates: Option<(String, String)>,
    contract: AlipayContract,
    gate: &'static str,
}

impl fmt::Debug for Alipay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Alipay({})", self.app)
    }
}

/// What was said to a request: the method it is of, and the content.
struct Told {
    method: String,
    value: Value,
}

impl Alipay {
    /// Reads the keys.
    pub fn new(keys: &AlipayKeys) -> Result<Self, Error> {
        if keys.app.is_empty() || !plain(&keys.app) {
            return Err(Error::BadKey("app"));
        }
        let certificates = match (keys.certificate.is_empty(), keys.root.is_empty()) {
            (true, true) => None,
            (true, false) => return Err(Error::BadKey("certificate")),
            (false, _) => {
                let ours = numbers(&keys.certificate, false).ok_or(Error::BadKey("certificate"))?;
                let root = numbers(&keys.root, true).ok_or(Error::BadKey("root"))?;
                Some((ours, root))
            }
        };
        Ok(Self {
            app: keys.app.clone(),
            key: private_key(&keys.key).ok_or(Error::BadKey("key"))?,
            theirs: PublicKey::read(&keys.theirs).ok_or(Error::BadKey("theirs"))?,
            certificates,
            contract: keys.contract.clone(),
            gate: if keys.sandbox {
                "https://openapi-sandbox.dl.alipaydev.com/gateway.do"
            } else {
                "https://openapi.alipay.com/gateway.do"
            },
        })
    }

    /// All fields, signed: those everything has, and the content.
    fn fields(
        &self,
        method: &str,
        content: &Value,
        notify: &str,
        back: &str,
        call: &Call,
    ) -> Result<Vec<(&'static str, String)>, Error> {
        let now = call.now.to_zoned_datetime(china());
        let mut fields = vec![
            ("app_id", self.app.clone()),
            ("biz_content", content.to_string()),
            ("charset", "utf-8".to_owned()),
            ("format", "JSON".to_owned()),
            ("method", method.to_owned()),
            ("sign_type", "RSA2".to_owned()),
            ("timestamp", now.strftime("%Y-%m-%d %H:%M:%S").to_string()),
            ("version", "1.0".to_owned()),
        ];
        if let Some((ours, root)) = &self.certificates {
            fields.push(("app_cert_sn", ours.clone()));
            fields.push(("alipay_root_cert_sn", root.clone()));
        }
        for (name, value, field) in [
            ("notify_url", notify, "notify"),
            ("return_url", back, "back"),
        ] {
            if !value.is_empty() {
                address(value, field)?;
                fields.push((name, value.to_owned()));
            }
        }
        fields.sort_unstable();
        let pairs = fields.iter().map(|(name, value)| format!("{name}={value}"));
        let message = pairs.collect::<Vec<_>>().join("&");
        let signature = sign(&self.key, message.as_bytes()).ok_or(Error::BadKey("key"))?;
        fields.push(("sign", signature));
        Ok(fields)
    }

    /// A request to be sent from here: the content in the body, all else in the address.
    fn send(
        &self,
        method: &str,
        content: &Value,
        notify: &str,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error> {
        let fields = self.fields(method, content, notify, "", call)?;
        let part = |content: bool| {
            let fields = fields.iter().filter(|f| (f.0 == "biz_content") == content);
            form(fields.map(|(name, value)| (*name, value.as_str())))
        };
        request(
            Method::POST,
            &format!("{}?{}", self.gate, part(false)),
            &[(
                "content-type",
                "application/x-www-form-urlencoded;charset=utf-8",
            )],
            part(true).into_bytes(),
        )
    }

    /// The same as one text, for browsers and apps.
    fn whole(
        &self,
        method: &str,
        content: &Value,
        notify: &str,
        back: &str,
        call: &Call,
    ) -> Result<String, Error> {
        let fields = self.fields(method, content, notify, back, call)?;
        Ok(form(
            fields.iter().map(|(name, value)| (*name, value.as_str())),
        ))
    }

    fn read(&self, answer: &Response<Vec<u8>>) -> Answer<Told> {
        if answer.status() != 200 {
            return unclear(answer, "damaged", "");
        }
        // Signed is the content as it was written, letter by letter.
        let Ok(parts) = serde_json::from_slice::<std::collections::BTreeMap<String, Box<RawValue>>>(
            answer.body(),
        ) else {
            return unclear(answer, "damaged", "");
        };
        let content = parts.iter().find_map(|(name, content)| {
            let method = name.strip_suffix("_response")?;
            Some((method, content.get()))
        });
        let Some((method, content)) = content else {
            return unclear(answer, "damaged", "");
        };
        let Ok(value) = serde_json::from_str::<Value>(content) else {
            return unclear(answer, "damaged", "");
        };
        let code = text(&value, "code");
        // Who pays has to agree first: that, too, is an answer.
        if code == "10000" || code == "10003" {
            let signature: Option<String> = parts
                .get("sign")
                .and_then(|s| serde_json::from_str(s.get()).ok());
            let signed = signature.is_some_and(|s| {
                self.theirs.signed(content.as_bytes(), &s)
                    || (content.contains("\\/")
                        && self
                            .theirs
                            .signed(content.replace("\\/", "/").as_bytes(), &s))
            });
            if !signed {
                return unclear(answer, "bad_signature", "");
            }
            return Answer::Done(Told {
                method: method.replace('_', "."),
                value,
            });
        }
        let detail = text(&value, "sub_code");
        let said = Said {
            code: if detail.is_empty() {
                code.clone()
            } else {
                detail
            },
            text: [text(&value, "msg"), text(&value, "sub_msg")].join(": "),
            trace: String::new(),
        };
        // 20000: they are not well; 40005: too many requests.
        if ["", "20000", "40005"].contains(&code.as_str()) || said.code.contains("SYSTEM_ERROR") {
            return Answer::Unknown(said);
        }
        failed(200, why(&code, &said.code), said)
    }
}

fn why(code: &str, detail: &str) -> Why {
    let detail = detail.rsplit('.').next().unwrap_or(detail);
    match detail {
        "TRADE_NOT_EXIST" | "ORDER_NOT_EXIST" | "USER_AGREEMENT_NOT_EXIST" => Why::NotFound,
        "TRADE_HAS_SUCCESS"
        | "TRADE_HAS_CLOSE"
        | "CONTEXT_INCONSISTENT"
        | "TRADE_HAS_FINISHED"
        | "DUPLICATE_REQUEST"
        | "DISCORDANT_REPEAT_REQUEST"
        | "REQUEST_PROCESSING" => Why::Used,
        "SELLER_BALANCE_NOT_ENOUGH" | "PAYER_BALANCE_NOT_ENOUGH" | "BALANCE_IS_NOT_ENOUGH" => {
            Why::Funds
        }
        "PAYMENT_FAIL" | "NO_PAYMENT_INSTRUMENTS_AVAILABLE" => Why::Declined,
        _ if detail.starts_with("BUYER_") || detail.starts_with("USER_FACE_") => Why::Declined,
        "ACCESS_FORBIDDEN" | "PARTNER_ERROR" | "PERMIT_CHECK_PERM_LIMITED" => Why::Rights,
        // 20001: who we are; 40006: what we may.
        _ if code == "20001" || code == "40006" => Why::Rights,
        "invalid-signature" | "invalid-app-id" | "missing-signature-key" => Why::Rights,
        _ => Why::Wrong,
    }
}

/// The numbers of certificates as Alipay reckons them: MD5 of who issued it, from the last part to the first, and its number. Of roots only those that sign with RSA, joined by `_`.
fn numbers(text: &str, roots: bool) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for bytes in certificates(text)? {
        let one = Certificate::read(&bytes)?;
        // 1.2.840.113549.1.1: signed with RSA. The others are for the Chinese kind of signature.
        if roots && !one.signed.starts_with(b"\x2a\x86\x48\x86\xf7\x0d\x01\x01") {
            continue;
        }
        let mut named = String::new();
        for (kind, name) in one.issuer.into_iter().rev() {
            let kind = match kind {
                b"\x55\x04\x03" => "CN",
                b"\x55\x04\x06" => "C",
                b"\x55\x04\x07" => "L",
                b"\x55\x04\x08" => "ST",
                b"\x55\x04\x0a" => "O",
                b"\x55\x04\x0b" => "OU",
                _ => return None,
            };
            if !named.is_empty() {
                named.push(',');
            }
            named.push_str(kind);
            named.push('=');
            named.push_str(name);
        }
        named.push_str(&crypto::decimal(one.serial));
        out.push(hex(&Md5::digest(named.as_bytes())));
        if !roots {
            break;
        }
    }
    (!out.is_empty()).then(|| out.join("_"))
}

fn yuan(currency: &str) -> Result<(), Error> {
    if currency == "CNY" {
        Ok(())
    } else {
        Err(Error::BadField("currency"))
    }
}

fn cut(text: &str, letters: usize) -> String {
    // What they do not want to have in it.
    let kept = text.chars().filter(|c| !matches!(c, '/' | '=' | '&'));
    kept.take(letters).collect()
}

fn amount(value: &Value, path: &str) -> Option<i64> {
    units(&text(value, path), "CNY")
}

fn time(value: &Value, path: &str) -> Option<Timestamp> {
    chinese(&text(value, path))
}

fn payment(value: &Value) -> Option<Payment> {
    let paid = time(value, "send_pay_date").or_else(|| time(value, "gmt_payment"));
    let status = text(value, "trade_status");
    let state = match status.as_str() {
        "WAIT_BUYER_PAY" => State::Open,
        "TRADE_SUCCESS" | "TRADE_FINISHED" => State::Paid,
        // Closed as it was all paid back, too.
        "TRADE_CLOSED" if paid.is_some() => State::Paid,
        "TRADE_CLOSED" => State::Closed,
        // Tried at once: there is no state, only whether it has a time.
        "" if paid.is_some() => State::Paid,
        "" if text(value, "code") == "10003" => State::Moving,
        _ => return None,
    };
    let total = amount(value, "total_amount");
    // Closed although it was paid: all of it was paid back.
    let all_back = status == "TRADE_CLOSED" && state == State::Paid;
    let refunded = amount(value, "refund_fee").or(if all_back { total } else { None });
    let payer = ["buyer_open_id", "buyer_user_id", "buyer_id"]
        .into_iter()
        .map(|name| text(value, name))
        .find(|p| !p.is_empty());
    Some(Payment {
        number: text(value, "out_trade_no"),
        id: text(value, "trade_no"),
        state,
        amount: total,
        currency: "CNY".to_owned(),
        refunded,
        payer: payer.unwrap_or_default(),
        at: paid,
        failure: None,
    })
}

fn payout(value: &Value) -> Option<Payout> {
    let status = text(value, "status");
    let state = match status.as_str() {
        "SUCCESS" => Sent::Done,
        "WAIT_PAY" | "DEALING" => Sent::Moving,
        "FAIL" | "CLOSED" | "REFUND" => Sent::Failed,
        _ => return None,
    };
    let code = text(value, "error_code");
    Some(Payout {
        number: text(value, "out_biz_no"),
        id: text(value, "order_id"),
        state,
        amount: amount(value, "trans_amount").or_else(|| amount(value, "amount")),
        currency: "CNY".to_owned(),
        at: time(value, "pay_date").or_else(|| time(value, "trans_date")),
        failure: (state == Sent::Failed).then(|| Said {
            code: if code.is_empty() { status } else { code },
            text: text(value, "fail_reason"),
            trace: String::new(),
        }),
        hand: String::new(),
    })
}

fn agreement(value: &Value) -> Agreement {
    let valid = text(value, "status") == "NORMAL";
    let at = if valid { "sign_time" } else { "unsign_time" };
    Agreement {
        number: text(value, "external_agreement_no"),
        id: text(value, "agreement_no"),
        valid,
        at: time(value, at),
    }
}

/// By our number, or by theirs.
fn which(which: &Which, ours: &str, theirs: &str, field: &'static str) -> Result<Value, Error> {
    let mut out = Map::new();
    for (name, number) in [(ours, &which.number), (theirs, &which.id)] {
        if !number.is_empty() {
            out.insert(name.to_owned(), json!(number));
        }
    }
    if out.is_empty() {
        return Err(Error::BadField(field));
    }
    Ok(Value::Object(out))
}

fn with(mut value: Value, more: Value) -> Value {
    if let (Some(all), Value::Object(more)) = (value.as_object_mut(), more) {
        all.extend(more);
    }
    value
}

impl Provider for Alipay {
    fn collect(&self, order: &Order, way: &Way, call: &Call) -> Result<Collect, Error> {
        let mut content = ordered(order)?;
        let (method, more) = match way {
            Way::Web => (
                "alipay.trade.page.pay",
                json!({"product_code": "FAST_INSTANT_TRADE_PAY"}),
            ),
            Way::Phone { .. } => (
                "alipay.trade.wap.pay",
                json!({"product_code": "QUICK_WAP_WAY", "quit_url": order.back}),
            ),
            Way::App => (
                "alipay.trade.app.pay",
                json!({"product_code": "QUICK_MSECURITY_PAY"}),
            ),
            Way::Scan => (
                "alipay.trade.precreate",
                json!({"product_code": "FACE_TO_FACE_PAYMENT"}),
            ),
            Way::Shown { code } => {
                if !(16..=35).contains(&code.len()) || !plain(code) {
                    return Err(Error::BadField("code"));
                }
                (
                    "alipay.trade.pay",
                    json!({"product_code": "FACE_TO_FACE_PAYMENT", "scene": "bar_code", "auth_code": code}),
                )
            }
            Way::Inside { payer } => {
                if payer.is_empty() {
                    return Err(Error::BadField("payer"));
                }
                let name = if is_user(payer) {
                    "buyer_id"
                } else {
                    "buyer_open_id"
                };
                (
                    "alipay.trade.create",
                    json!({"product_code": "JSAPI_PAY", "op_app_id": self.app, name: payer}),
                )
            }
        };
        content = with(content, more);
        let go = match way {
            Way::Web | Way::Phone { .. } => {
                let all = self.whole(method, &content, &order.notify, &order.back, call)?;
                Go::Open(format!("{}?{all}", self.gate))
            }
            Way::App => Go::Hand(self.whole(method, &content, &order.notify, "", call)?),
            _ => {
                return self
                    .send(method, &content, &order.notify, call)
                    .map(Collect::Send);
            }
        };
        Ok(Collect::Ready(Start {
            id: String::new(),
            go,
        }))
    }

    fn collected(
        &self,
        _: &Order,
        way: &Way,
        answer: &Response<Vec<u8>>,
        _: &Call,
    ) -> Answer<Start> {
        told(answer, self.read(answer), |told| {
            let id = text(&told.value, "trade_no");
            let go = match way {
                Way::Scan => Go::Show(some(text(&told.value, "qr_code"))?),
                Way::Inside { .. } => Go::Hand(some(id.clone())?),
                Way::Shown { .. } => Go::Done(payment(&told.value)?),
                _ => return None,
            };
            Some(Start { id, go })
        })
    }

    fn find(&self, payment: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        let content = which(payment, "out_trade_no", "trade_no", "payment")?;
        self.send("alipay.trade.query", &content, "", call)
    }

    fn found(&self, answer: &Response<Vec<u8>>) -> Answer<Payment> {
        told(answer, self.read(answer), |told| payment(&told.value))
    }

    fn close(&self, payment: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        let content = which(payment, "out_trade_no", "trade_no", "payment")?;
        self.send("alipay.trade.close", &content, "", call)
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
        let content = with(
            which(&back.payment, "out_trade_no", "trade_no", "payment")?,
            json!({
                "out_request_no": back.number,
                "refund_amount": decimal(back.amount, "CNY"),
                "refund_reason": cut(&back.reason, 256),
            }),
        );
        self.send("alipay.trade.refund", &content, "", call)
    }

    fn find_refund(
        &self,
        payment: &Which,
        refund: &Which,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error> {
        if refund.number.is_empty() {
            return Err(Error::BadField("refund"));
        }
        let content = with(
            which(payment, "out_trade_no", "trade_no", "payment")?,
            json!({"out_request_no": refund.number, "query_options": ["gmt_refund_pay"]}),
        );
        self.send("alipay.trade.fastpay.refund.query", &content, "", call)
    }

    fn refunded(&self, number: &str, answer: &Response<Vec<u8>>) -> Answer<Refund> {
        let told_ = match self.read(answer) {
            Answer::Done(told) => told,
            Answer::Refused(why, said) => return Answer::Refused(why, said),
            Answer::Unknown(said) => return Answer::Unknown(said),
        };
        let value = &told_.value;
        let asked = told_.method == "alipay.trade.fastpay.refund.query";
        let theirs = text(value, "out_request_no");
        if !theirs.is_empty() && theirs != number {
            return unclear(answer, "damaged", "");
        }
        let done = if asked {
            text(value, "refund_status") == "REFUND_SUCCESS"
        } else {
            text(value, "fund_change") == "Y"
        };
        if asked && !done {
            // It has not come there, or was not possible: neither is told apart.
            return Answer::Refused(
                Why::NotFound,
                Said {
                    code: "NO_REFUND".to_owned(),
                    ..Said::default()
                },
            );
        }
        Answer::Done(Refund {
            number: text(value, "out_request_no"),
            id: String::new(),
            payment: Which {
                number: text(value, "out_trade_no"),
                id: text(value, "trade_no"),
            },
            state: if done { Sent::Done } else { Sent::Moving },
            // What is said to a refund is the sum of all of the payment.
            amount: amount(value, "refund_amount"),
            currency: "CNY".to_owned(),
            at: time(value, "gmt_refund_pay"),
            failure: None,
        })
    }

    fn pay_out(&self, pay: &Pay, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        check(&pay.number, pay.amount, &pay.currency)?;
        yuan(&pay.currency)?;
        if self.certificates.is_none() {
            return Err(Error::BadKey("certificate"));
        }
        if pay.amount < 10 {
            return Err(Error::BadField("amount"));
        }
        let kind = if is_user(&pay.to) {
            "ALIPAY_USER_ID"
        } else if pay.to.contains('@')
            || (pay.to.len() == 11 && pay.to.bytes().all(|b| b.is_ascii_digit()))
        {
            // A name an account can have may belong to somebody else: so they check whose it is.
            if pay.name.is_empty() {
                return Err(Error::BadField("name"));
            }
            "ALIPAY_LOGON_ID"
        } else if pay.to.is_empty() {
            return Err(Error::BadField("to"));
        } else {
            "ALIPAY_OPEN_ID"
        };
        let mut to = json!({"identity": pay.to, "identity_type": kind});
        if !pay.name.is_empty() {
            to = with(to, json!({"name": pay.name}));
        }
        let mut content = json!({
            "out_biz_no": pay.number,
            "trans_amount": decimal(pay.amount, "CNY"),
            "product_code": "TRANS_ACCOUNT_NO_PWD",
            "biz_scene": "DIRECT_TRANSFER",
            "order_title": cut(&pay.title, 128),
            "payee_info": to,
        });
        if !pay.scene.is_empty() {
            let facts = pay.facts.iter();
            let facts: Vec<Value> = facts
                .map(|(name, value)| json!({"info_type": name, "info_content": value}))
                .collect();
            content = with(
                content,
                json!({"transfer_scene_name": pay.scene, "transfer_scene_report_infos": facts}),
            );
        }
        self.send("alipay.fund.trans.uni.transfer", &content, "", call)
    }

    fn find_payout(&self, payout: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        let content = with(
            which(payout, "out_biz_no", "order_id", "payout")?,
            json!({"product_code": "TRANS_ACCOUNT_NO_PWD", "biz_scene": "DIRECT_TRANSFER"}),
        );
        self.send("alipay.fund.trans.common.query", &content, "", call)
    }

    fn paid_out(&self, answer: &Response<Vec<u8>>) -> Answer<Payout> {
        told(answer, self.read(answer), |told| payout(&told.value))
    }

    fn agree(&self, agree: &Agree, way: &Way, call: &Call) -> Result<Collect, Error> {
        check(&agree.number, agree.most, &agree.currency)?;
        yuan(&agree.currency)?;
        if self.contract.scene.is_empty() {
            return Err(Error::NotOffered("agreement"));
        }
        if agree.number.contains(['-', '_']) {
            return Err(Error::BadField("number"));
        }
        let (kind, count) = match agree.every {
            Every::Days(days) => ("DAY", days),
            Every::Months(_) if agree.first.day() > 28 => return Err(Error::BadField("first")),
            Every::Months(months) => ("MONTH", months),
        };
        if count == 0 {
            return Err(Error::BadField("every"));
        }
        let phone = matches!(way, Way::Phone { .. } | Way::App);
        let content = json!({
            "product_code": self.contract.product,
            "personal_product_code": self.contract.personal,
            "sign_scene": self.contract.scene,
            "external_agreement_no": agree.number,
            "access_params": {"channel": if phone { "ALIPAYAPP" } else { "QRCODE" }},
            "period_rule_params": {
                "period_type": kind,
                "period": count.to_string(),
                "execute_time": agree.first.to_string(),
                "single_amount": decimal(agree.most, "CNY"),
            },
        });
        let method = "alipay.user.agreement.page.sign";
        let all = self.whole(method, &content, &agree.notify, &agree.back, call)?;
        let open = if phone {
            // Opens the app of Alipay with it.
            let start =
                "alipays://platformapi/startapp?appId=60000157&appClearTop=false&startMultApp=YES";
            format!("{start}&{}", form([("sign_params", all.as_str())]))
        } else {
            format!("{}?{all}", self.gate)
        };
        Ok(Collect::Ready(Start {
            id: String::new(),
            go: Go::Open(open),
        }))
    }

    fn agreed(&self, answer: &Response<Vec<u8>>) -> Answer<Start> {
        unclear(answer, "not_offered", "")
    }

    fn find_agreement(&self, one: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        let content = self.contracted(one)?;
        self.send("alipay.user.agreement.query", &content, "", call)
    }

    fn end_agreement(&self, one: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error> {
        let content = self.contracted(one)?;
        self.send("alipay.user.agreement.unsign", &content, "", call)
    }

    fn agreement(&self, answer: &Response<Vec<u8>>) -> Answer<Agreement> {
        self.read(answer).map(|told| agreement(&told.value))
    }

    fn charge(
        &self,
        order: &Order,
        agreement: &str,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error> {
        if agreement.is_empty() {
            return Err(Error::BadField("agreement"));
        }
        let content = with(
            ordered(order)?,
            json!({
                "product_code": self.contract.product,
                "agreement_params": {"agreement_no": agreement},
            }),
        );
        self.send("alipay.trade.pay", &content, &order.notify, call)
    }

    fn bill(&self, day: Date, call: &Call) -> Result<Step, Error> {
        let content = json!({"bill_type": "trade", "bill_date": day.to_string()});
        let method = "alipay.data.dataservice.bill.downloadurl.query";
        Ok(Step {
            request: self.send(method, &content, "", call)?,
            then: Then::Address,
        })
    }

    fn billed(
        &self,
        step: &Step,
        answer: &Response<Vec<u8>>,
        most: usize,
        _: &Call,
    ) -> Answer<Part> {
        if step.then == Then::Address {
            let value = match self.read(answer) {
                Answer::Done(told) => told.value,
                Answer::Refused(_, said) if said.code.ends_with("bill_not_exist") => {
                    return Answer::Done(Part {
                        rows: Vec::new(),
                        next: None,
                    });
                }
                Answer::Refused(why, said) => return Answer::Refused(why, said),
                Answer::Unknown(said) => return Answer::Unknown(said),
            };
            let file = text(&value, "bill_download_url");
            // It is signed, so it is theirs, wherever it points to.
            let next = request(Method::GET, &file, &[], Vec::new()).ok();
            return match next.filter(|r| r.uri().host().is_some()) {
                Some(request) => Answer::Done(Part {
                    rows: Vec::new(),
                    next: Some(Step {
                        request,
                        then: Then::File(String::new()),
                    }),
                }),
                None => unclear(answer, "damaged", ""),
            };
        }
        if answer.status() != 200 {
            return unclear(answer, "damaged", "");
        }
        match unpacked(answer.body(), most) {
            Err(Error::TooLarge) => unclear(answer, "too_large", ""),
            Err(_) => unclear(answer, "damaged", ""),
            Ok(files) => match files.iter().find_map(|f| rows(f)) {
                Some(rows) => Answer::Done(Part { rows, next: None }),
                None => unclear(answer, "damaged", ""),
            },
        }
    }

    /// Alipay sends the same again for up to 25 hours, so it says nothing if it is old: go by the number.
    fn event(&self, sent: &Request<Vec<u8>>, _: Timestamp) -> Result<Event, Error> {
        let mut fields = unform(sent.body()).ok_or(Error::Damaged)?;
        fields.sort();
        let signature = fields.iter().find(|f| f.0 == "sign").map(|f| f.1.as_str());
        let signed = |more: &[&str]| {
            let left = fields.iter().filter(|(name, value)| {
                name != "sign" && !more.contains(&name.as_str()) && !value.is_empty()
            });
            let pairs: Vec<String> = left
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            signature.is_some_and(|s| self.theirs.signed(pairs.join("&").as_bytes(), s))
        };
        // Of agreements the kind of signature is signed, too.
        if !signed(&["sign_type"]) && !signed(&[]) {
            return Err(Error::BadSignature);
        }
        let mut value = Value::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name, Value::String(value)))
                .collect(),
        );
        let app = text(&value, "app_id");
        if app != self.app && text(&value, "auth_app_id") != self.app {
            return Err(Error::NotOurs);
        }
        let kind = [text(&value, "notify_type"), text(&value, "msg_method")].concat();
        let mut event = Event {
            id: text(&value, "notify_id"),
            at: time(&value, "notify_time"),
            what: What::Other(kind.clone()),
        };
        event.what = match kind.as_str() {
            "trade_status_sync" => What::Payment(payment(&value).ok_or(Error::Damaged)?),
            "dut_user_sign" | "dut_user_unsign" => What::Agreement(agreement(&value)),
            "alipay.fund.trans.order.changed" => {
                value = serde_json::from_str(&text(&value, "biz_content"))
                    .map_err(|_| Error::Damaged)?;
                What::Payout(payout(&value).ok_or(Error::Damaged)?)
            }
            _ => return Ok(event),
        };
        Ok(event)
    }

    fn heard(&self, stored: bool) -> Response<Vec<u8>> {
        let said: &[u8] = if stored { b"success" } else { b"fail" };
        Response::new(said.to_vec())
    }
}

impl Alipay {
    fn contracted(&self, one: &Which) -> Result<Value, Error> {
        if self.contract.scene.is_empty() {
            return Err(Error::NotOffered("agreement"));
        }
        Ok(with(
            which(one, "external_agreement_no", "agreement_no", "agreement")?,
            json!({
                "personal_product_code": self.contract.personal,
                "sign_scene": self.contract.scene,
            }),
        ))
    }
}

/// What every order has.
fn ordered(order: &Order) -> Result<Value, Error> {
    check(&order.number, order.amount, &order.currency)?;
    yuan(&order.currency)?;
    let title = cut(&order.title, 256);
    if title.trim().is_empty() {
        return Err(Error::BadField("title"));
    }
    let mut out = json!({
        "out_trade_no": order.number,
        "total_amount": decimal(order.amount, "CNY"),
        "subject": title,
    });
    if let Some(until) = order.until {
        let until = until.to_zoned_datetime(china());
        let until = until.strftime("%Y-%m-%d %H:%M:%S").to_string();
        out = with(out, json!({"time_expire": until}));
    }
    Ok(out)
}

/// The old numbers of customers: 16 digits that begin with 2088.
fn is_user(text: &str) -> bool {
    text.len() == 16 && text.starts_with("2088") && text.bytes().all(|b| b.is_ascii_digit())
}

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

fn told<T>(
    answer: &Response<Vec<u8>>,
    read: Answer<Told>,
    of: impl FnOnce(&Told) -> Option<T>,
) -> Answer<T> {
    match read {
        Answer::Done(told) => match of(&told) {
            Some(out) => Answer::Done(out),
            None => unclear(answer, "damaged", ""),
        },
        Answer::Refused(why, said) => Answer::Refused(why, said),
        Answer::Unknown(said) => Answer::Unknown(said),
    }
}

/// The files in a ZIP file, as text; all together no more than so many bytes.
fn unpacked(file: &[u8], most: usize) -> Result<Vec<String>, Error> {
    let number = |at: usize, long: usize| -> Option<usize> {
        let bytes = file.get(at..at.checked_add(long)?)?;
        Some(
            bytes
                .iter()
                .rev()
                .fold(0, |all, b| all << 8 | usize::from(*b)),
        )
    };
    // The list of files is at the end, and what says where it begins behind that.
    let from = file.len().saturating_sub(22 + 65_535);
    let tail = file.get(from..).unwrap_or(&[]);
    let end = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or(Error::Damaged)?
        + from;
    let read = || -> Option<Vec<(usize, usize, usize, usize)>> {
        let mut at = number(end + 16, 4)?;
        // Cut off in the last words.
        file.get(end + 22 + number(end + 20, 2)?..)?;
        let mut files = Vec::new();
        for _ in 0..number(end + 10, 2)?.min(100) {
            if file.get(at..at + 4)? != b"PK\x01\x02" {
                return None;
            }
            let (kind, packed) = (number(at + 10, 2)?, number(at + 20, 4)?);
            let (check, own) = (number(at + 16, 4)?, number(at + 42, 4)?);
            // The file has a head of its own, of another length.
            let begin = own + 30 + number(own + 26, 2)? + number(own + 28, 2)?;
            files.push((kind, begin, packed, check));
            at += 46 + number(at + 28, 2)? + number(at + 30, 2)? + number(at + 32, 2)?;
        }
        Some(files)
    };
    let mut left = most;
    let mut out = Vec::new();
    for (kind, begin, packed, check) in read().ok_or(Error::Damaged)? {
        let bytes = file
            .get(begin..begin.saturating_add(packed))
            .ok_or(Error::Damaged)?;
        let mut plain = Vec::new();
        match kind {
            0 => plain.extend_from_slice(bytes.get(..bytes.len().min(left + 1)).unwrap_or(bytes)),
            8 => {
                let open = flate2::read::DeflateDecoder::new(bytes);
                open.take(left as u64 + 1)
                    .read_to_end(&mut plain)
                    .map_err(|_| Error::Damaged)?;
            }
            _ => return Err(Error::Damaged),
        }
        left = left.checked_sub(plain.len()).ok_or(Error::TooLarge)?;
        let mut sum = flate2::Crc::new();
        sum.update(&plain);
        if sum.sum() as usize != check {
            return Err(Error::Damaged);
        }
        out.push(encoding_rs::GB18030.decode(&plain).0.into_owned());
    }
    Ok(out)
}

/// The lines of a statement; None if it is another file.
fn rows(file: &str) -> Option<Vec<Row>> {
    let mut lines = file.lines().skip_while(|l| !l.starts_with("支付宝交易号"));
    let names: Vec<&str> = lines.next()?.split(',').map(str::trim).collect();
    let place = |name: &str| names.iter().position(|n| n.starts_with(name));
    let (id, number, kind) = (
        place("支付宝交易号")?,
        place("商户订单号")?,
        place("业务类型")?,
    );
    let (title, at) = (place("商品名称")?, place("完成时间")?);
    let (total, fee) = (place("订单金额")?, place("服务费")?);
    let back = place("退款批次号")?;
    let mut out = Vec::new();
    for line in lines {
        if line.starts_with('#') {
            break;
        }
        let values: Vec<&str> = line.split(',').collect();
        // Only titles have commas in them.
        let more = values.len().checked_sub(names.len())?;
        let value = |n: usize| {
            let n = if n > title { n + more } else { n };
            values.get(n).copied().unwrap_or("").trim()
        };
        let payment = Which {
            number: value(number).to_owned(),
            id: value(id).to_owned(),
        };
        let kind = match value(kind) {
            "交易" => Kind::Payment,
            "退款" => Kind::Refund,
            _ => Kind::Other,
        };
        out.push(Row {
            kind,
            number: if kind == Kind::Refund {
                value(back).to_owned()
            } else {
                payment.number.clone()
            },
            id: payment.id.clone(),
            payment,
            amount: units(value(total), "CNY")?,
            fee: -units(value(fee), "CNY")?,
            currency: "CNY".to_owned(),
            at: chinese(value(at))?,
            title: values
                .get(title..=title + more)?
                .join(",")
                .trim()
                .to_owned(),
        });
    }
    Some(out)
}
