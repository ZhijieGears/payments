use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign};
use http::Request;
use payments::{
    Agree, Answer, Back, Collect, Error, Every, Go, Kind, Order, Pay, Provider, Sent, State,
    Stripe, StripeKeys, Way, What, Why,
};

use crate::both::{answer, body, call, head, id, now, order};

fn stripe() -> Stripe {
    Stripe::new(&StripeKeys {
        secret: "sk_test_123".to_owned(),
        events: vec!["whsec_old".to_owned(), "whsec_new".to_owned()],
    })
    .unwrap()
}

fn sent(collect: Collect) -> Request<Vec<u8>> {
    match collect {
        Collect::Send(request) => request,
        Collect::Ready(start) => panic!("{start:?}"),
    }
}

fn message(body: &str, secret: &str, at: i64) -> Request<Vec<u8>> {
    let key = Key::new(HMAC_SHA256, secret.as_bytes());
    let tag = sign(&key, format!("{at}.{body}").as_bytes());
    let tag: String = tag.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let mut out = Request::new(body.as_bytes().to_vec());
    let value = format!("t={at},v1=00,v1={tag},v0=1").parse().unwrap();
    out.headers_mut().insert("stripe-signature", value);
    out
}

#[test]
fn what_is_secret_is_not_shown() {
    let shown = Way::Shown {
        code: "280000000000000000".to_owned(),
    };
    assert_eq!(format!("{shown:?}"), "Shown { .. }");
    let hand = Go::Hand("pi_1_secret_2".to_owned());
    assert_eq!(format!("{hand:?}"), "Hand(..)");
    let open = Go::Open("https://pay.example".to_owned());
    assert_eq!(format!("{open:?}"), r#"Open("https://pay.example")"#);
    let collect = stripe().collect(&order(1250, "EUR"), &Way::Web, &call());
    assert!(!format!("{collect:?}").contains("sk_test_123"));
}

#[test]
fn a_page_to_pay_on() {
    let stripe = stripe();
    let mut order = order(1250, "EUR");
    order.until = Some("2026-12-22T11:00:00Z".parse().unwrap());
    let request = sent(stripe.collect(&order, &Way::Web, &call()).unwrap());
    assert_eq!(request.uri(), "https://api.stripe.com/v1/checkout/sessions");
    assert_eq!(head(&request, "authorization"), "Bearer sk_test_123");
    assert_eq!(head(&request, "idempotency-key"), "collect-ORDER_1001");
    assert_eq!(
        body(&request),
        "expires_at=1797937200&mode=payment&line_items%5B0%5D%5Bquantity%5D=1&line_items%5B0%5D%5Bprice_data%5D%5Bcurrency%5D=eur&line_items%5B0%5D%5Bprice_data%5D%5Bunit_amount%5D=1250&line_items%5B0%5D%5Bprice_data%5D%5Bproduct_data%5D%5Bname%5D=Two%20chairs%20%26%20a%20table&client_reference_id=ORDER_1001&payment_intent_data%5Bdescription%5D=Two%20chairs%20%26%20a%20table&payment_intent_data%5Bmetadata%5D%5Bnumber%5D=ORDER_1001&success_url=https%3A%2F%2Fshop.example%2Fback%3Forder%3D1001%26a%3Db&cancel_url=https%3A%2F%2Fshop.example%2Fback%3Forder%3D1001%26a%3Db"
    );
    let said = answer(
        200,
        r#"{"id":"cs_1","object":"checkout.session","url":"https://checkout.stripe.com/c/pay/cs_1"}"#,
    );
    let go = |way: &Way| match stripe.collected(&order, way, &said, &call()) {
        Answer::Done(start) => (start.id, start.go),
        other => panic!("{other:?}"),
    };
    let url = "https://checkout.stripe.com/c/pay/cs_1".to_owned();
    assert_eq!(go(&Way::Web), ("cs_1".to_owned(), Go::Open(url.clone())));
    assert_eq!(go(&Way::Scan), ("cs_1".to_owned(), Go::Show(url)));

    order.until = Some("2026-12-22T10:10:00Z".parse().unwrap());
    let early = stripe.collect(&order, &Way::Web, &call());
    assert_eq!(early.unwrap_err(), Error::BadField("until"));
}

#[test]
fn amounts_as_they_count_them() {
    let stripe = stripe();
    let amount = |amount, currency| {
        let request = stripe.collect(&order(amount, currency), &Way::App, &call())?;
        let body = body(&sent(request));
        let first = body.split('&').next().unwrap();
        Ok(first.strip_prefix("amount=").unwrap().to_owned())
    };
    assert_eq!(amount(1250, "EUR").unwrap(), "1250");
    assert_eq!(amount(500, "JPY").unwrap(), "500");
    // Hundredths nobody has; and whole ones only.
    assert_eq!(amount(500, "ISK").unwrap(), "50000");
    assert_eq!(amount(500, "UGX").unwrap(), "50000");
    assert_eq!(amount(500, "MGA").unwrap(), "5");
    assert_eq!(amount(550, "MGA"), Err(Error::BadField("amount")));
    assert_eq!(amount(5_120, "KWD").unwrap(), "5120");
    assert_eq!(amount(5_123, "KWD"), Err(Error::BadField("amount")));
    // And back.
    let said = answer(
        200,
        r#"{"id":"pi_1","object":"payment_intent","status":"succeeded","amount":50000,"currency":"isk","latest_charge":{"amount_refunded":10000,"created":1797937200}}"#,
    );
    let Answer::Done(payment) = stripe.found(&said) else {
        panic!()
    };
    assert_eq!((payment.amount, payment.refunded), (Some(500), Some(100)));
    assert_eq!(payment.at, Some("2026-12-22T11:00:00Z".parse().unwrap()));
}

#[test]
fn how_far_a_payment_is() {
    let stripe = stripe();
    let request = stripe.find(&id("cs_1"), &call()).unwrap();
    assert_eq!(
        request.uri(),
        "https://api.stripe.com/v1/checkout/sessions/cs_1?expand[]=payment_intent.latest_charge"
    );
    let request = stripe.find(&id("pi_1"), &call()).unwrap();
    assert_eq!(
        request.uri(),
        "https://api.stripe.com/v1/payment_intents/pi_1?expand[]=latest_charge"
    );
    let without = stripe.find(&id(""), &call());
    assert_eq!(without.unwrap_err(), Error::BadField("payment"));

    let session = |status, paid, intent: &str| {
        let text = format!(
            r#"{{"id":"cs_1","object":"checkout.session","mode":"payment","status":"{status}","payment_status":"{paid}","amount_total":1250,"currency":"eur","client_reference_id":"ORDER_1001","payment_intent":{intent}}}"#
        );
        match stripe.found(&answer(200, &text)) {
            Answer::Done(payment) => payment,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(session("open", "unpaid", "null").state, State::Open);
    assert_eq!(session("expired", "unpaid", "null").state, State::Closed);
    let paid = session(
        "complete",
        "paid",
        r#"{"id":"pi_1","object":"payment_intent","status":"succeeded","amount":1250,"currency":"eur","latest_charge":{"amount_refunded":0,"created":1797937200}}"#,
    );
    assert_eq!((paid.state, paid.id.as_str()), (State::Paid, "pi_1"));
    assert_eq!(
        (paid.number.as_str(), paid.refunded),
        ("ORDER_1001", Some(0))
    );
    // A transfer from a bank takes days, and may fail.
    let slow = r#"{"id":"pi_1","object":"payment_intent","status":"processing","amount":1250,"currency":"eur"}"#;
    assert_eq!(session("complete", "unpaid", slow).state, State::Moving);
    let failed = r#"{"id":"pi_1","object":"payment_intent","status":"requires_payment_method","amount":1250,"currency":"eur","last_payment_error":{"code":"payment_method_provider_decline","message":"No."}}"#;
    let failed = session("complete", "unpaid", failed);
    assert_eq!(failed.state, State::Closed);
    assert_eq!(
        failed.failure.unwrap().code,
        "payment_method_provider_decline"
    );
}

#[test]
fn what_is_refused_and_what_is_not_known() {
    let stripe = stripe();
    let said = |status, kind: &str, code: &str| {
        let text = format!(r#"{{"error":{{"type":"{kind}","code":"{code}","message":"x"}}}}"#);
        stripe.found(&answer(status, &text))
    };
    for (status, kind, code, why) in [
        (402, "card_error", "card_declined", Why::Declined),
        (400, "idempotency_error", "", Why::Used),
        (
            404,
            "invalid_request_error",
            "resource_missing",
            Why::NotFound,
        ),
        (
            400,
            "invalid_request_error",
            "balance_insufficient",
            Why::Funds,
        ),
        (401, "invalid_request_error", "", Why::Rights),
        (
            400,
            "invalid_request_error",
            "parameter_missing",
            Why::Wrong,
        ),
    ] {
        match said(status, kind, code) {
            Answer::Refused(found, _) => assert_eq!(found, why, "{kind} {code}"),
            other => panic!("{other:?}"),
        }
    }
    for (status, kind, code) in [
        (500, "api_error", ""),
        (429, "invalid_request_error", "rate_limit"),
        (409, "idempotency_error", "idempotency_key_in_use"),
    ] {
        assert!(
            matches!(said(status, kind, code), Answer::Unknown(_)),
            "{status}"
        );
    }
    let page = stripe.found(&answer(503, "<html>"));
    assert!(matches!(page, Answer::Unknown(_)));
    let declined = answer(
        402,
        r#"{"error":{"type":"card_error","code":"card_declined","decline_code":"insufficient_funds","message":"x"}}"#,
    );
    assert!(
        matches!(stripe.found(&declined), Answer::Refused(Why::Declined, s) if s.code == "insufficient_funds")
    );
}

#[test]
fn paid_back_and_paid_out() {
    let stripe = stripe();
    let back = Back {
        number: "BACK_1".to_owned(),
        payment: id("pi_1"),
        amount: 400,
        paid: 1250,
        currency: "EUR".to_owned(),
        reason: "Broken".to_owned(),
        notify: String::new(),
    };
    let request = stripe.refund(&back, &call()).unwrap();
    assert_eq!(head(&request, "idempotency-key"), "refund-BACK_1");
    assert_eq!(
        body(&request),
        "payment_intent=pi_1&amount=400&metadata%5Bnumber%5D=BACK_1&metadata%5Breason%5D=Broken"
    );
    let page = Back {
        payment: id("cs_1"),
        ..back
    };
    assert_eq!(
        stripe.refund(&page, &call()).unwrap_err(),
        Error::BadField("payment")
    );
    let text = r#"{"id":"re_1","object":"refund","amount":400,"currency":"eur","payment_intent":"pi_1","status":"failed","failure_reason":"lost_or_stolen_card","metadata":{"number":"BACK_1"}}"#;
    let Answer::Done(refund) = stripe.refunded("BACK_1", &answer(200, text)) else {
        panic!()
    };
    assert_eq!(
        (refund.state, refund.number.as_str()),
        (Sent::Failed, "BACK_1")
    );
    assert_eq!(refund.failure.unwrap().code, "lost_or_stolen_card");

    let pay = Pay {
        number: "PAY_1".to_owned(),
        amount: 900,
        currency: "EUR".to_owned(),
        to: "acct_1".to_owned(),
        title: "November".to_owned(),
        ..Pay::default()
    };
    let request = stripe.pay_out(&pay, &call()).unwrap();
    assert_eq!(request.uri().path(), "/v1/transfers");
    let text = r#"{"id":"tr_1","object":"transfer","amount":900,"currency":"eur","created":1797937200,"reversed":false,"metadata":{"number":"PAY_1"}}"#;
    let Answer::Done(payout) = stripe.paid_out(&answer(200, text)) else {
        panic!()
    };
    assert_eq!((payout.state, payout.amount), (Sent::Done, Some(900)));
}

#[test]
fn again_and_again() {
    let stripe = stripe();
    let agree = Agree {
        number: "SUB1".to_owned(),
        title: "Tea every month, up to 30 euros".to_owned(),
        most: 3_000,
        currency: "EUR".to_owned(),
        every: Every::Months(1),
        first: "2027-01-01".parse().unwrap(),
        notify: String::new(),
        back: "https://shop.example/back".to_owned(),
    };
    let request = sent(stripe.agree(&agree, &Way::Web, &call()).unwrap());
    assert!(body(&request).starts_with("mode=setup&currency=eur&customer_creation=always"));
    let request = stripe.find_agreement(&id("cs_1"), &call()).unwrap();
    assert_eq!(
        request.uri(),
        "https://api.stripe.com/v1/checkout/sessions/cs_1?expand[]=setup_intent"
    );
    let text = r#"{"id":"cs_1","object":"checkout.session","mode":"setup","customer":"cus_1","client_reference_id":"SUB1","setup_intent":{"id":"seti_1","status":"succeeded","payment_method":"pm_1"}}"#;
    let Answer::Done(agreement) = stripe.agreement(&answer(200, text)) else {
        panic!()
    };
    assert!(agreement.valid);
    assert_eq!(agreement.id, "cus_1/pm_1");

    let request = stripe
        .charge(&order(2_500, "EUR"), &agreement.id, &call())
        .unwrap();
    assert_eq!(
        body(&request),
        "amount=2500&currency=eur&customer=cus_1&payment_method=pm_1&off_session=true&confirm=true&description=Two%20chairs%20%26%20a%20table&metadata%5Bnumber%5D=ORDER_1001&expand%5B%5D=latest_charge"
    );
    let request = stripe.end_agreement(&id("cus_1/pm_1"), &call()).unwrap();
    assert_eq!(request.uri().path(), "/v1/payment_methods/pm_1/detach");
    let gone = r#"{"id":"pm_1","object":"payment_method","customer":null}"#;
    assert!(matches!(stripe.agreement(&answer(200, gone)), Answer::Done(a) if !a.valid));
    for bad in ["pm_1", "cus_1/", "cus_1/../x"] {
        let order: Order = order(1, "EUR");
        assert!(stripe.charge(&order, bad, &call()).is_err(), "{bad}");
    }
}

#[test]
fn what_they_send() {
    let stripe = stripe();
    let text = r#"{"id":"evt_1","object":"event","created":1797933600,"type":"payment_intent.succeeded","data":{"object":{"id":"pi_1","object":"payment_intent","status":"succeeded","amount":1250,"currency":"eur","customer":null,"latest_charge":"ch_1","metadata":{"number":"ORDER_1001"}}}}"#;
    let at = now().as_second();
    for secret in ["whsec_old", "whsec_new"] {
        let event = stripe.event(&message(text, secret, at), now()).unwrap();
        assert_eq!(event.id, "evt_1");
        match event.what {
            What::Payment(p) => {
                assert_eq!((p.state, p.number.as_str()), (State::Paid, "ORDER_1001"));
                // Only the number of the charge is there.
                assert_eq!(p.refunded, None);
            }
            other => panic!("{other:?}"),
        }
    }
    let bad = |request| stripe.event(&request, now()).unwrap_err();
    assert_eq!(bad(message(text, "whsec_other", at)), Error::BadSignature);
    assert_eq!(bad(message(text, "whsec_new", at - 301)), Error::Stale);
    assert_eq!(bad(message("{", "whsec_new", at)), Error::Damaged);
    assert_eq!(
        bad(Request::new(text.as_bytes().to_vec())),
        Error::BadSignature
    );

    let dispute = r#"{"id":"evt_2","type":"charge.dispute.created","created":1797933600,"data":{"object":{"id":"dp_1","object":"dispute","amount":1250,"currency":"eur","payment_intent":"pi_1","reason":"fraudulent","evidence_details":{"due_by":1797937200}}}}"#;
    match stripe
        .event(&message(dispute, "whsec_new", at), now())
        .unwrap()
        .what
    {
        What::Dispute {
            payment,
            amount,
            until,
            reason,
            ..
        } => {
            assert_eq!((payment.id.as_str(), amount), ("pi_1", 1250));
            assert_eq!(until, Some("2026-12-22T11:00:00Z".parse().unwrap()));
            assert_eq!(reason, "fraudulent");
        }
        other => panic!("{other:?}"),
    }
    let other = r#"{"id":"evt_3","type":"customer.created","created":1797933600,"data":{"object":{"id":"cus_1","object":"customer"}}}"#;
    let event = stripe
        .event(&message(other, "whsec_new", at), now())
        .unwrap();
    assert_eq!(event.what, What::Other("customer.created".to_owned()));
}

#[test]
fn the_statement_of_a_day() {
    let stripe = stripe();
    let step = stripe.bill("2026-12-21".parse().unwrap(), &call()).unwrap();
    assert_eq!(
        step.request.uri(),
        "https://api.stripe.com/v1/balance_transactions?created[gte]=1797811200&created[lt]=1797897600&limit=100&expand[]=data.source"
    );
    let text = r#"{"object":"list","has_more":true,"data":[
      {"id":"txn_1","type":"charge","amount":1250,"fee":61,"currency":"eur","created":1797811300,"description":"Two chairs","source":{"id":"ch_1","payment_intent":"pi_1","metadata":{"number":"ORDER_1001"}}},
      {"id":"txn_2","type":"refund","amount":-400,"fee":0,"currency":"eur","created":1797811400,"description":null,"source":{"id":"re_1","payment_intent":"pi_1","metadata":{"number":"BACK_1"}}},
      {"id":"txn_3","type":"stripe_fee","amount":-20,"fee":0,"currency":"eur","created":1797811500,"description":"Radar","source":null}]}"#;
    let Answer::Done(part) = stripe.billed(&step, &answer(200, text), 1_000_000, &call()) else {
        panic!()
    };
    let rows: Vec<_> = part
        .rows
        .iter()
        .map(|r| (r.kind, r.number.as_str(), r.id.as_str(), r.amount, r.fee))
        .collect();
    assert_eq!(
        rows,
        [
            (Kind::Payment, "ORDER_1001", "pi_1", 1250, 61),
            (Kind::Refund, "BACK_1", "re_1", -400, 0),
            (Kind::Other, "", "txn_3", -20, 0),
        ]
    );
    let next = part.next.unwrap();
    assert!(
        next.request
            .uri()
            .to_string()
            .ends_with("expand[]=data.source&starting_after=txn_3")
    );
    let last = answer(200, r#"{"object":"list","has_more":false,"data":[]}"#);
    let Answer::Done(part) = stripe.billed(&next, &last, 1_000_000, &call()) else {
        panic!()
    };
    assert!(part.next.is_none());
}

#[test]
fn wrong_keys() {
    let keys = |secret: &str, event: &str| StripeKeys {
        secret: secret.to_owned(),
        events: vec![event.to_owned()],
    };
    let bad = |keys: StripeKeys| Stripe::new(&keys).unwrap_err();
    assert_eq!(bad(keys("pk_live_1", "whsec_1")), Error::BadKey("secret"));
    assert_eq!(bad(keys("sk_live_1\n", "whsec_1")), Error::BadKey("secret"));
    assert_eq!(bad(keys("rk_live_1", "secret")), Error::BadKey("events"));
}

#[test]
fn what_nobody_answered_is_found_by_our_number() {
    let stripe = stripe();
    let ours = |number: &str| payments::Which {
        number: number.to_owned(),
        id: String::new(),
    };
    let list = |kind: &str, more: bool, items: &str| {
        let body = format!(r#"{{"object":"{kind}","has_more":{more},"data":[{items}]}}"#);
        answer(200, &body)
    };

    let request = stripe.find(&ours("ORDER_1001"), &call()).unwrap();
    assert_eq!(
        request.uri(),
        "https://api.stripe.com/v1/payment_intents/search?query=metadata%5B%27number%27%5D%3A%27ORDER_1001%27&limit=100&expand[]=data.latest_charge"
    );
    let one = |id: &str, status: &str| {
        format!(
            r#"{{"id":"{id}","object":"payment_intent","status":"{status}","amount":1250,"currency":"eur","metadata":{{"number":"ORDER_1001"}}}}"#
        )
    };
    let two = [one("pi_1", "canceled"), one("pi_2", "succeeded")].join(",");
    let Answer::Done(found) = stripe.found(&list("search_result", false, &two)) else {
        panic!()
    };
    assert_eq!((found.id.as_str(), found.state), ("pi_2", State::Paid));
    let nothing = stripe.found(&list("search_result", false, ""));
    assert!(matches!(nothing, Answer::Refused(Why::NotFound, _)));
    assert_eq!(
        stripe.find(&ours("a' OR 'b"), &call()).unwrap_err(),
        Error::BadField("payment")
    );

    let request = stripe.find_refund(&id("pi_1"), &ours("BACK_2"), &call());
    assert_eq!(
        request.unwrap().uri(),
        "https://api.stripe.com/v1/refunds?payment_intent=pi_1&limit=100"
    );
    let refund = |number: &str| {
        format!(
            r#"{{"id":"re_{number}","object":"refund","amount":400,"currency":"eur","payment_intent":"pi_1","status":"succeeded","metadata":{{"number":"{number}"}}}}"#
        )
    };
    let two = [refund("BACK_1"), refund("BACK_2")].join(",");
    let Answer::Done(found) = stripe.refunded("BACK_2", &list("list", false, &two)) else {
        panic!()
    };
    assert_eq!(found.id, "re_BACK_2");
    let nothing = stripe.refunded("BACK_3", &list("list", false, &two));
    assert!(matches!(nothing, Answer::Refused(Why::NotFound, _)));
    // There are more than these: it may be among them.
    let more = stripe.refunded("BACK_3", &list("list", true, &two));
    assert!(matches!(more, Answer::Unknown(_)));
    let other = stripe.refunded("BACK_3", &answer(200, &refund("BACK_1")));
    assert!(matches!(other, Answer::Unknown(_)));

    let request = stripe.find_payout(&ours("PAY_1"), &call()).unwrap();
    assert_eq!(
        request.uri(),
        "https://api.stripe.com/v1/transfers?transfer_group=PAY_1&limit=1"
    );
    let transfer = r#"{"id":"tr_1","object":"transfer","amount":900,"currency":"eur","reversed":false,"metadata":{"number":"PAY_1"}}"#;
    let found = stripe.paid_out(&list("list", false, transfer));
    assert!(matches!(found, Answer::Done(one) if one.id == "tr_1"));
    let nothing = stripe.paid_out(&list("list", false, ""));
    assert!(matches!(nothing, Answer::Refused(Why::NotFound, _)));
}

#[test]
fn closed_is_only_what_is_closed() {
    let stripe = stripe();
    let said = |body: &str| stripe.closed(&answer(200, body));
    let done = r#"{"id":"cs_1","object":"checkout.session","mode":"payment","status":"expired","payment_status":"unpaid"}"#;
    assert_eq!(said(done), Answer::Done(()));
    let done = r#"{"id":"pi_1","object":"payment_intent","status":"canceled"}"#;
    assert_eq!(said(done), Answer::Done(()));
    for body in [
        "{}",
        "null",
        "1",
        r#"{"id":"pi_1","object":"payment_intent","status":"succeeded"}"#,
        r#"{"id":"cs_1","object":"checkout.session","mode":"payment","status":"open","payment_status":"unpaid"}"#,
    ] {
        assert!(matches!(said(body), Answer::Unknown(_)), "{body}");
    }
}

#[test]
fn a_bank_that_said_no_after_days() {
    let now = 1_797_937_200;
    let body = r#"{"id":"evt_1","type":"checkout.session.async_payment_failed","created":1797937200,"data":{"object":{"id":"cs_1","object":"checkout.session","mode":"payment","status":"complete","payment_status":"unpaid","payment_intent":"pi_1","amount_total":1250,"currency":"eur","client_reference_id":"ORDER_1001"}}}"#;
    let push = message(body, "whsec_1", now);
    let stripe = Stripe::new(&StripeKeys {
        secret: "sk_test_123".to_owned(),
        events: vec!["whsec_1".to_owned()],
    })
    .unwrap();
    let event = stripe
        .event(&push, jiff::Timestamp::from_second(now).unwrap())
        .unwrap();
    let What::Payment(one) = event.what else {
        panic!()
    };
    assert_eq!(one.state, State::Closed);
    assert_eq!(one.failure.unwrap().code, "async_payment_failed");
    let empty = Stripe::new(&StripeKeys {
        secret: "sk_test_123".to_owned(),
        events: vec!["whsec_".to_owned()],
    });
    assert_eq!(empty.unwrap_err(), Error::BadKey("events"));
}
