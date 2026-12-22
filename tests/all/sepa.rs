use payments::{
    About, Account, Address, Batch, Debit, Error, Reply, Scheme, Transfer, Turn, Verdict, debits,
    is_iban, replies, transfers,
};

fn batch() -> Batch {
    Batch {
        number: "2026-12-22-1".to_owned(),
        now: "2026-12-22T10:00:00Z".parse().unwrap(),
        day: "2026-12-23".parse().unwrap(),
        ours: account(
            "Möbel & Söhne GmbH",
            "DE89 3704 0044 0532 0130 00",
            "COBADEFFXXX",
        ),
        together: false,
    }
}

fn account(name: &str, iban: &str, bic: &str) -> Account {
    Account {
        name: name.to_owned(),
        iban: iban.to_owned(),
        bic: bic.to_owned(),
        address: None,
    }
}

fn transfer() -> Transfer {
    Transfer {
        number: "RE-26-1001".to_owned(),
        amount: 123_456,
        to: account("Jürgen Weiß", "FR1420041010050500013M02606", ""),
        text: "Invoice 1001 – thank you".to_owned(),
    }
}

fn debit() -> Debit {
    Debit {
        number: "D-1".to_owned(),
        amount: 999,
        from: account("Anna Łuczak", "PL61109010140000071219812874", ""),
        text: String::new(),
        mandate: "M-17".to_owned(),
        signed: "2026-01-02".parse().unwrap(),
        turn: Turn::Next,
    }
}

/// Checked once with the schemas of ISO 20022 and with the narrower ones of the German banks.
#[test]
fn a_file_of_transfers() {
    let swiss = Transfer {
        to: Account {
            address: Some(Address {
                street: "Bahnhofstraße".to_owned(),
                house: "1".to_owned(),
                code: "8001".to_owned(),
                town: "Zürich".to_owned(),
                country: "CH".to_owned(),
            }),
            ..account("Uhren AG", "CH93 0076 2011 6238 5295 7", "ubswchzh80a")
        },
        text: "RF18 5390 0754 7034".to_owned(),
        number: "RE-26-1002".to_owned(),
        amount: 5,
    };
    let file = transfers(&batch(), false, &[transfer(), swiss]).unwrap();
    assert_eq!(file, include_str!("../data/transfers.xml").trim_end());
    let instant = transfers(&batch(), true, &[transfer()]).unwrap();
    assert!(instant.contains("<LclInstrm><Cd>INST</Cd></LclInstrm>"));
}

#[test]
fn a_file_of_debits() {
    let first = Debit {
        turn: Turn::First,
        number: "D-2".to_owned(),
        text: "Tea".to_owned(),
        ..debit()
    };
    let third = Debit {
        number: "D-3".to_owned(),
        ..debit()
    };
    let list = [debit(), first, third];
    let file = debits(&batch(), "DE98ZZZ09999999999", Scheme::Core, &list).unwrap();
    assert_eq!(file, include_str!("../data/debits.xml").trim_end());
    let wrong = debits(&batch(), "DE99ZZZ09999999999", Scheme::Core, &list);
    assert_eq!(wrong.unwrap_err(), Error::BadField("creditor"));
}

#[test]
fn which_payment_is_wrong() {
    let bad = |change: fn(&mut Transfer)| {
        let mut second = transfer();
        second.number = "RE-26-1002".to_owned();
        change(&mut second);
        transfers(&batch(), false, &[transfer(), second]).unwrap_err()
    };
    assert_eq!(bad(|t| t.amount = 0), Error::BadLine(1, "amount"));
    assert_eq!(bad(|t| t.number.push('#')), Error::BadLine(1, "number"));
    assert_eq!(
        bad(|t| t.number = "a//b".to_owned()),
        Error::BadLine(1, "number")
    );
    assert_eq!(bad(|t| t.to.iban.push('1')), Error::BadLine(1, "iban"));
    assert_eq!(bad(|t| t.to.name.clear()), Error::BadLine(1, "name"));
    assert_eq!(
        bad(|t| t.to.bic = "ABC".to_owned()),
        Error::BadLine(1, "bic")
    );
    assert_eq!(bad(|t| t.text = "x".repeat(141)), Error::BadLine(1, "text"));
    let empty = transfers(&batch(), false, &[]);
    assert_eq!(empty.unwrap_err(), Error::BadField("list"));
    let mut foreign = batch();
    foreign.ours.iban = "DE00".to_owned();
    let foreign = transfers(&foreign, false, &[transfer()]);
    assert_eq!(foreign.unwrap_err(), Error::BadField("iban"));
    // A wrong debit is found by its place in the list, not in its group.
    let mut last = debit();
    last.amount = -1;
    last.number = "D-3".to_owned();
    let mut second = debit();
    second.number = "D-2".to_owned();
    last.turn = Turn::Last;
    let list = [debit(), second, last];
    let wrong = debits(&batch(), "DE98ZZZ09999999999", Scheme::Company, &list);
    assert_eq!(wrong.unwrap_err(), Error::BadLine(2, "amount"));
}

#[test]
fn ibans() {
    for good in [
        "GB33BUKB20201555555555",
        "NL91 ABNA 0417 1643 00",
        "be68539007547034",
        "NO9386011117947",
        "MT84MALT011000012345MTLCAST001S",
    ] {
        assert!(is_iban(good), "{good}");
    }
    for bad in [
        "",
        "DE",
        "DE89370400440532013001",
        "DE8937040044053201300",
        "D€89370400440532013000",
        "8937040044053201300000",
    ] {
        assert!(!is_iban(bad), "{bad}");
    }
}

#[test]
fn what_the_bank_says() {
    let file = r#"<?xml version="1.0"?><Document xmlns="urn:iso:std:iso:20022:tech:xsd:pain.002.001.10"><CstmrPmtStsRpt>
    <GrpHdr><MsgId>M</MsgId></GrpHdr>
    <OrgnlGrpInfAndSts><OrgnlMsgId>2026-12-22-1</OrgnlMsgId><OrgnlMsgNmId>pain.001</OrgnlMsgNmId></OrgnlGrpInfAndSts>
    <OrgnlPmtInfAndSts><OrgnlPmtInfId>2026-12-22-1-1</OrgnlPmtInfId><PmtInfSts>PART</PmtInfSts>
      <TxInfAndSts><OrgnlEndToEndId>RE-26-1001</OrgnlEndToEndId><TxSts>RJCT</TxSts>
        <StsRsnInf><Rsn><Cd>AC04</Cd></Rsn><AddtlInf>Closed &amp; gone</AddtlInf><AddtlInf>Sorry</AddtlInf></StsRsnInf><StsRsnInf><Rsn><Cd>AM04</Cd></Rsn></StsRsnInf></TxInfAndSts>
      <TxInfAndSts><OrgnlEndToEndId>RE-26-1002</OrgnlEndToEndId><TxSts>ACSC</TxSts></TxInfAndSts>
    </OrgnlPmtInfAndSts></CstmrPmtStsRpt></Document>"#;
    let reply = |number: &str, verdict, status: &str, reason: &str, text: &str| Reply {
        about: if number.is_empty() {
            About::Group
        } else {
            About::One
        },
        batch: "2026-12-22-1".to_owned(),
        group: "2026-12-22-1-1".to_owned(),
        number: number.to_owned(),
        verdict: Some(verdict),
        status: status.to_owned(),
        reasons: reason.split_whitespace().map(str::to_owned).collect(),
        text: text.to_owned(),
    };
    assert_eq!(
        replies(file.as_bytes(), 1_000).unwrap(),
        [
            reply("", Verdict::Partly, "PART", "", ""),
            reply(
                "RE-26-1001",
                Verdict::Refused,
                "RJCT",
                "AC04 AM04",
                "Closed & gone Sorry"
            ),
            reply("RE-26-1002", Verdict::Done, "ACSC", "", ""),
        ]
    );
    assert_eq!(replies(file.as_bytes(), 3).unwrap().len(), 3);
    assert_eq!(replies(file.as_bytes(), 2).unwrap_err(), Error::TooLarge);
    // One word that is not known does not hide the rest.
    let unknown = replies(file.replace("ACSC", "BLCK").as_bytes(), 1_000).unwrap();
    assert_eq!(
        (unknown[2].verdict, unknown[2].status.as_str()),
        (Some(Verdict::Unknown), "BLCK")
    );
    // One that does not say whose it is must not look as if all were refused.
    let nameless = file.replace("<OrgnlEndToEndId>RE-26-1001</OrgnlEndToEndId>", "");
    let nameless = replies(nameless.as_bytes(), 1_000).unwrap();
    assert_eq!(
        (nameless[1].about, nameless[1].number.as_str()),
        (About::One, "")
    );
    let two = file.replace("<TxSts>ACSC", "<TxSts>RJCT</TxSts><TxSts>ACSC");
    assert_eq!(replies(two.as_bytes(), 1_000).unwrap_err(), Error::Damaged);
    for cut in 0..file.len() - 1 {
        assert!(replies(&file.as_bytes()[..cut], 1_000).is_err(), "{cut}");
    }
    for bad in [
        "<a/>",
        "<!DOCTYPE a [<!ENTITY b \"c\">]><CstmrPmtStsRpt/>",
        "\u{0}",
    ] {
        assert!(replies(bad.as_bytes(), 1_000).is_err(), "{bad}");
    }
}

#[test]
fn numbers_and_texts_come_back_as_they_were() {
    let twice = transfers(&batch(), false, &[transfer(), transfer()]);
    assert_eq!(twice.unwrap_err(), Error::BadLine(1, "number"));
    let twice = debits(
        &batch(),
        "DE98ZZZ09999999999",
        Scheme::Core,
        &[debit(), debit()],
    );
    assert_eq!(twice.unwrap_err(), Error::BadLine(1, "number"));
    // Each of these becomes two letters.
    let long = |n| Transfer {
        text: "ß".repeat(n),
        ..transfer()
    };
    assert!(transfers(&batch(), false, &[long(70)]).is_ok());
    let cut = transfers(&batch(), false, &[long(71)]);
    assert_eq!(cut.unwrap_err(), Error::BadLine(0, "text"));
}
