# payments

Money collected, paid back and paid out, for programs written in Rust: with **Stripe**, **WeChat Pay** and **Alipay**, and with files for banks in Europe.

- Three providers (features `stripe`, `wechat`, `alipay`) with the same functions, the trait `Provider`: collect, ask how far it is, close, refund, pay out, collect again and again, the statement of a day, and what they send by themselves.
- Files for banks (feature `sepa`): transfers, direct debits, and what the bank says to them.

For every matter with a provider there are two functions. One makes the **request**, which you send; the other says what the **answer** means: done, refused, or not known. Nothing is sent from here: no network, file, clock or random source is used, and nothing is kept between calls. The same input gives the same request. There is no `unsafe` code in this crate.

What it does **not** do: send, repeat, store or receive anything; take the numbers of cards (that is done on the page of the provider); decide when to collect or what follows from it; subscriptions run by the provider; Stripe for platforms, but for transfers to connected accounts; WeChat Pay and Alipay outside of mainland China, or for service providers; answer a dispute; send files to a bank.

**Never tried with a real account.** Requests to Stripe were compared with its published description of the interface; real answers and messages of Alipay, taken from its own software, are read. WeChat Pay was built by its documents only. Try each function you use with a test account (Stripe, Alipay's sandbox) or small amounts (WeChat Pay) first.

```toml
[dependencies]
payments = { git = "https://github.com/ZhijieGears/payments", tag = "v0.1.1", features = ["stripe"] }
http = "1.6" # requests and answers
jiff = "1.1" # days and times
```

Amounts are `i64` in the smallest unit of their currency as ISO 4217 has it: 1250 are 12.50 EUR, 500 are 500 JPY. Whatever a provider counts otherwise is converted. Currencies are three capital letters. All types of requests and answers are `Clone`, `Debug` and `PartialEq`, but `Collect`, `Step` and `Part`, which hold a request and are `Debug` only. `Error` is `Copy` and a `std::error::Error`. What you fill in has a `Default` (`Order`, `Back`, `Pay`, `Which`, `Account`, `Address`, `Transfer`, the keys), but for `Call`, `Agree`, `Batch` and `Debit`; what comes back has none.

## Collect

```rust
use http::Response;
use payments::{Answer, Call, Collect, Error, Go, Order, Provider, State, Stripe, StripeKeys, Way, Which};

let stripe = Stripe::new(&StripeKeys {
    secret: "sk_test_123".into(),
    events: vec!["whsec_123".into()],
})?; // make it once and keep it
let order = Order {
    number: "ORDER_1001".into(), // yours, never used twice
    amount: 1250,
    currency: "EUR".into(),
    title: "Two chairs".into(),
    until: None,
    notify: String::new(), // not for Stripe
    back: "https://shop.example/orders/1001".into(),
};
let call = Call {
    now: "2026-12-22T10:00:00Z".parse().unwrap(), // the clock is yours
    random: "5K8264ILTKCH16CQ2502SI8Z".into(),    // new for every request
};

// 1. The request. Store that the order is being paid, then send it.
let request = match stripe.collect(&order, &Way::Web, &call)? {
    Collect::Send(request) => request, // http::Request<Vec<u8>>
    Collect::Ready(_start) => unreachable!("Alipay needs no request for some ways"),
};
assert_eq!(request.uri(), "https://api.stripe.com/v1/checkout/sessions");

// 2. What the answer means.
let answer = Response::new(br#"{"id":"cs_1","object":"checkout.session","url":"https://checkout.stripe.com/c/pay/cs_1"}"#.to_vec());
match stripe.collected(&order, &Way::Web, &answer, &call) {
    Answer::Done(start) => {
        assert_eq!(start.id, "cs_1"); // store it
        assert_eq!(start.go, Go::Open("https://checkout.stripe.com/c/pay/cs_1".into()));
    }
    Answer::Refused(why, said) => panic!("stop: {why:?} {}", said.code),
    Answer::Unknown(_) => { /* send the same once more, later */ }
}

// 3. Whether it is paid: when they send something, or by asking.
let which = Which { id: "cs_1".into(), number: "ORDER_1001".into() };
let _request = stripe.find(&which, &call)?;
let answer = Response::new(br#"{"id":"cs_1","object":"checkout.session","mode":"payment","status":"complete",
    "payment_status":"paid","client_reference_id":"ORDER_1001","amount_total":1250,"currency":"eur","payment_intent":"pi_1"}"#.to_vec());
let Answer::Done(payment) = stripe.found(&answer) else { panic!() };
assert_eq!(payment.state, State::Paid);
assert!(payment.settles(&order)); // state, number, amount and currency: only then it is this order that is paid
assert_eq!(payment.id, "pi_1");   // store this one instead: refunds need it
# Ok::<(), Error>(())
```

| `Answer<T>` | | What to do |
| --- | --- | --- |
| `Done(T)` | The provider has done it, and has signed it if it signs | Go on |
| `Refused(Why, Said)` | It has not done it, and will not | Stop. Somebody may have to look at it. A new try needs a new number |
| `Unknown(Said)` | Nobody knows: no sense in the answer, an error on their side, too many requests, a wrong signature under something done. No answer at all is the same | See below |

**When nobody knows**, money may have moved. Make the same request again, all of it as before, **with the same number**, after a while: it is done only once. With Stripe that holds for **24 hours** only: after that the same number moves money a second time. It also repeats an error on its side for as long, whatever happened. So if it is still not known after some tries, or a day has gone by, ask first, by your number: `find`, `find_refund` or `find_payout` with an empty `id`. `Refused(NotFound)` then means that it was not done, and you may begin anew with a new number. What Stripe finds by the number of a payment may be a minute old, and this search is not offered to accounts in India; before that wait a few minutes. A page nobody has seen (`collect`) moves nothing: simply make another with a new number.

What is refused need not be signed: WeChat Pay and Alipay do not always do it.

`Said { code, text, trace }` is what the provider said, in its own words, for those who look after the system; for a card refused by Stripe `code` is the reason of the bank, as `insufficient_funds`. Our own codes in `Unknown` are `damaged`, `bad_signature`, `too_large` and `not_offered`.

| `Why`, with `code()` | |
| --- | --- |
| `NotFound` | There is no such payment, refund or payout |
| `Used` | Your number was used already with something else in it, or for something that is over: ask with `find` |
| `Declined` | The customer or their bank says no, or has not enough |
| `Funds` | We have not enough at the provider |
| `Rights` | Our keys or rights: nothing works until somebody has put it right |
| `Wrong` | It cannot be done as asked |

| `Way`: where the customer is | Stripe | WeChat Pay | Alipay |
| --- | --- | --- | --- |
| `Web`: at a computer | `Go::Open` | – | `Go::Open`, ready |
| `Phone { ip }`: in the browser of a phone | `Go::Open` | `Go::Open` for 5 minutes; needs `ip` | `Go::Open`, ready |
| `Scan`: scans what we show | `Go::Show` | `Go::Show` for 2 hours | `Go::Show` |
| `Shown { code }`: shows a code, which we scan | – | – | `Go::Done(Payment)`: if it is `Moving`, they have to confirm it: ask every few seconds |
| `Inside { payer }`: in the app of the provider | – | `Go::Hand`: JSON for `requestPayment` or `WeixinJSBridge`; `payer` is the openid | `Go::Hand`: the number for `tradePay`; `payer` is the openid or the old number `2088...` |
| `App`: in an app of ours | `Go::Hand`: the client secret for its SDK | `Go::Hand`: JSON for its SDK | `Go::Hand`: the order string for its SDK, ready |

– is `Error::NotOffered`. "Ready" is `Collect::Ready(Start)`: nothing has to be sent. `Start { id, go }`; `id` is empty if the provider has no number yet. That the customer came back to `back` does not mean that they paid.

| `Order` | |
| --- | --- |
| `number: String` | 1 to 32 letters, digits, `-`, `_`; for WeChat Pay 6 at least |
| `amount: i64`, `currency: String` | WeChat Pay and Alipay: `CNY` only. Stripe takes KWD and other currencies with three digits only in steps of 10, and MGA in steps of 100: else `BadField("amount")` |
| `title: String` | Cut if too long for them. Alipay does not get `/`, `=`, `&` |
| `until: Option<Timestamp>` | Stripe: 30 minutes to 24 hours from `now`, else `BadField("until")`, also when the same is sent again later: leave some room. Not for `App`. With WeChat Pay and Alipay it is not checked whether it is over |
| `notify: String` | https; WeChat Pay needs it. Stripe has one address for all, set in its dashboard |
| `back: String` | https; Stripe needs it but for `App`. Where they also come if they gave up |

`Payment { number, id, state, amount: Option<i64>, currency, refunded: Option<i64>, payer, at: Option<Timestamp>, failure: Option<Said> }`; texts are empty and `Option`s `None` if the provider does not say it.

| `State` | |
| --- | --- |
| `Open` | Nobody has paid yet, or a try has failed (`failure`) and there may be another |
| `Moving` | The customer or a bank is at it; with Stripe this can take days |
| `Paid` | Also if it was paid back later |
| `Closed` | Will never be paid: too late, closed by us, failed for good |

`Which { number, id }` names one, by either. By `number` Stripe finds a payment only once the customer has paid or tried to; of several with that number you get the one that was paid. `close` needs the `id` with Stripe. `close(&which, &call)` and `closed(&answer)`, which gives `Answer<()>`, end a payment nobody has paid; it can be paid until this is done. With Alipay there is no payment before the customer has opened it: until then `find` and `close` are `Refused(NotFound)`, and what was shown can still be used. So give an `until`.

## Pay back

```rust
use payments::{Answer, Back, Call, Error, Provider, Sent, Stripe, StripeKeys, Which};
# let stripe = Stripe::new(&StripeKeys { secret: "sk_test_123".into(), events: vec![] })?;
# let call = Call { now: "2026-12-22T10:00:00Z".parse().unwrap(), random: "5K8264ILTKCH16CQ2502SI8Z".into() };
let back = Back {
    number: "BACK_1".into(), // yours, never used twice, and the same when it is sent again
    payment: Which { id: "pi_1".into(), number: "ORDER_1001".into() },
    amount: 400,             // a part
    paid: 1250,              // of all this
    currency: "EUR".into(),
    reason: "One chair was broken".into(),
    notify: String::new(),   // for WeChat Pay
};
let request = stripe.refund(&back, &call)?;
assert_eq!(request.headers()["idempotency-key"], "refund-BACK_1");
let answer = http::Response::new(br#"{"id":"re_1","object":"refund","status":"pending","amount":400,"currency":"eur","payment_intent":"pi_1"}"#.to_vec());
let Answer::Done(refund) = stripe.refunded("BACK_1", &answer) else { panic!() };
assert_eq!(refund.state, Sent::Moving);
# Ok::<(), Error>(())
```

`find_refund(&payment, &refund, &call)` asks how far it is; both are `Which`: Stripe takes the `id` of the refund, or its `number` together with the `id` of the payment; the others take your number of both. Its answer is read by `refunded(number, &answer)`, too; an answer about another refund is `Unknown`. `Refund { number, id, payment: Which, state: Sent, amount: Option<i64>, currency, at, failure }`.

| `Sent` | |
| --- | --- |
| `Waiting` | Somebody has to do something first: whoever gets it, or **we**, if there is a `failure`: WeChat Pay says `ABNORMAL` when a card does not take a refund. Then the money is neither with them nor with us until somebody has settled it on its pages. Do not pay it back again |
| `Moving` | On the way: ask again |
| `Done` | Arrived, as far as the provider knows |
| `Failed` | Did not arrive; the money is ours again |

Alipay says to a refund only the sum of all refunds, so `amount` is `None`; and `Moving` there means that nothing was moved by **this** request, as when it is sent again: ask with `find_refund`, ten seconds later at the earliest. `Refused(NotFound)` to that is: it has not come, or is not done yet.

## Pay out

`pay_out(&pay, &call)`, `find_payout(&which, &call)`, and `paid_out(&answer)` for both, which gives `Payout { number, id, state: Sent, amount, currency, at, failure, hand }`. `Pay { number, amount, currency, to, name, title, scene, facts, notify }` has a `Default`:

| | Stripe | WeChat Pay | Alipay |
| --- | --- | --- | --- |
| What | A transfer to a connected account, `acct_...` | To the change of somebody | To the balance of somebody |
| `to` | The account | The openid | The openid, `2088...`, or the phone number or e-mail they log in with |
| `name` | – | Sealed before it is sent. Needed from 2000.00 on | Needed with a phone number or e-mail |
| `scene`, `facts: Vec<(String, String)>` | – | Needed: the number of the scene you applied for, as `1005`, and what it asks for | The name of the scene, as `佣金报酬`, and what it asks for: needed for shops from 2026 on |
| `number` | As orders | Letters and digits only | As orders |
| Special | – | Is `Waiting` until they accept it: give `hand` (JSON) to `requestMerchantTransfer` in your page | The app has to work with certificates. 0.10 at least |

## Again and again

The customer agrees once; then you collect without them. `agree(&agree, &way, &call)` gives a `Collect`; if there was something to send, `agreed(&answer)` gives the `Start`. `find_agreement` and `end_agreement` (with a `Which`) are read by `agreement(&answer)`: `Agreement { number, id, valid, at }`. When it is `valid`, store its `id`. `charge(&order, &id, &call)` collects, and `found` reads the answer.

```rust
use payments::{Agree, Call, Collect, Error, Every, Order, Provider, Stripe, StripeKeys, Way};
# let stripe = Stripe::new(&StripeKeys { secret: "sk_test_123".into(), events: vec![] })?;
# let call = Call { now: "2026-12-22T10:00:00Z".parse().unwrap(), random: "5K8264ILTKCH16CQ2502SI8Z".into() };
let agree = Agree {
    number: "SUB1001".into(),
    title: "Tea every month, 30 euros at most".into(),
    most: 3000,
    currency: "EUR".into(),
    every: Every::Months(1), // or Every::Days(7)
    first: "2027-01-01".parse().unwrap(),
    notify: String::new(),
    back: "https://shop.example/tea".into(),
};
let Collect::Send(_request) = stripe.agree(&agree, &Way::Web, &call)? else { panic!() };
let january = Order { number: "TEA_2027_01".into(), amount: 2500, currency: "EUR".into(), title: "Tea".into(), ..Order::default() };
let _request = stripe.charge(&january, "cus_1/pm_1", &call)?; // the id of the agreement
# Ok::<(), Error>(())
```

Stripe holds nobody to `most`, `every` and `first`: say them in `title`, which the customer sees, and keep to them. Its `id` is that of the page (`cs_...`) until it is valid. Alipay holds you to them; its `number` has letters and digits only, months begin on the 28th at the latest, and you need a contract with it, in `AlipayKeys::contract`: without a `scene` in it, all this is `NotOffered`. WeChat Pay has no such thing in the interface this is made for: `NotOffered`.

## What they send

`event(&request, now)` takes the `http::Request<Vec<u8>>` as it came, with all headers and the body byte for byte, and gives an `Event` only if it is signed by the provider, for us and new.

```rust
use http::Request;
use payments::{Error, Event, Provider, Stripe, StripeKeys, What};
# let stripe = Stripe::new(&StripeKeys { secret: "sk_test_123".into(), events: vec!["whsec_123".into()] })?;
let sent = Request::builder().header("stripe-signature", "t=1798000000,v1=00").body(b"{}".to_vec()).unwrap();
let now = "2026-12-22T10:00:00Z".parse().unwrap();
let store = |_event: &Event| true; // yours; the same number may come several times: do it once
let reply = match stripe.event(&sent, now) {
    Ok(event) => {
        match &event.what {
            What::Payment(_payment) => { /* settles(&order)? then it is paid */ }
            What::Refund(_) | What::Payout(_) | What::Agreement(_) | What::Dispute { .. } => {}
            What::Other(_name) => { /* nothing to do, but say that you have it */ }
        }
        stripe.heard(store(&event)) // an http::Response<Vec<u8>> as they want it
    }
    Err(_) => stripe.heard(false),
};
assert_eq!(reply.status(), 500);
assert_eq!(stripe.event(&sent, now), Err(Error::BadSignature));
# Ok::<(), Error>(())
```

`Event { id, at, what }`. They come late, several times, in any order, or not at all: whatever counts, ask for it as well (`find`), an hour later for instance. Take no more than 1 MB from them, and answer within 5 seconds: store first, do the rest afterwards.

| | Set where | Which |
| --- | --- | --- |
| Stripe | One address in the dashboard, with the interface version `2026-12-16.endive` | `checkout.session.*`, `payment_intent.succeeded`, `.processing`, `.payment_failed`, `.canceled`, `refund.*`, `transfer.*`, `charge.dispute.created`. A payment on a page comes twice, as page and as payment, with the same `number`. An agreement comes without its means of payment and so is not `valid`: ask with `find_agreement` |
| WeChat Pay | `notify` | Payments, refunds, payouts |
| Alipay | `notify`; payouts in the settings of the app | Payments, also when something was paid back (`refunded`); agreements; payouts. Never `Stale`, as it repeats the old ones for a day: go by `id` |

`Dispute { payment: Which, amount, currency, until, reason }`: a customer has their bank take a payment back (Stripe only).

## The statement of a day

```rust
use http::{Request, Response};
use payments::{Answer, Call, Error, Kind, Provider, Row, Stripe, StripeKeys};
# let stripe = Stripe::new(&StripeKeys { secret: "sk_test_123".into(), events: vec![] })?;
# let call = Call { now: "2026-12-22T10:00:00Z".parse().unwrap(), random: "5K8264ILTKCH16CQ2502SI8Z".into() };
# let send = |_request: &Request<Vec<u8>>| Response::new(br#"{"has_more":false,"data":[{"id":"txn_1","type":"charge","amount":1250,"fee":61,"currency":"eur","created":1797811300,"source":{"id":"ch_1","payment_intent":"pi_1","metadata":{"number":"ORDER_1001"}}}]}"#.to_vec());
let mut rows: Vec<Row> = Vec::new();
let mut next = Some(stripe.bill("2026-12-21".parse().unwrap(), &call)?);
while let Some(step) = next {
    let answer = send(&step.request); // `send` is yours
    match stripe.billed(&step, &answer, 100_000_000, &call) {
        Answer::Done(part) => { rows.extend(part.rows); next = part.next }
        _ => break, // refused, or not known: begin again later
    }
}
assert_eq!((rows[0].kind, rows[0].number.as_str(), rows[0].amount, rows[0].fee), (Kind::Payment, "ORDER_1001", 1250, 61));
# Ok::<(), Error>(())
```

`Row { kind: Kind, number, id, payment: Which, amount, fee, currency, at, title }`: `amount` is above nought if it came in, below if it went out, before the fee; `fee` is what the provider kept, below nought if it gave some back. For a refund `payment` is what it is of. `Kind` is `Payment`, `Refund` or `Other`. The number `100_000_000` is how many bytes a file may have, unpacked: more is `Unknown` with `too_large`.

A day is one of China for WeChat Pay and Alipay, ready the next day from 10 o'clock there on: earlier is `Unknown` or `Refused`; a day without anything has no rows. For Stripe it is one of UTC, and the currency is that of your balance. **It gives a day that is not over as far as it has come, without saying so**: ask for no day before the next one has begun. Fees finer than the smallest unit (ISK, UGX) are rounded, so sums of them may differ. A statement of WeChat Pay with a title that has `` ,` `` in it is `Unknown` with `damaged`, as amounts could be forged by it; titles sent from here never have it. To compare it with your own list there is [reconcile](https://github.com/ZhijieGears/reconcile).

## Keys

All are read once by `new`, which takes 0.1 ms and says `BadKey(field)` if one cannot be right. Keys are texts as you got them, with or without the `-----BEGIN` lines; private ones are RSA, PKCS#1 or PKCS#8. No key is in what `Debug` writes of `Stripe`, `WeChat` and `Alipay`; the structs of keys have no `Debug`. It leaves out what is in `Go::Hand` and `Way::Shown`, too, and the `authorization` of a request.

```rust,no_run
use payments::{Alipay, AlipayContract, AlipayKeys, Error, Provider, WeChat, WeChatKeys};

let file = |name: &str| std::fs::read_to_string(name).unwrap();
let wechat = WeChat::new(&WeChatKeys {
    merchant: "1900000001".into(),      // mchid
    app: "wxd678efh567hg6787".into(),   // appid
    key: file("apiclient_key.pem"),
    serial: "3775B6A45ACD588826D15E583A95F5DD".into(), // of our certificate
    secret: file("api_v3_key.txt"),     // 32 letters
    theirs: vec![("PUB_KEY_ID_0116".into(), file("pub_key.pem"))], // or their certificates with their numbers; several while they change
})?;
let alipay = Alipay::new(&AlipayKeys {
    app: "2014072300007148".into(),
    key: file("app_private_key.txt"),
    theirs: file("alipayCertPublicKey_RSA2.crt"), // or their public key; not that of the app
    certificate: file("appCertPublicKey.crt"),    // empty if the app has only keys
    root: file("alipayRootCert.crt"),             // empty as well then
    contract: AlipayContract { scene: "INDUSTRY|DIGITAL_MEDIA".into(), ..AlipayContract::default() },
    sandbox: false,
})?;
let all: [&dyn Provider; 2] = [&wechat, &alipay]; // to be chosen while running
# Ok::<(), Error>(())
```

`StripeKeys { secret, events }`: `sk_...` or better `rk_...` with fewer rights; `events` are the `whsec_...` of the address for events, two while they change. Test keys are for the test mode.

## Files for banks

Euros within SEPA, as every bank there takes them: upload them, or send them by EBICS.

```rust
use payments::{About, Account, Batch, Debit, Error, Scheme, Transfer, Turn, Verdict, debits, is_iban, replies, transfers};

let account = |name: &str, iban: &str| Account { name: name.into(), iban: iban.into(), ..Account::default() };
let batch = Batch {
    number: "2026-12-22-1".into(), // yours, never used twice, 30 letters at most
    now: "2026-12-22T10:00:00Z".parse().unwrap(),
    day: "2026-12-23".parse().unwrap(),
    ours: account("Möbel & Söhne GmbH", "DE89 3704 0044 0532 0130 00"),
    together: false,               // one line in the statement for each, not one for all
};
let salary = Transfer { number: "S-12-1".into(), amount: 2_500_00, to: account("Jürgen Weiß", "FR1420041010050500013M02606"), text: "December".into() };
let file: String = transfers(&batch, false, &[salary])?; // pain.001.001.09; true: within ten seconds
assert!(file.contains("<Nm>Juergen Weiss</Nm>"));

let fee = Debit {
    number: "F-12-1".into(),
    amount: 9_99,
    from: account("Anna Łuczak", "PL61109010140000071219812874"),
    text: "Fee for December".into(),
    mandate: "M-17".into(),
    signed: "2026-01-02".parse().unwrap(),
    turn: Turn::Next,
};
let file: String = debits(&batch, "DE98ZZZ09999999999", Scheme::Core, &[fee])?; // pain.008.001.08
assert!(file.contains("<SeqTp>RCUR</SeqTp>"));

// What the bank says to it: pain.002 of any version, here 100,000 replies at most.
let said = br#"<Document><CstmrPmtStsRpt><OrgnlGrpInfAndSts><OrgnlMsgId>2026-12-22-1</OrgnlMsgId></OrgnlGrpInfAndSts>
    <OrgnlPmtInfAndSts><OrgnlPmtInfId>2026-12-22-1-1</OrgnlPmtInfId><TxInfAndSts><OrgnlEndToEndId>S-12-1</OrgnlEndToEndId>
    <TxSts>RJCT</TxSts><StsRsnInf><Rsn><Cd>AC04</Cd></Rsn></StsRsnInf></TxInfAndSts></OrgnlPmtInfAndSts></CstmrPmtStsRpt></Document>"#;
let all = replies(said, 100_000)?;
let reply = all.iter().find(|r| r.about == About::One).unwrap();
assert_eq!((reply.number.as_str(), reply.verdict, reply.reasons[0].as_str()), ("S-12-1", Some(Verdict::Refused), "AC04"));
assert!(!is_iban("DE89370400440532013001"));
# Ok::<(), Error>(())
```

| | |
| --- | --- |
| `Account { name, iban, bic, address }` | `bic` may be empty. `address: Option<Address>` is that of whoever pays: `Batch::ours` for transfers, `Debit::from` for debits. Banks want it if one of the two accounts is outside of the European Economic Area, as in Switzerland or the United Kingdom; this is not checked. `Address { street, house, code, town, country }`, the last two always |
| Letters | Names and texts are written with those every bank has to take: `ü` is `ue`, `ł` is `l`, `&` is `+`, whatever has none is `.`. Names are cut at 70 |
| Numbers | Letters, digits, blanks and `/-?:().,'+`, no `/` at the ends and no `//`; else an error, as they have to come back unchanged. None may be there twice in a file |
| `text` | 140 letters at most as it is written, `ß` being two. `RF18 5390 0754 7034` with the right check digits is written as a reference |
| `Turn` | `First`, `Next`, `Last`, `Only`: each has a group of its own in the file |
| `Scheme` | `Core`, `Company` (B2B) |
| `Reply { about, batch, group, number, verdict, status, reasons, text }` | `about: About` is `File`, `Group` or `One`. If it is `One` and `number` is empty, the bank does not say which payment it means: ask it, and send nothing again. `status` is its own word, as `RJCT`; `reasons: Vec<String>`. Groups are your number with `-1`, `-2`... behind it |
| `Verdict` | `Waiting`, `Accepted`, `Partly`, `Done`, `Refused`, `Unknown` (see `status`); `None` if only a reason is said. Not every bank says `Done`: that it is paid is in the statement |

The day is not checked: whether it is a working day and early enough is for your bank to say.

## Errors

These are for what is wrong on our side or with something sent to us. What a provider says is an `Answer`.

| `code()` | Variant | |
| --- | --- | --- |
| `not_offered` | `NotOffered(&'static str)` | The provider has no such thing: `web`, `shown`, `inside`, `agreement` |
| `bad_key` | `BadKey(&'static str)` | Which field of the keys |
| `bad_field` | `BadField(&'static str)` | Which field of the call (`random`: 16 to 32 letters and digits, for WeChat Pay), order, refund, payout, agreement or batch. A `Which` is called by what it names: `payment`, `refund`, `payout`, `agreement` |
| `bad_line` | `BadLine(usize, &'static str)` | Which payment of a file, from 0 on, and which field |
| `bad_signature` | `BadSignature` | Not sent by the provider, or changed. WeChat Pay sends wrong ones on purpose to try you |
| `stale` | `Stale` | Signed more than 5 minutes ago, or ahead |
| `not_ours` | `NotOurs` | For another merchant (WeChat Pay) or app (Alipay) |
| `damaged` | `Damaged` | Cannot be read; files of banks have to be UTF-8 |
| `too_large` | `TooLarge` | More than 100,000 payments in a file, or more replies than allowed |

## Time and memory

On one core of a laptop: a request for WeChat Pay or Alipay 0.45 ms, nearly all of it for the signature; for Stripe 0.5 µs; a message of Alipay checked and read 25 µs. 10,000 transfers in a file 7 ms and 3 MB; 100,000 of them 80 ms and 27 MB. Everything is `Send` and `Sync`: one `WeChat` serves all threads.

## Libraries

| | For | Why |
| --- | --- | --- |
| `aws-lc-rs` | Signatures, sealing | Does RSA in constant time, which `rsa` does not |
| `http`, `serde_json`, `base64`, `jiff` | Requests, JSON, days | |
| `md-5`, `flate2`, `encoding_rs` | Alipay only: numbers of certificates, statements | |
| `quick-xml` | Reading what banks say | |

Not used: SDKs of the providers for Rust, as they bring a network client with them and cover one provider each; `sepa`, which writes these files, too, and needs an older `quick-xml`; `x509-parser`, of which four fields would be used. Features leave out what is not needed: `sepa` alone has no cryptography in it.

Licence: Apache-2.0. The certificates and the key in `tests/data` are public ones of Alipay, from its software for Node.js (MIT).
