use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http::{Request, Response};
use payments::{
    Answer, Back, Collect, Error, Go, Kind, Order, Pay, Provider, Sent, State, Way, WeChat,
    WeChatKeys, What, Why,
};
use serde_json::{Value, json};

use crate::both::{answer, body, call, head, now, number, order, pairs};

const SECRET: &str = "0123456789abcdef0123456789abcdef";
const THEIRS: &str = "PUB_KEY_ID_0116";

fn keys() -> WeChatKeys {
    WeChatKeys {
        merchant: "1900000001".to_owned(),
        app: "wxd678efh567hg6787".to_owned(),
        key: pairs().0.private.clone(),
        serial: "3775B6A45ACD588826D15E583A95F5DD".to_owned(),
        secret: SECRET.to_owned(),
        theirs: vec![(THEIRS.to_owned(), pairs().1.public.clone())],
    }
}

fn wechat() -> WeChat {
    WeChat::new(&keys()).unwrap()
}

/// Signed by them, at a time.
fn signed(status: u16, text: &str) -> Response<Vec<u8>> {
    let mut out = answer(status, text);
    let at = now().as_second().to_string();
    let signature = pairs().1.sign(&format!("{at}\nnonce\n{text}\n"));
    for (name, value) in [
        ("wechatpay-timestamp", at.as_str()),
        ("wechatpay-nonce", "nonce"),
        ("wechatpay-signature", &signature),
        ("wechatpay-serial", THEIRS),
        ("request-id", "08F78BB5AF0610D302"),
    ] {
        out.headers_mut().insert(name, value.parse().unwrap());
    }
    out
}

/// A message from them, sealed and signed.
fn message(kind: &str, content: &Value) -> Request<Vec<u8>> {
    let key = UnboundKey::new(&AES_256_GCM, SECRET.as_bytes()).unwrap();
    let nonce = Nonce::try_assume_unique_for_key(b"fdasflkja484").unwrap();
    let mut sealed = content.to_string().into_bytes();
    LessSafeKey::new(key)
        .seal_in_place_append_tag(nonce, Aad::from(b"transaction"), &mut sealed)
        .unwrap();
    let text = json!({
        "id": "EV-2018022511223320873",
        "create_time": "2015-05-20T13:29:35+08:00",
        "resource_type": "encrypt-resource",
        "event_type": kind,
        "summary": "x",
        "resource": {"original_type": "transaction", "algorithm": "AEAD_AES_256_GCM",
            "ciphertext": STANDARD.encode(sealed), "associated_data": "transaction", "nonce": "fdasflkja484"},
    })
    .to_string();
    let (parts, content) = signed(200, &text).into_parts();
    let mut out = Request::new(content);
    *out.headers_mut() = parts.headers;
    out
}

fn sent(collect: Collect) -> Request<Vec<u8>> {
    match collect {
        Collect::Send(request) => request,
        Collect::Ready(start) => panic!("{start:?}"),
    }
}

/// What a request says, once its signature is right.
fn checked(request: &Request<Vec<u8>>) -> Value {
    let who = head(request, "authorization");
    let who = who.strip_prefix("WECHATPAY2-SHA256-RSA2048 ").unwrap();
    let field = |name: &str| {
        let from = who.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        who[from..].split('"').next().unwrap()
    };
    assert_eq!(field("mchid"), "1900000001");
    assert_eq!(field("serial_no"), "3775B6A45ACD588826D15E583A95F5DD");
    let message = format!(
        "{}\n{}\n{}\n{}\n{}\n",
        request.method(),
        request.uri().path_and_query().unwrap(),
        field("timestamp"),
        field("nonce_str"),
        body(request)
    );
    assert!(pairs().0.signed(&message, field("signature")));
    assert_eq!(request.uri().host(), Some("api.mch.weixin.qq.com"));
    serde_json::from_slice(request.body()).unwrap_or(Value::Null)
}

#[test]
fn only_what_they_signed_is_believed() {
    let wechat = wechat();
    let order = order(1, "CNY");
    let text = r#"{"code_url":"weixin://wxpay/bizpayurl?pr=JyC91EIz1"}"#;
    let mut said = signed(200, text);
    let Answer::Done(start) = wechat.collected(&order, &Way::Scan, &said, &call()) else {
        panic!()
    };
    let shown = "weixin://wxpay/bizpayurl?pr=JyC91EIz1".to_owned();
    assert_eq!(start.go, Go::Show(shown));
    // One letter more, and a key we do not know.
    said.body_mut().push(b' ');
    let mut other = signed(200, text);
    other
        .headers_mut()
        .insert("wechatpay-serial", "OTHER".parse().unwrap());
    for said in [said, other] {
        let started = wechat.collected(&order, &Way::Scan, &said, &call());
        assert!(matches!(started, Answer::Unknown(s) if s.code == "bad_signature"));
    }
}

#[test]
fn an_order_for_every_way() {
    let wechat = wechat();
    let mut order = order(888, "CNY");
    order.until = Some("2026-12-22T12:00:00Z".parse().unwrap());
    let request = sent(wechat.collect(&order, &Way::Scan, &call()).unwrap());
    assert_eq!(request.uri().path(), "/v3/pay/transactions/native");
    assert_eq!(
        checked(&request),
        json!({"appid": "wxd678efh567hg6787", "mchid": "1900000001", "description": "Two chairs & a table",
            "out_trade_no": "ORDER_1001", "notify_url": "https://shop.example/notify",
            "time_expire": "2026-12-22T20:00:00+08:00", "amount": {"total": 888, "currency": "CNY"}})
    );

    let inside = Way::Inside {
        payer: "oUpF8uMuAJO_M2pxb1Q9zNjWeS6o".to_owned(),
    };
    let request = sent(wechat.collect(&order, &inside, &call()).unwrap());
    assert_eq!(request.uri().path(), "/v3/pay/transactions/jsapi");
    assert_eq!(
        checked(&request)["payer"]["openid"],
        "oUpF8uMuAJO_M2pxb1Q9zNjWeS6o"
    );
    let prepaid = signed(
        200,
        r#"{"prepay_id":"wx201410272009395522657a690389285100"}"#,
    );
    let hand = |way: &Way| match wechat.collected(&order, way, &prepaid, &call()) {
        Answer::Done(start) => match start.go {
            Go::Hand(text) => serde_json::from_str::<Value>(&text).unwrap(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let given = hand(&inside);
    let random = call().random;
    let at = now().as_second();
    assert_eq!(
        given["package"],
        "prepay_id=wx201410272009395522657a690389285100"
    );
    let message = format!(
        "wxd678efh567hg6787\n{at}\n{random}\nprepay_id=wx201410272009395522657a690389285100\n"
    );
    assert!(
        pairs()
            .0
            .signed(&message, given["paySign"].as_str().unwrap())
    );

    let request = sent(wechat.collect(&order, &Way::App, &call()).unwrap());
    assert_eq!(request.uri().path(), "/v3/pay/transactions/app");
    let given = hand(&Way::App);
    let message =
        format!("wxd678efh567hg6787\n{at}\n{random}\nwx201410272009395522657a690389285100\n");
    assert!(pairs().0.signed(&message, given["sign"].as_str().unwrap()));
    assert_eq!(given["partnerId"], "1900000001");

    let phone = Way::Phone {
        ip: "14.23.150.211".to_owned(),
    };
    let request = sent(wechat.collect(&order, &phone, &call()).unwrap());
    assert_eq!(request.uri().path(), "/v3/pay/transactions/h5");
    assert_eq!(
        checked(&request)["scene_info"]["payer_client_ip"],
        "14.23.150.211"
    );
    let said = signed(
        200,
        r#"{"h5_url":"https://wx.tenpay.com/cgi-bin/mmpayweb-bin/checkmweb?prepay_id=wx2&package=1"}"#,
    );
    let Answer::Done(start) = wechat.collected(&order, &phone, &said, &call()) else {
        panic!()
    };
    assert_eq!(
        start.go,
        Go::Open("https://wx.tenpay.com/cgi-bin/mmpayweb-bin/checkmweb?prepay_id=wx2&package=1&redirect_url=https%3A%2F%2Fshop.example%2Fback%3Forder%3D1001%26a%3Db".to_owned())
    );
}

#[test]
fn what_cannot_be_asked() {
    let wechat = wechat();
    let bad = |order: Order, way: &Way| wechat.collect(&order, way, &call()).unwrap_err();
    assert_eq!(
        bad(order(1, "EUR"), &Way::Scan),
        Error::BadField("currency")
    );
    assert_eq!(bad(order(0, "CNY"), &Way::Scan), Error::BadField("amount"));
    assert_eq!(bad(order(1, "CNY"), &Way::Web), Error::NotOffered("web"));
    let with = |change: fn(&mut Order)| {
        let mut order = order(1, "CNY");
        change(&mut order);
        order
    };
    let slash = with(|o| o.number = "1/../../x".to_owned());
    assert_eq!(bad(slash, &Way::Scan), Error::BadField("number"));
    let short = with(|o| o.number = "12345".to_owned());
    assert_eq!(bad(short, &Way::Scan), Error::BadField("number"));
    let open = with(|o| o.notify = "http://shop.example".to_owned());
    assert_eq!(bad(open, &Way::Scan), Error::BadField("notify"));
    let mut call = call();
    call.random = "a\"b".to_owned();
    assert_eq!(
        wechat.find(&number("ORDER_1001"), &call).unwrap_err(),
        Error::BadField("random")
    );
}

#[test]
fn wrong_keys() {
    let bad = |change: fn(&mut WeChatKeys)| {
        let mut keys = keys();
        change(&mut keys);
        WeChat::new(&keys).unwrap_err()
    };
    assert_eq!(bad(|k| k.merchant.clear()), Error::BadKey("merchant"));
    assert_eq!(bad(|k| k.key = "MIIE".to_owned()), Error::BadKey("key"));
    assert_eq!(
        bad(|k| k.secret = "short".to_owned()),
        Error::BadKey("secret")
    );
    assert_eq!(bad(|k| k.theirs.clear()), Error::BadKey("theirs"));
    assert_eq!(
        bad(|k| k.theirs[0].1 = "bm8ga2V5".to_owned()),
        Error::BadKey("theirs")
    );
    assert_eq!(format!("{:?}", wechat()), "WeChat(1900000001)");
}

const PAID: &str = r#"{"amount":{"currency":"CNY","payer_currency":"CNY","payer_total":100,"total":100},"appid":"wxd678efh567hg6787","attach":"","bank_type":"OTHERS","mchid":"1900000001","out_trade_no":"ORDER_1001","payer":{"openid":"oUpF8uMuAJO_M2pxb1Q9zNjWeS6o"},"promotion_detail":[],"success_time":"2018-06-08T10:34:56+08:00","trade_state":"SUCCESS","trade_state_desc":"支付成功","trade_type":"JSAPI","transaction_id":"1217752501201407033233368018"}"#;

#[test]
fn how_far_a_payment_is() {
    let wechat = wechat();
    let request = wechat.find(&number("ORDER_1001"), &call()).unwrap();
    checked(&request);
    assert_eq!(
        request.uri().path_and_query().unwrap(),
        "/v3/pay/transactions/out-trade-no/ORDER_1001?mchid=1900000001"
    );
    let Answer::Done(payment) = wechat.found(&signed(200, PAID)) else {
        panic!()
    };
    assert_eq!(payment.state, State::Paid);
    assert_eq!(payment.amount, Some(100));
    assert_eq!(payment.number, "ORDER_1001");
    assert_eq!(payment.id, "1217752501201407033233368018");
    assert_eq!(payment.payer, "oUpF8uMuAJO_M2pxb1Q9zNjWeS6o");
    assert_eq!(payment.at, Some("2018-06-08T02:34:56Z".parse().unwrap()));
    assert!(payment.settles(&order(100, "CNY")));
    assert!(!payment.settles(&order(101, "CNY")));
    let open = payments::Payment {
        state: State::Open,
        ..payment
    };
    assert!(!open.settles(&order(100, "CNY")));
    for (code, state) in [
        ("REFUND", State::Paid),
        ("NOTPAY", State::Open),
        ("USERPAYING", State::Moving),
        ("CLOSED", State::Closed),
        ("REVOKED", State::Closed),
        ("PAYERROR", State::Closed),
    ] {
        let text = PAID.replace("SUCCESS", code);
        let Answer::Done(payment) = wechat.found(&signed(200, &text)) else {
            panic!()
        };
        assert_eq!(payment.state, state, "{code}");
    }
    // A state nobody has heard of yet is not taken for one we know.
    let new = wechat.found(&signed(200, &PAID.replace("SUCCESS", "NEW")));
    assert!(matches!(new, Answer::Unknown(s) if s.code == "damaged"));
    // Not signed by them.
    assert!(
        matches!(wechat.found(&answer(200, PAID)), Answer::Unknown(s) if s.code == "bad_signature")
    );
}

#[test]
fn what_is_refused_and_what_is_not_known() {
    let wechat = wechat();
    let said = |status, code: &str| {
        let body = format!(r#"{{"code":"{code}","message":"x"}}"#);
        wechat.refunded("BACK_1", &answer(status, &body))
    };
    for (status, code, why) in [
        (404, "RESOURCE_NOT_EXISTS", Why::NotFound),
        (404, "ORDER_NOT_EXIST", Why::NotFound),
        (403, "OUT_TRADE_NO_USED", Why::Used),
        (403, "NOT_ENOUGH", Why::Funds),
        (401, "SIGN_ERROR", Why::Rights),
        (403, "NO_AUTH", Why::Rights),
        (400, "PARAM_ERROR", Why::Wrong),
        (400, "INVALID_REQUEST", Why::Wrong),
    ] {
        match said(status, code) {
            Answer::Refused(found, said) => assert_eq!((found, said.code.as_str()), (why, code)),
            other => panic!("{code}: {other:?}"),
        }
    }
    for (status, code) in [
        (500, "SYSTEM_ERROR"),
        (429, "FREQUENCY_LIMIT_EXCEED"),
        (502, "BANK_ERROR"),
        (202, "USERPAYING"),
    ] {
        assert!(matches!(said(status, code), Answer::Unknown(_)), "{code}");
    }
    // Something between us and them.
    let page = wechat.refunded("BACK_1", &answer(502, "<html>"));
    assert!(matches!(page, Answer::Unknown(s) if s.code == "damaged"));
}

#[test]
fn closed_and_paid_back() {
    let wechat = wechat();
    let request = wechat.close(&number("ORDER_1001"), &call()).unwrap();
    assert_eq!(checked(&request), json!({"mchid": "1900000001"}));
    assert_eq!(wechat.closed(&signed(204, "")), Answer::Done(()));

    let back = Back {
        number: "BACK_1".to_owned(),
        payment: number("ORDER_1001"),
        amount: 40,
        paid: 100,
        currency: "CNY".to_owned(),
        // 81 bytes: the last letter does not fit whole.
        reason: "退".repeat(27),
        notify: String::new(),
    };
    let request = wechat.refund(&back, &call()).unwrap();
    assert_eq!(request.uri().path(), "/v3/refund/domestic/refunds");
    assert_eq!(
        checked(&request),
        json!({"out_trade_no": "ORDER_1001", "out_refund_no": "BACK_1", "reason": "退".repeat(26),
            "amount": {"refund": 40, "total": 100, "currency": "CNY"}})
    );
    let more = Back {
        amount: 101,
        ..back.clone()
    };
    assert_eq!(
        wechat.refund(&more, &call()).unwrap_err(),
        Error::BadField("amount")
    );
    let said = r#"{"refund_id":"50000000382019052709732678859","out_refund_no":"BACK_1","transaction_id":"1217752501201407033233368018","out_trade_no":"ORDER_1001","channel":"ORIGINAL","create_time":"2020-12-01T16:18:12+08:00","status":"PROCESSING","amount":{"total":100,"refund":40,"currency":"CNY"}}"#;
    let Answer::Done(refund) = wechat.refunded("BACK_1", &signed(200, said)) else {
        panic!()
    };
    assert_eq!((refund.state, refund.amount), (Sent::Moving, Some(40)));
    assert_eq!(refund.payment.number, "ORDER_1001");
    // The card does not take it: the money is not ours again, and somebody has to act.
    let stuck = said.replace("PROCESSING", "ABNORMAL");
    let stuck = wechat.refunded("BACK_1", &signed(200, &stuck));
    assert!(matches!(stuck, Answer::Done(r) if r.state == Sent::Waiting && r.failure.is_some()));
    let other = wechat.refunded("BACK_2", &signed(200, said));
    assert!(matches!(other, Answer::Unknown(_)));
    let request = wechat
        .find_refund(&back.payment, &number("BACK_1"), &call())
        .unwrap();
    assert_eq!(request.uri().path(), "/v3/refund/domestic/refunds/BACK_1");
    checked(&request);
}

#[test]
fn money_for_somebody() {
    let wechat = wechat();
    let mut pay = Pay {
        number: "PAY1001".to_owned(),
        amount: 200_000,
        currency: "CNY".to_owned(),
        to: "o-MYE42l80oelYMDE34nYD456Xoy".to_owned(),
        title: "Commission of November".to_owned(),
        scene: "1005".to_owned(),
        facts: vec![
            ("岗位类型".to_owned(), "销售".to_owned()),
            ("报酬说明".to_owned(), "十一月佣金".to_owned()),
        ],
        ..Pay::default()
    };
    assert_eq!(
        wechat.pay_out(&pay, &call()).unwrap_err(),
        Error::BadField("name")
    );
    pay.name = "张三".to_owned();
    let request = wechat.pay_out(&pay, &call()).unwrap();
    assert_eq!(head(&request, "wechatpay-serial"), THEIRS);
    let said = checked(&request);
    assert_eq!(
        said["transfer_scene_report_infos"][0]["info_type"],
        "岗位类型"
    );
    assert_eq!(said["transfer_amount"], 200_000);
    // Sealed for them, 256 bytes.
    let name = STANDARD
        .decode(said["user_name"].as_str().unwrap())
        .unwrap();
    assert_eq!(name.len(), 256);

    let text = r#"{"out_bill_no":"PAY1001","transfer_bill_no":"1330000071100999991182020050700019480001","create_time":"2015-05-20T13:29:35+08:00","state":"WAIT_USER_CONFIRM","package_info":"affffddafdfafddffda=="}"#;
    let Answer::Done(payout) = wechat.paid_out(&signed(200, text)) else {
        panic!()
    };
    assert_eq!(payout.state, Sent::Waiting);
    let hand: Value = serde_json::from_str(&payout.hand).unwrap();
    assert_eq!(
        hand,
        json!({"mchId": "1900000001", "appId": "wxd678efh567hg6787", "package": "affffddafdfafddffda=="})
    );
    let text = r#"{"mch_id":"1900000001","out_bill_no":"PAY1001","transfer_bill_no":"133","state":"FAIL","fail_reason":"PAYEE_ACCOUNT_ABNORMAL","transfer_amount":200000,"update_time":"2015-05-20T13:29:35+08:00"}"#;
    let Answer::Done(payout) = wechat.paid_out(&signed(200, text)) else {
        panic!()
    };
    assert_eq!(payout.state, Sent::Failed);
    assert_eq!(payout.failure.unwrap().code, "PAYEE_ACCOUNT_ABNORMAL");
}

#[test]
fn what_they_send() {
    let wechat = wechat();
    let paid: Value = serde_json::from_str(PAID).unwrap();
    let request = message("TRANSACTION.SUCCESS", &paid);
    let event = wechat.event(&request, now()).unwrap();
    assert_eq!(event.id, "EV-2018022511223320873");
    match event.what {
        What::Payment(payment) => assert_eq!(payment.amount, Some(100)),
        other => panic!("{other:?}"),
    }
    let back = json!({"mchid": "1900000001", "transaction_id": "1008450740201411110005820873",
        "out_trade_no": "ORDER_1001", "refund_id": "50200207182018070300011301001", "out_refund_no": "BACK_1",
        "refund_status": "ABNORMAL", "user_received_account": "x",
        "amount": {"total": 999, "refund": 999, "payer_total": 999, "payer_refund": 999}});
    let event = wechat
        .event(&message("REFUND.ABNORMAL", &back), now())
        .unwrap();
    match event.what {
        What::Refund(refund) => {
            assert_eq!((refund.state, refund.amount), (Sent::Waiting, Some(999)));
        }
        other => panic!("{other:?}"),
    }
    let payout = json!({"out_bill_no": "PAY1001", "transfer_bill_no": "133", "state": "SUCCESS",
        "mch_id": "1900000001", "transfer_amount": 2000, "openid": "o-", "create_time": "2015-05-20T13:29:35+08:00", "update_time": "2015-05-20T13:29:35+08:00"});
    let event = wechat.event(&message("MCHTRANSFER.BILL.FINISHED", &payout), now());
    assert!(matches!(event.unwrap().what, What::Payout(p) if p.state == Sent::Done));
    let other = wechat
        .event(&message("COUPON.USE", &json!({})), now())
        .unwrap();
    assert_eq!(other.what, What::Other("COUPON.USE".to_owned()));

    // For another shop.
    let mut theirs = paid;
    theirs["mchid"] = json!("1900000002");
    let foreign = wechat.event(&message("TRANSACTION.SUCCESS", &theirs), now());
    assert_eq!(foreign.unwrap_err(), Error::NotOurs);
    // Sent again ten minutes later, by whomever.
    let later = "2026-12-22T10:10:00Z".parse().unwrap();
    assert_eq!(wechat.event(&request, later).unwrap_err(), Error::Stale);
    // Changed on the way.
    let mut changed = request;
    let last = changed.body().len() - 2;
    changed.body_mut()[last] = b' ';
    assert_eq!(
        wechat.event(&changed, now()).unwrap_err(),
        Error::BadSignature
    );
    // What they send to try us.
    let mut probe = message("TRANSACTION.SUCCESS", &json!({}));
    let tried = "WECHATPAY/SIGNTEST/abc=".parse().unwrap();
    probe.headers_mut().insert("wechatpay-signature", tried);
    assert_eq!(
        wechat.event(&probe, now()).unwrap_err(),
        Error::BadSignature
    );

    assert_eq!(wechat.heard(true).status(), 204);
    assert_eq!(wechat.heard(false).status(), 500);
}

#[test]
fn the_statement_of_a_day() {
    let wechat = wechat();
    let day = "2026-12-21".parse().unwrap();
    let step = wechat.bill(day, &call()).unwrap();
    checked(&step.request);
    assert_eq!(
        step.request.uri().path_and_query().unwrap(),
        "/v3/bill/tradebill?bill_date=2026-12-21&bill_type=ALL"
    );
    let file = "\u{FEFF}交易时间,公众账号ID,商户号,特约商户号,设备号,微信订单号,商户订单号,用户标识,交易类型,交易状态,付款银行,货币种类,应结订单金额,代金券金额,微信退款单号,商户退款单号,退款金额,充值券退款金额,退款类型,退款状态,商品名称,商户数据包,手续费,费率,订单金额,申请退款金额,费率备注\r\n\
`2026-12-21 10:00:00,`wx1,`19,`0,`,`4200,`ORDER_1001,`oU,`JSAPI,`SUCCESS,`CMB,`CNY,`100.00,`0.00,`0,`0,`0.00,`0.00,`,`,`Two chairs,`,`0.60000,`0.60%,`100.00,`0.00,`\r\n\
`2026-12-21 11:00:00,`wx1,`19,`0,`,`4200,`ORDER_1001,`oU,`JSAPI,`REFUND,`CMB,`CNY,`0.00,`0.00,`5030,`BACK_1,`40.00,`0.00,`ORIGINAL,`SUCCESS,`Two chairs,`,`-0.24000,`0.60%,`0.00,`40.00,`\r\n\
总交易单数,应结订单总金额,退款总金额,充值券退款总金额,手续费总金额,订单总金额,申请退款总金额\r\n`2,`100.00,`40.00,`0.00,`0.36000,`100.00,`40.00\r\n";
    let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, file.as_bytes());
    let sum: String = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let said = json!({"hash_type": "SHA1", "hash_value": sum,
        "download_url": "https://api.mch.weixin.qq.com/v3/billdownload/file?token=xx"});
    let most = 1_000_000;
    let Answer::Done(part) = wechat.billed(&step, &signed(200, &said.to_string()), most, &call())
    else {
        panic!()
    };
    let step = part.next.unwrap();
    checked(&step.request);
    // The file is not signed; its sum was.
    let Answer::Done(part) = wechat.billed(&step, &answer(200, file), most, &call()) else {
        panic!()
    };
    assert!(part.next.is_none());
    let short = |r: &payments::Row| (r.kind, r.number.clone(), r.amount, r.fee);
    let rows: Vec<_> = part.rows.iter().map(short).collect();
    assert_eq!(
        rows,
        [
            (Kind::Payment, "ORDER_1001".to_owned(), 10_000, 60),
            (Kind::Refund, "BACK_1".to_owned(), -4_000, -24),
        ]
    );
    assert_eq!(part.rows[1].payment.number, "ORDER_1001");
    assert_eq!(part.rows[0].at, "2026-12-21T02:00:00Z".parse().unwrap());
    let changed = file.replace("100.00", "900.00");
    let changed = wechat.billed(&step, &answer(200, &changed), most, &call());
    assert!(matches!(changed, Answer::Unknown(s) if s.code == "damaged"));
    let small = wechat.billed(&step, &answer(200, file), 100, &call());
    assert!(matches!(small, Answer::Unknown(s) if s.code == "too_large"));

    // A title that looks like money, and a file without its end: nothing is believed.
    for (one, other) in [
        ("Two chairs", "x,`,`-9.00000,`0.60%,`99.00,`0.00,`"),
        ("Two chairs", "x\ny"),
        ("总交易单数", "`总交易单数"),
    ] {
        let forged = file.replace(one, other);
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, forged.as_bytes());
        let sum: String = sum.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let said = json!({"hash_type": "SHA1", "hash_value": sum,
            "download_url": "https://api.mch.weixin.qq.com/v3/billdownload/file?token=xx"});
        let begun = wechat.bill(day, &call()).unwrap();
        let said = signed(200, &said.to_string());
        let Answer::Done(part) = wechat.billed(&begun, &said, most, &call()) else {
            panic!()
        };
        let read = wechat.billed(&part.next.unwrap(), &answer(200, &forged), most, &call());
        assert!(
            matches!(read, Answer::Unknown(s) if s.code == "damaged"),
            "{other}"
        );
    }

    // A day without anything, and one that is not ready yet.
    let step = wechat.bill(day, &call()).unwrap();
    let none = answer(400, r#"{"code":"NO_STATEMENT_EXIST","message":"x"}"#);
    let Answer::Done(part) = wechat.billed(&step, &none, most, &call()) else {
        panic!()
    };
    assert!(part.rows.is_empty() && part.next.is_none());
    let early = answer(400, r#"{"code":"STATEMENT_CREATING","message":"x"}"#);
    assert!(matches!(
        wechat.billed(&step, &early, most, &call()),
        Answer::Unknown(_)
    ));
}
