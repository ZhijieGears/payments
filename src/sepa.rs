//! Files for banks: transfers and direct debits in euros, and what the bank says to them.

use jiff::Timestamp;
use jiff::civil::Date;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::error::Error;
use crate::money::decimal;

/// A file has no more payments than this: more than banks take in one.
const MOST: usize = 100_000;

/// An account and whose it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    /// The name.
    pub name: String,
    /// The IBAN, with or without blanks.
    pub iban: String,
    /// The BIC of the bank; may be empty.
    pub bic: String,
    /// Needed only if the bank is outside of the European Economic Area, as in Switzerland or the United Kingdom.
    pub address: Option<Address>,
}

/// Where somebody lives.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    /// The street without the number of the house; may be empty.
    pub street: String,
    /// The number of the house; may be empty.
    pub house: String,
    /// The postal code; may be empty.
    pub code: String,
    /// The town.
    pub town: String,
    /// Two capital letters.
    pub country: String,
}

/// What is the same for all payments of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// Your number for the file, never used twice: 30 letters at most.
    pub number: String,
    /// Now.
    pub now: Timestamp,
    /// The day it is to be carried out.
    pub day: Date,
    /// Our account.
    pub ours: Account,
    /// Whether the statement shows all payments as one sum.
    pub together: bool,
}

/// Money we send.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transfer {
    /// Your number for it, which whoever gets it sees too: 35 letters at most.
    pub number: String,
    /// In cents.
    pub amount: i64,
    /// Who gets it.
    pub to: Account,
    /// What it is for: 140 letters at most, or a reference that begins with `RF`.
    pub text: String,
}

/// Money we fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Debit {
    /// Your number for it, which whoever pays sees too: 35 letters at most.
    pub number: String,
    /// In cents.
    pub amount: i64,
    /// Who pays.
    pub from: Account,
    /// What it is for: 140 letters at most, or a reference that begins with `RF`.
    pub text: String,
    /// The number of the mandate they signed: 35 letters at most.
    pub mandate: String,
    /// When they signed it.
    pub signed: Date,
    /// Which one it is.
    pub turn: Turn,
}

/// Which debit of a mandate it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Turn {
    /// The first of several. Banks take [`Turn::Next`] for it as well.
    First,
    /// One of several.
    Next,
    /// The last of several.
    Last,
    /// The only one.
    Only,
}

/// Between whom it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scheme {
    /// Everybody: they can have it back for 8 weeks.
    Core,
    /// Between companies: they cannot have it back, and their bank has to know the mandate.
    Company,
}

/// How far something in a file is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// The bank has it, but has not looked at it yet, or waits for somebody.
    Waiting,
    /// The bank took it.
    Accepted,
    /// Of what is in it some was taken, some not: see what is said to each.
    Partly,
    /// Carried out.
    Done,
    /// Will not be carried out.
    Refused,
    /// The bank has a word for it that is not known here: see `status`.
    Unknown,
}

/// What a reply is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum About {
    /// All that is in the file.
    File,
    /// A group in it.
    Group,
    /// One payment.
    One,
}

/// What the bank says to a file, a group or a payment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    /// What it is about.
    pub about: About,
    /// Your number of the file.
    pub batch: String,
    /// The group in the file: that of the file with `-1`, `-2` behind it. Empty if it is about all.
    pub group: String,
    /// Your number of the payment. Empty if it is about the whole group or file, or if the bank does not say which one it means: then ask it.
    pub number: String,
    /// How far it is. None if the bank says only why something is so.
    pub verdict: Option<Verdict>,
    /// The same in the word of the bank, as `RJCT`; empty if there is none.
    pub status: String,
    /// The codes of the bank for why, as `AC04`: the account is closed.
    pub reasons: Vec<String>,
    /// What it says besides.
    pub text: String,
}

/// Whether an IBAN can be right: its letters, its length if the country is known, and its check digits.
pub fn is_iban(text: &str) -> bool {
    iban(text).is_some()
}

/// Without blanks and in capital letters, if it can be right.
fn iban(text: &str) -> Option<String> {
    let kept = text.chars().filter(|c| *c != ' ');
    let text: String = kept.map(|c| c.to_ascii_uppercase()).collect();
    let country = text.get(..2)?;
    let long = match country {
        "NO" => 15,
        "BE" => 16,
        "DK" | "FI" | "FO" | "GL" | "NL" => 18,
        "MK" | "SI" => 19,
        "AT" | "BA" | "EE" | "LT" | "LU" | "XK" => 20,
        "CH" | "HR" | "LI" | "LV" => 21,
        "BG" | "DE" | "GB" | "GE" | "IE" | "ME" | "RS" => 22,
        "AE" | "GI" | "IL" => 23,
        "AD" | "CZ" | "ES" | "MD" | "SA" | "SE" | "SK" | "VA" => 24,
        "PT" => 25,
        "IS" | "TR" => 26,
        "FR" | "GR" | "IT" | "MC" | "SM" => 27,
        "AL" | "CY" | "HU" | "PL" => 28,
        "MT" => 31,
        _ => text.len().clamp(15, 34),
    };
    let fine = text.len() == long
        && check_digits(&text)
        && country.bytes().all(|b| b.is_ascii_uppercase());
    fine.then_some(text)
}

/// Letters count as 10 to 35, the first four go to the end, and what is left by 97 is 1.
fn check_digits(text: &str) -> bool {
    let Some((head, tail)) = text.split_at_checked(4) else {
        return false;
    };
    if !head.bytes().skip(2).all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut left = 0;
    for letter in tail.chars().chain(head.chars()) {
        let Some(value) = letter.to_digit(36) else {
            return false;
        };
        left = if value < 10 {
            (left * 10 + value) % 97
        } else {
            (left * 100 + value) % 97
        };
    }
    left == 1
}

/// A file of transfers in euros: ISO 20022 `pain.001.001.09`. `instant` is within ten seconds, if our bank offers it.
pub fn transfers(batch: &Batch, instant: bool, list: &[Transfer]) -> Result<String, Error> {
    alone(list.iter().map(|one| one.number.as_str()))?;
    let ours = account(&batch.ours).map_err(Error::BadField)?;
    let mut out = File::begin("pain.001.001.09", "CstmrCdtTrfInitn", batch, list.len())?;
    let sum = sum(list.iter().map(|t| t.amount))?;
    out.head(batch, list.len(), sum);
    out.group(batch, 1, "TRF", list.len(), sum);
    out.0.push_str("<PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl>");
    if instant {
        out.0.push_str("<LclInstrm><Cd>INST</Cd></LclInstrm>");
    }
    out.0.push_str("</PmtTpInf><ReqdExctnDt>");
    out.tag("Dt", &batch.day.to_string());
    out.0.push_str("</ReqdExctnDt>");
    out.party("Dbtr", &ours, true);
    out.bank("DbtrAgt", &ours);
    out.0.push_str("<ChrgBr>SLEV</ChrgBr>");
    for (line, one) in list.iter().enumerate() {
        let bad = |field| Error::BadLine(line, field);
        let theirs = account(&one.to).map_err(bad)?;
        out.0.push_str("<CdtTrfTxInf><PmtId>");
        out.tag("EndToEndId", number(&one.number, 35).ok_or(bad("number"))?);
        out.0.push_str("</PmtId><Amt>");
        out.amount(one.amount);
        out.0.push_str("</Amt>");
        if !theirs.bic.is_empty() {
            out.bank("CdtrAgt", &theirs);
        }
        out.party("Cdtr", &theirs, true);
        out.text(&one.text).map_err(bad)?;
        out.0.push_str("</CdtTrfTxInf>");
    }
    out.0.push_str("</PmtInf></CstmrCdtTrfInitn></Document>");
    Ok(out.0)
}

/// A file of direct debits in euros: ISO 20022 `pain.008.001.08`. `creditor` is the number that lets us fetch money, as `DE98ZZZ09999999999`.
pub fn debits(
    batch: &Batch,
    creditor: &str,
    scheme: Scheme,
    list: &[Debit],
) -> Result<String, Error> {
    alone(list.iter().map(|one| one.number.as_str()))?;
    let ours = account(&batch.ours).map_err(Error::BadField)?;
    // The three letters after the check digits are ours to choose and do not count.
    let plain = [creditor.get(..4), creditor.get(7..)];
    let plain: String = plain.into_iter().flatten().collect();
    if !(9..=35).contains(&creditor.len())
        || !creditor.bytes().all(|b| b.is_ascii_alphanumeric())
        || !check_digits(&plain.to_ascii_uppercase())
    {
        return Err(Error::BadField("creditor"));
    }
    let mut out = File::begin("pain.008.001.08", "CstmrDrctDbtInitn", batch, list.len())?;
    out.head(batch, list.len(), sum(list.iter().map(|d| d.amount))?);
    let mut group = 0;
    for turn in [Turn::First, Turn::Next, Turn::Last, Turn::Only] {
        let these = || list.iter().enumerate().filter(|(_, d)| d.turn == turn);
        let count = these().count();
        if count == 0 {
            continue;
        }
        group += 1;
        out.group(
            batch,
            group,
            "DD",
            count,
            sum(these().map(|(_, d)| d.amount))?,
        );
        out.0
            .push_str("<PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl><LclInstrm>");
        out.tag(
            "Cd",
            if scheme == Scheme::Core {
                "CORE"
            } else {
                "B2B"
            },
        );
        out.0.push_str("</LclInstrm>");
        let turn = match turn {
            Turn::First => "FRST",
            Turn::Next => "RCUR",
            Turn::Last => "FNAL",
            Turn::Only => "OOFF",
        };
        out.tag("SeqTp", turn);
        out.0.push_str("</PmtTpInf>");
        out.tag("ReqdColltnDt", &batch.day.to_string());
        out.party("Cdtr", &ours, true);
        out.bank("CdtrAgt", &ours);
        out.0
            .push_str("<ChrgBr>SLEV</ChrgBr><CdtrSchmeId><Id><PrvtId><Othr>");
        out.tag("Id", &creditor.to_ascii_uppercase());
        out.0
            .push_str("<SchmeNm><Prtry>SEPA</Prtry></SchmeNm></Othr></PrvtId></Id></CdtrSchmeId>");
        for (line, one) in these() {
            let bad = |field| Error::BadLine(line, field);
            let theirs = account(&one.from).map_err(bad)?;
            out.0.push_str("<DrctDbtTxInf><PmtId>");
            out.tag("EndToEndId", number(&one.number, 35).ok_or(bad("number"))?);
            out.0.push_str("</PmtId>");
            out.amount(one.amount);
            out.0.push_str("<DrctDbtTx><MndtRltdInf>");
            out.tag("MndtId", number(&one.mandate, 35).ok_or(bad("mandate"))?);
            out.tag("DtOfSgntr", &one.signed.to_string());
            out.0.push_str("</MndtRltdInf></DrctDbtTx>");
            out.bank("DbtrAgt", &theirs);
            out.party("Dbtr", &theirs, true);
            out.text(&one.text).map_err(bad)?;
            out.0.push_str("</DrctDbtTxInf>");
        }
        out.0.push_str("</PmtInf>");
    }
    out.0.push_str("</CstmrDrctDbtInitn></Document>");
    Ok(out.0)
}

/// The bank tells by the number which one it means: none may be there twice.
fn alone<'a>(numbers: impl Iterator<Item = &'a str>) -> Result<(), Error> {
    let mut seen = std::collections::HashSet::new();
    for (line, number) in numbers.enumerate() {
        if !seen.insert(number.trim()) {
            return Err(Error::BadLine(line, "number"));
        }
    }
    Ok(())
}

/// The sum, if each one is one that banks take; else says which is not.
fn sum(amounts: impl Iterator<Item = i64>) -> Result<i64, Error> {
    let mut all: i64 = 0;
    for (line, amount) in amounts.enumerate() {
        if !(1..=99_999_999_999).contains(&amount) {
            return Err(Error::BadLine(line, "amount"));
        }
        all = all.saturating_add(amount);
    }
    Ok(all)
}

/// A number as banks take it: letters, digits and a few signs, no slash at the ends and no two together.
fn number(text: &str, most: usize) -> Option<&str> {
    let fine = |b: u8| b.is_ascii_alphanumeric() || b"/-?:().,'+ ".contains(&b);
    let good = !text.is_empty()
        && text.len() <= most
        && text.trim() == text
        && text.bytes().all(fine)
        && !text.starts_with('/')
        && !text.ends_with('/')
        && !text.contains("//");
    good.then_some(text)
}

/// Checked, and written as banks take it.
fn account(account: &Account) -> Result<Account, &'static str> {
    let bic = account.bic.trim().to_ascii_uppercase();
    let letters = bic.bytes().take(6).all(|b| b.is_ascii_uppercase());
    let rest = bic.bytes().all(|b| b.is_ascii_alphanumeric());
    if !matches!(bic.len(), 0 | 8 | 11) || !letters || !rest {
        return Err("bic");
    }
    let name = latin(&account.name, 70);
    if name.is_empty() {
        return Err("name");
    }
    let address = match &account.address {
        None => None,
        Some(address) => {
            let out = Address {
                street: latin(&address.street, 70),
                house: latin(&address.house, 16),
                code: latin(&address.code, 16),
                town: latin(&address.town, 35),
                country: address.country.clone(),
            };
            let country = out.country.bytes().all(|b| b.is_ascii_uppercase());
            if out.town.is_empty() || out.country.len() != 2 || !country {
                return Err("address");
            }
            Some(out)
        }
    };
    Ok(Account {
        name,
        iban: iban(&account.iban).ok_or("iban")?,
        bic,
        address,
    })
}

/// With the letters every bank has to take, and no longer than so many: `Müller & Söhne` is `Mueller + Soehne`.
fn latin(text: &str, most: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.trim().chars() {
        let plain = match letter {
            'a'..='z' | 'A'..='Z' | '0'..='9' => {
                out.push(letter);
                continue;
            }
            '/' | '-' | '?' | ':' | '(' | ')' | '.' | ',' | '\'' | '+' | ' ' => {
                out.push(letter);
                continue;
            }
            'ä' | 'æ' => "ae",
            'ö' | 'œ' => "oe",
            'ü' => "ue",
            'Ä' | 'Æ' => "Ae",
            'Ö' | 'Œ' => "Oe",
            'Ü' => "Ue",
            'ß' => "ss",
            'ẞ' => "SS",
            '&' => "+",
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'À' | 'Á' | 'Â' | 'Ã' | 'Å' | 'Ā' | 'Ă' | 'Ą' => "A",
            'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => "c",
            'Ç' | 'Ć' | 'Č' | 'Ĉ' | 'Ċ' => "C",
            'ď' | 'đ' | 'ð' => "d",
            'Ď' | 'Đ' | 'Ð' => "D",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ė' | 'Ę' | 'Ě' => "E",
            'ğ' | 'ģ' | 'ġ' | 'ĝ' => "g",
            'Ğ' | 'Ģ' | 'Ġ' | 'Ĝ' => "G",
            'ħ' | 'ĥ' => "h",
            'Ħ' | 'Ĥ' => "H",
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => "i",
            'Ì' | 'Í' | 'Î' | 'Ï' | 'Ī' | 'Į' | 'İ' => "I",
            'ķ' => "k",
            'Ķ' => "K",
            'ł' | 'ĺ' | 'ļ' | 'ľ' => "l",
            'Ł' | 'Ĺ' | 'Ļ' | 'Ľ' => "L",
            'ñ' | 'ń' | 'ň' | 'ņ' => "n",
            'Ñ' | 'Ń' | 'Ň' | 'Ņ' => "N",
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' | 'ő' => "o",
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ø' | 'Ō' | 'Ő' => "O",
            'ŕ' | 'ř' => "r",
            'Ŕ' | 'Ř' => "R",
            'ś' | 'š' | 'ş' | 'ș' => "s",
            'Ś' | 'Š' | 'Ş' | 'Ș' => "S",
            'ť' | 'ţ' | 'ț' => "t",
            'Ť' | 'Ţ' | 'Ț' => "T",
            'þ' => "th",
            'Þ' => "Th",
            'ù' | 'ú' | 'û' | 'ū' | 'ů' | 'ű' | 'ų' => "u",
            'Ù' | 'Ú' | 'Û' | 'Ū' | 'Ů' | 'Ű' | 'Ų' => "U",
            'ý' | 'ÿ' => "y",
            'Ý' | 'Ÿ' => "Y",
            'ź' | 'ż' | 'ž' => "z",
            'Ź' | 'Ż' | 'Ž' => "Z",
            '’' | '‘' | '`' | '´' => "'",
            '–' | '—' | '_' => "-",
            '€' => "EUR",
            _ if letter.is_whitespace() => " ",
            _ => ".",
        };
        out.push_str(plain);
    }
    out.truncate(most);
    out.trim_end().to_owned()
}

/// A file as it is written.
struct File(String);

impl File {
    fn begin(kind: &str, name: &str, batch: &Batch, count: usize) -> Result<Self, Error> {
        if number(&batch.number, 30).is_none() {
            return Err(Error::BadField("number"));
        }
        if count == 0 {
            return Err(Error::BadField("list"));
        }
        if count > MOST {
            return Err(Error::TooLarge);
        }
        let mut out = String::with_capacity(1_000 + count * 500);
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str(&format!(
            "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:{kind}\"><{name}>"
        ));
        Ok(Self(out))
    }

    /// What is in it has no `<` and no `&`.
    fn tag(&mut self, name: &str, text: &str) {
        for part in ["<", name, ">", text, "</", name, ">"] {
            self.0.push_str(part);
        }
    }

    fn sums(&mut self, count: usize, sum: i64) {
        self.tag("NbOfTxs", &count.to_string());
        self.tag("CtrlSum", &decimal(sum, "EUR"));
    }

    fn head(&mut self, batch: &Batch, count: usize, sum: i64) {
        self.0.push_str("<GrpHdr>");
        self.tag("MsgId", &batch.number);
        self.tag(
            "CreDtTm",
            &batch.now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string(),
        );
        self.sums(count, sum);
        self.0.push_str("<InitgPty>");
        self.tag("Nm", &latin(&batch.ours.name, 70));
        self.0.push_str("</InitgPty></GrpHdr>");
    }

    fn group(&mut self, batch: &Batch, group: usize, way: &str, count: usize, sum: i64) {
        self.0.push_str("<PmtInf>");
        self.tag("PmtInfId", &format!("{}-{group}", batch.number));
        self.tag("PmtMtd", way);
        self.tag("BtchBookg", if batch.together { "true" } else { "false" });
        self.sums(count, sum);
    }

    fn amount(&mut self, amount: i64) {
        self.0.push_str("<InstdAmt Ccy=\"EUR\">");
        self.0.push_str(&decimal(amount, "EUR"));
        self.0.push_str("</InstdAmt>");
    }

    /// Who, and which account.
    fn party(&mut self, name: &str, one: &Account, with_account: bool) {
        self.0.push_str(&format!("<{name}>"));
        self.tag("Nm", &one.name);
        if let Some(address) = &one.address {
            self.0.push_str("<PstlAdr>");
            for (name, text) in [
                ("StrtNm", &address.street),
                ("BldgNb", &address.house),
                ("PstCd", &address.code),
                ("TwnNm", &address.town),
                ("Ctry", &address.country),
            ] {
                if !text.is_empty() {
                    self.tag(name, text);
                }
            }
            self.0.push_str("</PstlAdr>");
        }
        self.0.push_str(&format!("</{name}>"));
        if with_account {
            self.0.push_str(&format!("<{name}Acct><Id>"));
            self.tag("IBAN", &one.iban);
            self.0.push_str(&format!("</Id></{name}Acct>"));
        }
    }

    fn bank(&mut self, name: &str, one: &Account) {
        self.0.push_str(&format!("<{name}><FinInstnId>"));
        if one.bic.is_empty() {
            self.0.push_str("<Othr><Id>NOTPROVIDED</Id></Othr>");
        } else {
            self.tag("BICFI", &one.bic);
        }
        self.0.push_str(&format!("</FinInstnId></{name}>"));
    }

    fn text(&mut self, text: &str) -> Result<(), &'static str> {
        let blankless: String = text.chars().filter(|c| *c != ' ').collect();
        // As it is written: some letters become two.
        let written = latin(text, usize::MAX);
        if written.chars().count() > 140 {
            return Err("text");
        }
        if text.trim().is_empty() {
            return Ok(());
        }
        self.0.push_str("<RmtInf>");
        if blankless.starts_with("RF")
            && (5..=25).contains(&blankless.len())
            && blankless.is_ascii()
            && check_digits(&blankless)
        {
            self.0
                .push_str("<Strd><CdtrRefInf><Tp><CdOrPrtry><Cd>SCOR</Cd></CdOrPrtry></Tp>");
            self.tag("Ref", &blankless);
            self.0.push_str("</CdtrRefInf></Strd>");
        } else {
            self.tag("Ustrd", &written);
        }
        self.0.push_str("</RmtInf>");
        Ok(())
    }
}

/// What a bank says to a file: ISO 20022 `pain.002`, in any version. `most` is how many replies there may be.
pub fn replies(file: &[u8], most: usize) -> Result<Vec<Reply>, Error> {
    let file = std::str::from_utf8(file).map_err(|_| Error::Damaged)?;
    let mut reader = Reader::from_str(file);
    let mut out: Vec<Reply> = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut text = String::new();
    let (mut batch, mut group) = (String::new(), String::new());
    let mut known = false;
    loop {
        match reader.read_event().map_err(|_| Error::Damaged)? {
            Event::Start(tag) => {
                let name = tag.local_name().as_ref().to_owned();
                if path.len() > 32 {
                    return Err(Error::Damaged);
                }
                known |= name == "CstmrPmtStsRpt" || name.starts_with("pain.002");
                if name == "OrgnlPmtInfAndSts" {
                    group.clear();
                }
                let about = match name.as_str() {
                    "OrgnlGrpInfAndSts" => Some(About::File),
                    "OrgnlPmtInfAndSts" => Some(About::Group),
                    "TxInfAndSts" => Some(About::One),
                    _ => None,
                };
                if let Some(about) = about {
                    // A group with nothing to say itself only holds what is said to its payments.
                    out.pop_if(|last| last.is_empty());
                    if out.len() > most {
                        return Err(Error::TooLarge);
                    }
                    out.push(Reply {
                        about,
                        batch: batch.clone(),
                        group: group.clone(),
                        number: String::new(),
                        verdict: None,
                        status: String::new(),
                        reasons: Vec::new(),
                        text: String::new(),
                    });
                }
                path.push(name);
                text.clear();
            }
            Event::Text(part) => {
                text.push_str(&part.xml_content(quick_xml::XmlVersion::Implicit1_0))
            }
            Event::GeneralRef(part) => text.push(match part.as_ref() {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => part
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .ok_or(Error::Damaged)?,
            }),
            Event::CData(part) => text.push_str(part.as_ref()),
            Event::End(_) => {
                let name = path.pop().ok_or(Error::Damaged)?;
                let said = std::mem::take(&mut text);
                let said = said.trim();
                let above = path.last().map_or("", String::as_str);
                let Some(last) = out.last_mut() else {
                    continue;
                };
                match (above, name.as_str()) {
                    ("OrgnlGrpInfAndSts", "OrgnlMsgId") => {
                        batch = said.to_owned();
                        last.batch = batch.clone();
                    }
                    ("OrgnlPmtInfAndSts", "OrgnlPmtInfId") => {
                        group = said.to_owned();
                        last.group = group.clone();
                    }
                    ("TxInfAndSts", "OrgnlEndToEndId") => last.number = said.to_owned(),
                    (_, "GrpSts" | "PmtInfSts" | "TxSts") => {
                        if last.verdict.is_some() {
                            return Err(Error::Damaged);
                        }
                        last.verdict = Some(verdict(said));
                        last.status = said.to_owned();
                    }
                    ("Rsn", "Cd" | "Prtry") if path.iter().any(|p| p == "StsRsnInf") => {
                        last.reasons.push(said.to_owned());
                    }
                    ("StsRsnInf", "AddtlInf") => {
                        if !last.text.is_empty() {
                            last.text.push(' ');
                        }
                        last.text.push_str(said);
                    }
                    _ => {}
                }
            }
            Event::DocType(_) => return Err(Error::Damaged),
            Event::Eof => break,
            _ => {}
        }
    }
    if !known || !path.is_empty() {
        return Err(Error::Damaged);
    }
    out.pop_if(|last| last.is_empty());
    if out.len() > most {
        return Err(Error::TooLarge);
    }
    Ok(out)
}

impl Reply {
    fn is_empty(&self) -> bool {
        self.verdict.is_none() && self.reasons.is_empty() && self.number.is_empty()
    }
}

fn verdict(code: &str) -> Verdict {
    match code {
        "RCVD" | "PDNG" | "PATC" => Verdict::Waiting,
        "ACTC" | "ACCP" | "ACSP" | "ACWC" | "ACWP" | "ACFC" => Verdict::Accepted,
        "PART" => Verdict::Partly,
        "ACSC" | "ACCC" => Verdict::Done,
        "RJCT" | "CANC" => Verdict::Refused,
        _ => Verdict::Unknown,
    }
}
