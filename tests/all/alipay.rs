use std::io::Write as _;

use http::{Request, Response};
use payments::{
    Agree, Alipay, AlipayContract, AlipayKeys, Answer, Back, Collect, Error, Every, Go, Kind, Pay,
    Provider, Sent, State, Way, What, Why,
};
use serde_json::{Value, json};

use crate::both::{answer, body, call, now, number, order, pairs};

const CERTIFICATE: &str = include_str!("../data/alipay-certificate.crt");
const ROOTS: &str = include_str!("../data/alipay-roots.crt");
const KEY: &str = include_str!("../data/alipay-key.pem");

fn keys() -> AlipayKeys {
    AlipayKeys {
        app: "2014072300007148".to_owned(),
        key: pairs().0.private.clone(),
        theirs: pairs().1.public.clone(),
        contract: AlipayContract {
            scene: "INDUSTRY|DIGITAL_MEDIA".to_owned(),
            ..AlipayContract::default()
        },
        ..AlipayKeys::default()
    }
}

fn alipay() -> Alipay {
    Alipay::new(&keys()).unwrap()
}

fn fields(form: &str) -> Vec<(String, String)> {
    let plain = |text: &str| {
        let mut out = Vec::new();
        let mut parts = text.split('%');
        out.extend_from_slice(parts.next().unwrap().as_bytes());
        for part in parts {
            out.push(u8::from_str_radix(&part[..2], 16).unwrap());
            out.extend_from_slice(&part.as_bytes()[2..]);
        }
        String::from_utf8(out).unwrap()
    };
    let pairs = form.split('&').map(|f| f.split_once('=').unwrap());
    pairs.map(|(n, v)| (plain(n), plain(v))).collect()
}

/// The method and the content, once the signature is right.
fn checked(form: &str) -> (String, Value) {
    let mut fields = fields(form);
    fields.sort();
    let value = |name: &str| fields.iter().find(|f| f.0 == name).unwrap().1.clone();
    let signed: Vec<String> = fields
        .iter()
        .filter(|f| f.0 != "sign")
        .map(|(n, v)| format!("{n}={v}"))
        .collect();
    assert!(pairs().0.signed(&signed.join("&"), &value("sign")));
    assert_eq!(value("app_id"), "2014072300007148");
    assert_eq!(value("timestamp"), "2026-12-22 18:00:00");
    let content = serde_json::from_str(&value("biz_content")).unwrap();
    (value("method"), content)
}

fn asked(request: &Request<Vec<u8>>) -> (String, Value) {
    assert_eq!(request.uri().host(), Some("openapi.alipay.com"));
    let address = request.uri().query().unwrap();
    checked(&format!("{address}&{}", body(request)))
}

fn sent(collect: Collect) -> Request<Vec<u8>> {
    match collect {
        Collect::Send(request) => request,
        Collect::Ready(start) => panic!("{start:?}"),
    }
}

fn ready(collect: Collect) -> String {
    match collect {
        Collect::Ready(start) => match start.go {
            Go::Open(text) | Go::Hand(text) => text,
            other => panic!("{other:?}"),
        },
        Collect::Send(request) => panic!("{request:?}"),
    }
}

fn signed(method: &str, content: &str) -> Response<Vec<u8>> {
    let signature = pairs().1.sign(content);
    let name = method.replace('.', "_");
    let body = format!(r#"{{"{name}_response":{content},"sign":"{signature}"}}"#);
    answer(200, &body)
}

fn message(fields: &[(&str, &str)]) -> Request<Vec<u8>> {
    let mut sorted = fields.to_vec();
    sorted.sort_unstable();
    let text: Vec<String> = sorted
        .iter()
        .filter(|f| !f.1.is_empty() && f.0 != "sign_type")
        .map(|(n, v)| format!("{n}={v}"))
        .collect();
    let signature = pairs().1.sign(&text.join("&"));
    let escape = |text: &str| {
        text.bytes()
            .map(|b| match b {
                b' ' => "+".to_owned(),
                b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
                b => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    let mut all = fields.to_vec();
    all.push(("sign", &signature));
    let all: Vec<String> = all
        .iter()
        .map(|(n, v)| format!("{n}={}", escape(v)))
        .collect();
    Request::new(all.join("&").into_bytes())
}

/// An answer of the real Alipay, with their real key: both from their own software for Node.js.
#[test]
fn their_own_answer_is_read() {
    let mut keys = keys();
    keys.theirs = KEY.to_owned();
    let alipay = Alipay::new(&keys).unwrap();
    let said = r#"{"alipay_open_file_upload_response":{"code":"10000","msg":"Success","file_id":"CAxAToWB1JsAAAAAAAAAAAAADgSLAQBr"},"sign":"F+LDzpTNiavn7xVZPGuPCSSVRSmWzJGgtuji6tVELGEaqMaNj0jRKXUEr5nloZJBBmwEnddOyCjjepMmrTKTvoOqQ0Efxpr/R1iEeHTHVbb/Q8TTh6Up5gHJDkILdaWS2q1cWeQ6VT+HQY9P3WRXS7uhILHuDODIhpAyCu5KhWGt0rMCIG+Im6NODJP2oohtSCtmTFXg58HH587Z2y2bdbjzOxLvzD9IrU1imghXQ2S/Q+wMIvRk9on6cWnBLkrNvJKapA2ReNGWOwyuASvB9zDVzhMPbR+3mfRGkVDxsq5HYLjBKGskJMXHw0HuugZij6ScRuaLPODhmHwr/pJ9yw=="}"#;
    assert_eq!(alipay.closed(&answer(200, said)), Answer::Done(()));
    let other = said.replace("CAxA", "CAxB");
    let other = alipay.closed(&answer(200, &other));
    assert!(matches!(other, Answer::Unknown(s) if s.code == "bad_signature"));
}

/// The numbers their own software makes of the same certificates.
#[test]
fn the_numbers_of_certificates() {
    let mut keys = keys();
    keys.theirs = CERTIFICATE.to_owned();
    keys.certificate = CERTIFICATE.to_owned();
    keys.root = ROOTS.to_owned();
    let alipay = Alipay::new(&keys).unwrap();
    let request = alipay.find(&number("ORDER_1001"), &call()).unwrap();
    let query = request.uri().query().unwrap();
    assert!(query.contains("app_cert_sn=7513daaaa48aa3ba2e4018d84402479c&"));
    assert!(query.contains(
        "alipay_root_cert_sn=687b59193f3f462dd5336e5abf83c5d8_02941eef3187dddf3d3b83462e1dfcf6&"
    ));
    asked(&request);
    keys.root = String::new();
    assert_eq!(Alipay::new(&keys).unwrap_err(), Error::BadKey("root"));
    // Cut off or changed anywhere: refused or read, but no harm.
    keys.root = ROOTS.to_owned();
    let lines: Vec<&str> = CERTIFICATE.lines().collect();
    for cut in 0..lines.len() - 1 {
        keys.certificate = lines[..cut].join("\n");
        if cut > 0 {
            assert!(Alipay::new(&keys).is_err(), "{cut}");
        }
    }
    for (at, letter) in CERTIFICATE.char_indices().skip(28) {
        if letter != 'A' {
            let mut changed = CERTIFICATE.to_owned();
            changed.replace_range(at..=at, "A");
            keys.certificate = changed;
            let _ = Alipay::new(&keys);
        }
    }
}

#[test]
fn an_order_for_every_way() {
    let alipay = alipay();
    let mut order = order(8_888, "CNY");
    order.until = Some("2026-12-22T12:00:00Z".parse().unwrap());
    let open = ready(alipay.collect(&order, &Way::Web, &call()).unwrap());
    let form = open
        .strip_prefix("https://openapi.alipay.com/gateway.do?")
        .unwrap();
    let (method, content) = checked(form);
    assert_eq!(method, "alipay.trade.page.pay");
    assert_eq!(
        content,
        json!({"out_trade_no": "ORDER_1001", "total_amount": "88.88", "subject": "Two chairs  a table",
            "time_expire": "2026-12-22 20:00:00", "product_code": "FAST_INSTANT_TRADE_PAY"})
    );
    let all = fields(form);
    let value = |name: &str| all.iter().find(|f| f.0 == name).unwrap().1.clone();
    assert_eq!(value("notify_url"), "https://shop.example/notify");
    assert_eq!(
        value("return_url"),
        "https://shop.example/back?order=1001&a=b"
    );

    let phone = Way::Phone { ip: String::new() };
    let open = ready(alipay.collect(&order, &phone, &call()).unwrap());
    assert_eq!(
        checked(open.split_once('?').unwrap().1).0,
        "alipay.trade.wap.pay"
    );
    let hand = ready(alipay.collect(&order, &Way::App, &call()).unwrap());
    assert_eq!(checked(&hand).0, "alipay.trade.app.pay");

    let request = sent(alipay.collect(&order, &Way::Scan, &call()).unwrap());
    assert_eq!(asked(&request).0, "alipay.trade.precreate");
    let said = signed(
        "alipay.trade.precreate",
        r#"{"code":"10000","msg":"Success","out_trade_no":"ORDER_1001","qr_code":"https:\/\/qr.alipay.com\/bavh4wjlxf12tper3a"}"#,
    );
    let Answer::Done(start) = alipay.collected(&order, &Way::Scan, &said, &call()) else {
        panic!()
    };
    assert_eq!(
        start.go,
        Go::Show("https://qr.alipay.com/bavh4wjlxf12tper3a".to_owned())
    );

    let inside = |payer: &str| {
        let way = Way::Inside {
            payer: payer.to_owned(),
        };
        asked(&sent(alipay.collect(&order, &way, &call()).unwrap())).1
    };
    assert_eq!(inside("2088102146225135")["buyer_id"], "2088102146225135");
    assert_eq!(
        inside("074a1CcTG1LelxK")["buyer_open_id"],
        "074a1CcTG1LelxK"
    );

    let shown = Way::Shown {
        code: "28763443825664394".to_owned(),
    };
    let request = sent(alipay.collect(&order, &shown, &call()).unwrap());
    let (method, content) = asked(&request);
    assert_eq!(method, "alipay.trade.pay");
    assert_eq!(content["auth_code"], "28763443825664394");
    let done = |content: &str| {
        let said = signed("alipay.trade.pay", content);
        match alipay.collected(&order, &shown, &said, &call()) {
            Answer::Done(start) => match start.go {
                Go::Done(payment) => payment,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
    };
    let paid = done(
        r#"{"code":"10000","msg":"Success","trade_no":"2013112011001004330000121536","out_trade_no":"ORDER_1001","total_amount":"88.88","gmt_payment":"2026-12-22 18:00:01"}"#,
    );
    assert_eq!((paid.state, paid.amount), (State::Paid, Some(8_888)));
    // The customer has to type in something first.
    let wait = done(
        r#"{"code":"10003","msg":"order success pay inprocess","trade_no":"2013","out_trade_no":"ORDER_1001"}"#,
    );
    assert_eq!(wait.state, State::Moving);
}

#[test]
fn how_far_a_payment_is() {
    let alipay = alipay();
    let request = alipay.find(&number("ORDER_1001"), &call()).unwrap();
    assert_eq!(
        asked(&request),
        (
            "alipay.trade.query".to_owned(),
            json!({"out_trade_no": "ORDER_1001"})
        )
    );
    let state = |status: &str, more: &str| {
        let content = format!(
            r#"{{"code":"10000","msg":"Success","trade_no":"2013","out_trade_no":"ORDER_1001","buyer_user_id":"2088101117955611","trade_status":"{status}","total_amount":"88.88"{more}}}"#
        );
        match alipay.found(&signed("alipay.trade.query", &content)) {
            Answer::Done(payment) => payment,
            other => panic!("{other:?}"),
        }
    };
    let time = r#","send_pay_date":"2026-12-22 18:00:01""#;
    assert_eq!(state("WAIT_BUYER_PAY", "").state, State::Open);
    let paid = state("TRADE_SUCCESS", time);
    assert_eq!((paid.state, paid.amount), (State::Paid, Some(8_888)));
    assert_eq!(paid.at, Some("2026-12-22T10:00:01Z".parse().unwrap()));
    assert_eq!(paid.payer, "2088101117955611");
    assert_eq!(state("TRADE_FINISHED", time).state, State::Paid);
    assert_eq!(state("TRADE_CLOSED", "").state, State::Closed);
    // Closed because all of it was paid back.
    let back = state("TRADE_CLOSED", time);
    assert_eq!((back.state, back.refunded), (State::Paid, Some(8_888)));
}

#[test]
fn what_is_refused_and_what_is_not_known() {
    let alipay = alipay();
    let said = |code: &str, detail: &str| {
        let content =
            format!(r#"{{"code":"{code}","msg":"x","sub_code":"{detail}","sub_msg":"y"}}"#);
        alipay.found(&signed("alipay.trade.query", &content))
    };
    for (code, detail, why) in [
        ("40004", "ACQ.TRADE_NOT_EXIST", Why::NotFound),
        ("40004", "ACQ.TRADE_HAS_SUCCESS", Why::Used),
        ("40004", "ACQ.BUYER_BALANCE_NOT_ENOUGH", Why::Declined),
        ("40004", "ACQ.SELLER_BALANCE_NOT_ENOUGH", Why::Funds),
        ("40004", "PAYER_BALANCE_NOT_ENOUGH", Why::Funds),
        ("40002", "isv.invalid-signature", Why::Rights),
        ("40006", "isv.insufficient-isv-permissions", Why::Rights),
        ("40004", "ACQ.INVALID_PARAMETER", Why::Wrong),
    ] {
        match said(code, detail) {
            Answer::Refused(found, said) => {
                assert_eq!((found, said.code.as_str()), (why, detail));
            }
            other => panic!("{detail}: {other:?}"),
        }
    }
    for (code, detail) in [("20000", "isp.unknow-error"), ("40004", "ACQ.SYSTEM_ERROR")] {
        assert!(matches!(said(code, detail), Answer::Unknown(_)), "{detail}");
    }
    for (status, text) in [(200, "<html>"), (502, ""), (200, "{}"), (200, "[1]")] {
        assert!(matches!(
            alipay.found(&answer(status, text)),
            Answer::Unknown(_)
        ));
    }
}

#[test]
fn paid_back() {
    let alipay = alipay();
    let back = Back {
        number: "BACK_1".to_owned(),
        payment: number("ORDER_1001"),
        amount: 4_000,
        paid: 8_888,
        currency: "CNY".to_owned(),
        reason: "Broken".to_owned(),
        notify: String::new(),
    };
    let (method, content) = asked(&alipay.refund(&back, &call()).unwrap());
    assert_eq!(method, "alipay.trade.refund");
    assert_eq!(
        content,
        json!({"out_trade_no": "ORDER_1001", "out_request_no": "BACK_1", "refund_amount": "40.00", "refund_reason": "Broken"})
    );
    let read = |method: &str, content: &str| alipay.refunded("BACK_1", &signed(method, content));
    let done = read(
        "alipay.trade.refund",
        r#"{"code":"10000","msg":"Success","trade_no":"2013","out_trade_no":"ORDER_1001","fund_change":"Y","refund_fee":"40.00"}"#,
    );
    assert!(matches!(done, Answer::Done(r) if r.state == Sent::Done && r.amount.is_none()));
    let again = read(
        "alipay.trade.refund",
        r#"{"code":"10000","msg":"Success","trade_no":"2013","out_trade_no":"ORDER_1001","fund_change":"N","refund_fee":"40.00"}"#,
    );
    assert!(matches!(again, Answer::Done(r) if r.state == Sent::Moving));
    let asked = asked(
        &alipay
            .find_refund(&back.payment, &number("BACK_1"), &call())
            .unwrap(),
    );
    assert_eq!(asked.0, "alipay.trade.fastpay.refund.query");
    let method = "alipay.trade.fastpay.refund.query";
    let done = read(
        method,
        r#"{"code":"10000","msg":"Success","out_request_no":"BACK_1","out_trade_no":"ORDER_1001","trade_no":"2013","refund_amount":"40.00","total_amount":"88.88","refund_status":"REFUND_SUCCESS","gmt_refund_pay":"2026-12-22 18:00:01"}"#,
    );
    assert!(matches!(done, Answer::Done(r) if r.state == Sent::Done && r.amount == Some(4_000)));
    let often = read(
        method,
        r#"{"code":"40005","msg":"Call Limited","sub_code":"isv.app-call-limited"}"#,
    );
    assert!(matches!(often, Answer::Unknown(_)));
    let none = read(method, r#"{"code":"10000","msg":"Success"}"#);
    assert!(matches!(none, Answer::Refused(Why::NotFound, _)));
}

#[test]
fn money_for_somebody() {
    let mut keys = keys();
    let mut pay = Pay {
        number: "PAY1".to_owned(),
        amount: 1_250,
        currency: "CNY".to_owned(),
        to: "abc@example.com".to_owned(),
        title: "Commission".to_owned(),
        ..Pay::default()
    };
    // Only apps with certificates may.
    let without = alipay().pay_out(&pay, &call());
    assert_eq!(without.unwrap_err(), Error::BadKey("certificate"));
    keys.certificate = CERTIFICATE.to_owned();
    keys.root = ROOTS.to_owned();
    let alipay = Alipay::new(&keys).unwrap();
    let nameless = alipay.pay_out(&pay, &call());
    assert_eq!(nameless.unwrap_err(), Error::BadField("name"));
    pay.name = "张三".to_owned();
    let (method, content) = asked(&alipay.pay_out(&pay, &call()).unwrap());
    assert_eq!(method, "alipay.fund.trans.uni.transfer");
    assert_eq!(
        content["payee_info"],
        json!({"identity": "abc@example.com", "identity_type": "ALIPAY_LOGON_ID", "name": "张三"})
    );
    let said = signed(
        "alipay.fund.trans.uni.transfer",
        r#"{"code":"10000","msg":"Success","out_biz_no":"PAY1","order_id":"20190801110070000006380000250621","pay_fund_order_id":"2019","status":"SUCCESS","trans_date":"2026-12-22 18:00:01"}"#,
    );
    let Answer::Done(payout) = alipay.paid_out(&said) else {
        panic!()
    };
    assert_eq!(payout.state, Sent::Done);
    assert_eq!(payout.at, Some("2026-12-22T10:00:01Z".parse().unwrap()));
    let (method, content) = asked(&alipay.find_payout(&number("PAY1"), &call()).unwrap());
    assert_eq!(method, "alipay.fund.trans.common.query");
    assert_eq!(content["biz_scene"], "DIRECT_TRANSFER");
}

#[test]
fn again_and_again() {
    let alipay = alipay();
    let agree = Agree {
        number: "SUB1".to_owned(),
        title: "Tea".to_owned(),
        most: 3_000,
        currency: "CNY".to_owned(),
        every: Every::Months(1),
        first: "2027-01-28".parse().unwrap(),
        notify: "https://shop.example/notify".to_owned(),
        back: String::new(),
    };
    let phone = Way::Phone { ip: String::new() };
    let open = ready(alipay.agree(&agree, &phone, &call()).unwrap());
    let (start, form) = open.split_once("&sign_params=").unwrap();
    assert!(start.starts_with("alipays://platformapi/startapp?appId=60000157"));
    let form = &fields(&format!("x={form}"))[0].1;
    let (method, content) = checked(form);
    assert_eq!(method, "alipay.user.agreement.page.sign");
    assert_eq!(
        content["period_rule_params"],
        json!({"period_type": "MONTH", "period": "1", "execute_time": "2027-01-28", "single_amount": "30.00"})
    );
    let late = Agree {
        first: "2027-01-29".parse().unwrap(),
        ..agree
    };
    let late = alipay.agree(&late, &Way::Web, &call());
    assert_eq!(late.unwrap_err(), Error::BadField("first"));

    let (_, content) = asked(&alipay.find_agreement(&number("SUB1"), &call()).unwrap());
    assert_eq!(content["external_agreement_no"], "SUB1");
    let said = signed(
        "alipay.user.agreement.query",
        r#"{"code":"10000","msg":"Success","agreement_no":"20170322450983769228","external_agreement_no":"SUB1","status":"NORMAL","sign_time":"2026-12-22 18:00:01"}"#,
    );
    let Answer::Done(agreement) = alipay.agreement(&said) else {
        panic!()
    };
    assert!(agreement.valid);
    let request = alipay
        .charge(&order(2_500, "CNY"), &agreement.id, &call())
        .unwrap();
    let (method, content) = asked(&request);
    assert_eq!(method, "alipay.trade.pay");
    assert_eq!(
        content["agreement_params"]["agreement_no"],
        "20170322450983769228"
    );
    assert_eq!(content["product_code"], "CYCLE_PAY_AUTH");

    let mut keys = keys();
    keys.contract = AlipayContract::default();
    let without = Alipay::new(&keys).unwrap();
    let none = without.find_agreement(&number("SUB1"), &call());
    assert_eq!(none.unwrap_err(), Error::NotOffered("agreement"));
}

#[test]
fn what_they_send() {
    let alipay = alipay();
    let mut fields = vec![
        ("app_id", "2014072300007148"),
        ("notify_type", "trade_status_sync"),
        ("notify_id", "ac05099524730693a8b330c5ecf72da9786"),
        ("notify_time", "2026-12-22 18:00:05"),
        ("sign_type", "RSA2"),
        ("charset", "utf-8"),
        ("subject", "语雀空间 500 & 100% + 1"),
        ("body", ""),
        ("out_trade_no", "ORDER_1001"),
        ("trade_no", "2013112011001004330000121536"),
        ("trade_status", "TRADE_SUCCESS"),
        ("total_amount", "88.88"),
        ("gmt_payment", "2026-12-22 18:00:01"),
    ];
    let request = message(&fields);
    let event = alipay.event(&request, now()).unwrap();
    assert_eq!(event.id, "ac05099524730693a8b330c5ecf72da9786");
    match event.what {
        What::Payment(p) => assert_eq!((p.state, p.amount), (State::Paid, Some(8_888))),
        other => panic!("{other:?}"),
    }
    let mut changed = request;
    let text = body(&changed).replace("88%2E88", "88%2E89");
    *changed.body_mut() = text.into_bytes();
    assert_eq!(
        alipay.event(&changed, now()).unwrap_err(),
        Error::BadSignature
    );
    fields[0].1 = "2014072300007149";
    assert_eq!(
        alipay.event(&message(&fields), now()).unwrap_err(),
        Error::NotOurs
    );
    let event = alipay
        .event(
            &message(&[
                ("app_id", "2014072300007148"),
                ("notify_type", "dut_user_sign"),
                ("agreement_no", "2017"),
                ("external_agreement_no", "SUB1"),
                ("status", "NORMAL"),
                ("sign_time", "2026-12-22 18:00:01"),
            ]),
            now(),
        )
        .unwrap();
    assert!(matches!(event.what, What::Agreement(a) if a.valid && a.id == "2017"));
    let payout = message(&[
        ("app_id", "2014072300007148"),
        ("msg_method", "alipay.fund.trans.order.changed"),
        ("notify_id", "2020"),
        (
            "biz_content",
            r#"{"action_type":"FINISH","order_id":"20190624110075000006530000014566","out_biz_no":"PAY1","status":"SUCCESS","trans_amount":"32.00","pay_date":"2026-12-22 18:00:01"}"#,
        ),
    ]);
    let event = alipay.event(&payout, now()).unwrap();
    assert!(matches!(event.what, What::Payout(p) if p.amount == Some(3_200)));
    for bad in ["%", "a=%zz", "a=%FF", "", "sign=x"] {
        assert!(alipay.event(&Request::new(bad.into()), now()).is_err());
    }
    assert_eq!(alipay.heard(true).body(), b"success");
    assert_eq!(alipay.heard(false).body(), b"fail");
}

/// A ZIP file as they make it: names and content in GBK.
fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    for (name, text) in files {
        let name = encoding_rs::GBK.encode(name).0;
        let text = encoding_rs::GBK.encode(text).0;
        let mut packer =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(6));
        packer.write_all(&text).unwrap();
        let packed = packer.finish().unwrap();
        let at = u32::try_from(out.len()).unwrap();
        let mut head = vec![20, 0, 8, 0, 8, 0, 0, 0, 0, 0];
        let mut sum = flate2::Crc::new();
        sum.update(&text);
        head.extend_from_slice(&sum.sum().to_le_bytes());
        for long in [packed.len(), text.len()] {
            head.extend_from_slice(&u32::try_from(long).unwrap().to_le_bytes());
        }
        head.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        head.extend_from_slice(&[0, 0]);
        // Before the file the sizes are not known yet: they stand behind it.
        out.extend_from_slice(b"PK\x03\x04");
        let mut first = head.clone();
        first[10..22].fill(0);
        out.extend_from_slice(&first);
        out.extend_from_slice(&name);
        out.extend_from_slice(&packed);
        list.extend_from_slice(b"PK\x01\x02\x14\x00");
        list.extend_from_slice(&head);
        list.extend_from_slice(&[0; 10]);
        list.extend_from_slice(&at.to_le_bytes());
        list.extend_from_slice(&name);
    }
    let count = u16::try_from(files.len()).unwrap().to_le_bytes();
    let from = u32::try_from(out.len()).unwrap().to_le_bytes();
    let long = u32::try_from(list.len()).unwrap().to_le_bytes();
    out.extend_from_slice(&list);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    for part in [&count[..], &count, &long, &from, &[0, 0]] {
        out.extend_from_slice(part);
    }
    out
}

#[test]
fn the_statement_of_a_day() {
    let alipay = alipay();
    let step = alipay.bill("2026-12-21".parse().unwrap(), &call()).unwrap();
    assert_eq!(
        asked(&step.request).1,
        json!({"bill_type": "trade", "bill_date": "2026-12-21"})
    );
    let said = signed(
        "alipay.data.dataservice.bill.downloadurl.query",
        r#"{"code":"10000","msg":"Success","bill_download_url":"http://dwbillcenter.alipay.com/downloadBillFile.resource?bizType=X&fileId=Y"}"#,
    );
    let most = 1_000_000;
    let Answer::Done(part) = alipay.billed(&step, &said, most, &call()) else {
        panic!()
    };
    let step = part.next.unwrap();
    assert_eq!(step.request.uri().host(), Some("dwbillcenter.alipay.com"));
    let lines = "#支付宝业务明细查询\r\n#账号：[20889110064848140156]\r\n#----------业务明细列表----------\r\n\
支付宝交易号,商户订单号,业务类型,商品名称,创建时间,完成时间,门店编号,门店名称,操作员,终端号,对方账户,订单金额（元）,商家实收（元）,支付宝红包（元）,集分宝（元）,支付宝优惠（元）,商家优惠（元）,券核销金额（元）,券名称,商家红包消费金额（元）,卡消费金额（元）,退款批次号/请求号,服务费（元）,分润（元）,备注\r\n\
20131\t,ORDER_1001\t,交易   ,Two chairs, a table ,2026-12-21 10:00:00,2026-12-21 10:00:05,,,,,张*(a**@b.com),88.88,88.88,0.00,0.00,0.00,0.00,0.00,,0.00,0.00,,-0.53,0.00,\r\n\
20131\t,ORDER_1001\t,退款   ,Chairs ,2026-12-21 10:00:00,2026-12-21 11:00:05,,,,,张*(a**@b.com),-40.00,-40.00,0.00,0.00,0.00,0.00,0.00,,0.00,0.00,BACK_1,0.24,0.00,\r\n\
#----------业务明细列表结束----------\r\n#导出时间：[2026-12-22 09:00:00]\r\n";
    let sums = "#支付宝业务汇总查询\r\n门店编号,门店名称,交易订单总笔数\r\n合计,,2\r\n";
    let file = zip(&[
        ("20889_20261221_业务明细(汇总).csv", sums),
        ("20889_20261221_业务明细.csv", lines),
    ]);
    let mut got = answer(200, "");
    *got.body_mut() = file.clone();
    let Answer::Done(part) = alipay.billed(&step, &got, most, &call()) else {
        panic!()
    };
    assert!(part.next.is_none());
    let rows: Vec<_> = part
        .rows
        .iter()
        .map(|r| (r.kind, r.number.as_str(), r.amount, r.fee, r.title.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                Kind::Payment,
                "ORDER_1001",
                8_888,
                53,
                "Two chairs, a table"
            ),
            (Kind::Refund, "BACK_1", -4_000, -24, "Chairs"),
        ]
    );
    let small = alipay.billed(&step, &got, 500, &call());
    assert!(matches!(small, Answer::Unknown(s) if s.code == "too_large"));
    // Cut off or changed anywhere: never other lines than these.
    for cut in 0..file.len() {
        *got.body_mut() = file[..cut].to_vec();
        assert!(matches!(
            alipay.billed(&step, &got, most, &call()),
            Answer::Unknown(_)
        ));
    }
    for at in 0..file.len() {
        let mut broken = file.clone();
        broken[at] ^= 0xff;
        *got.body_mut() = broken;
        if let Answer::Done(broken) = alipay.billed(&step, &got, most, &call()) {
            assert_eq!(broken.rows, part.rows, "{at}");
        }
    }
}
