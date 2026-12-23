//! What is asked and what comes back, the same for all providers.

use std::fmt;

use http::{Request, Response};
use jiff::Timestamp;
use jiff::civil::Date;

use crate::error::Error;

/// What is new with every call: the time, and chance. Both come from the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// Now.
    pub now: Timestamp,
    /// 16 to 32 letters and digits nobody can guess, other ones every time.
    pub random: String,
}

/// What is to be paid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order {
    /// Your number for it, never used twice: with the same number the same order is meant. 6 to 32 letters, digits, `-` and `_`.
    pub number: String,
    /// In the smallest unit of the currency.
    pub amount: i64,
    /// Three capital letters.
    pub currency: String,
    /// What the customer sees: what it is for.
    pub title: String,
    /// It can be paid until then. Without it, as long as the provider has it.
    pub until: Option<Timestamp>,
    /// Where the provider sends what happened: an address with https. Not for Stripe, where it is set once for all.
    pub notify: String,
    /// Where the customer comes back to.
    pub back: String,
}

/// Where the customer is.
///
/// `Debug` does not show the code of `Shown`: whoever has it can collect with it.
#[derive(Clone, PartialEq, Eq)]
pub enum Way {
    /// In front of a browser on a computer.
    Web,
    /// In the browser of a phone.
    Phone {
        /// Their address on the net.
        ip: String,
    },
    /// Scans what we show.
    Scan,
    /// Shows a code on the phone, which we have scanned.
    Shown {
        /// What was in it.
        code: String,
    },
    /// Is in the app of the provider: a page or small program opened there.
    Inside {
        /// Who they are to the provider: the openid.
        payer: String,
    },
    /// Is in an app of ours.
    App,
}

impl fmt::Debug for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Web => f.write_str("Web"),
            Self::Phone { ip } => f.debug_struct("Phone").field("ip", ip).finish(),
            Self::Scan => f.write_str("Scan"),
            Self::Shown { .. } => f.debug_struct("Shown").finish_non_exhaustive(),
            Self::Inside { payer } => f.debug_struct("Inside").field("payer", payer).finish(),
            Self::App => f.write_str("App"),
        }
    }
}

/// How to begin a payment.
#[derive(Debug)]
#[allow(
    clippy::large_enum_variant,
    reason = "there is one at a time, and it is taken apart at once"
)]
pub enum Collect {
    /// Send this, and give the answer to `collected`.
    Send(Request<Vec<u8>>),
    /// Nothing has to be sent.
    Ready(Start),
}

/// A payment that has begun.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    /// The number of the provider, if there is one yet: keep it.
    pub id: String,
    /// What comes next.
    pub go: Go,
}

/// What comes next.
///
/// `Debug` does not show what is in `Hand`: it may be a secret of the payment.
#[derive(Clone, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "there is one at a time, and it is taken apart at once"
)]
pub enum Go {
    /// Send the customer to this address.
    Open(String),
    /// Show this as a QR code.
    Show(String),
    /// Hand this over to the program at the customer, which gives it to that of the provider.
    Hand(String),
    /// Nothing: it was tried at once.
    Done(Payment),
}

impl fmt::Debug for Go {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(address) => f.debug_tuple("Open").field(address).finish(),
            Self::Show(code) => f.debug_tuple("Show").field(code).finish(),
            Self::Hand(_) => f.debug_tuple("Hand").finish_non_exhaustive(),
            Self::Done(payment) => f.debug_tuple("Done").field(payment).finish(),
        }
    }
}

/// Which payment, refund or payout: by your number, by that of the provider, or both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Which {
    /// Your number.
    pub number: String,
    /// The number of the provider; empty if it is not known.
    pub id: String,
}

/// How far a payment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// Nobody has paid yet.
    Open,
    /// On the way: the customer is still at it, or their bank.
    Moving,
    /// Paid. It stays so if it is paid back later.
    Paid,
    /// Will never be paid.
    Closed,
}

/// A payment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payment {
    /// Your number for the order; empty if the provider does not say it.
    pub number: String,
    /// The number of the provider.
    pub id: String,
    /// How far it is.
    pub state: State,
    /// What was to be paid. None if the provider does not say it.
    pub amount: Option<i64>,
    /// Three capital letters; empty if the provider does not say it.
    pub currency: String,
    /// What of it was paid back so far, if the provider says it.
    pub refunded: Option<i64>,
    /// Who paid, as the provider knows them.
    pub payer: String,
    /// When it was paid.
    pub at: Option<Timestamp>,
    /// Why it was not.
    pub failure: Option<Said>,
}

impl Payment {
    /// Whether this order is paid by it: the state, the number, the amount and the currency. A provider says what was paid, not whether it was enough.
    ///
    /// False as well if it says no number, amount or currency.
    pub fn settles(&self, order: &Order) -> bool {
        self.state == State::Paid
            && self.number == order.number
            && self.amount == Some(order.amount)
            && self.currency == order.currency
    }
}

/// What is to be paid back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Back {
    /// Your number for the refund, never used twice.
    pub number: String,
    /// The payment.
    pub payment: Which,
    /// How much of it, in the smallest unit.
    pub amount: i64,
    /// How much was paid.
    pub paid: i64,
    /// Three capital letters.
    pub currency: String,
    /// Why; some providers show it to the customer.
    pub reason: String,
    /// Where the provider sends what happened; may be empty.
    pub notify: String,
}

/// How far a refund or payout is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sent {
    /// Somebody has to do something first: whoever gets it, or, if there is a `failure`, we.
    Waiting,
    /// On the way.
    Moving,
    /// Arrived, as far as the provider knows.
    Done,
    /// Did not arrive, and we have it still or again.
    Failed,
}

/// A refund.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refund {
    /// Your number for it; empty if the provider does not say it.
    pub number: String,
    /// The number of the provider; empty if it has none.
    pub id: String,
    /// The payment.
    pub payment: Which,
    /// How far it is.
    pub state: Sent,
    /// How much. None if the provider does not say it.
    pub amount: Option<i64>,
    /// Three capital letters; empty if the provider does not say it.
    pub currency: String,
    /// When it arrived.
    pub at: Option<Timestamp>,
    /// Why it did not.
    pub failure: Option<Said>,
}

/// Money we pay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pay {
    /// Your number for it, never used twice.
    pub number: String,
    /// In the smallest unit of the currency.
    pub amount: i64,
    /// Three capital letters.
    pub currency: String,
    /// Who gets it, as the provider knows them.
    pub to: String,
    /// Their name: then it is only paid if it is theirs.
    pub name: String,
    /// What they see.
    pub title: String,
    /// What sort of payment it is, if the provider wants to know.
    pub scene: String,
    /// What the provider wants to know of this sort of payment: names and values.
    pub facts: Vec<(String, String)>,
    /// Where the provider sends what happened; may be empty.
    pub notify: String,
}

/// Money we paid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payout {
    /// Your number for it; empty if the provider does not say it.
    pub number: String,
    /// The number of the provider.
    pub id: String,
    /// How far it is.
    pub state: Sent,
    /// How much. None if the provider does not say it.
    pub amount: Option<i64>,
    /// Three capital letters; empty if the provider does not say it.
    pub currency: String,
    /// When it arrived, or changed last.
    pub at: Option<Timestamp>,
    /// Why it did not arrive.
    pub failure: Option<Said>,
    /// For the program at whoever gets it, so that they can accept it; else empty.
    pub hand: String,
}

/// That we may collect again and again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agree {
    /// Your number for it, never used twice. Letters and digits only, 32 at most.
    pub number: String,
    /// What the customer sees.
    pub title: String,
    /// How much at most each time, in the smallest unit.
    pub most: i64,
    /// Three capital letters.
    pub currency: String,
    /// How often.
    pub every: Every,
    /// The first day.
    pub first: Date,
    /// Where the provider sends what happened.
    pub notify: String,
    /// Where the customer comes back to.
    pub back: String,
}

/// How often.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Every {
    /// So many days.
    Days(u32),
    /// So many months, always on the same day, up to the 28th.
    Months(u32),
}

/// An agreement to collect again and again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agreement {
    /// Your number for it; empty if the provider does not say it.
    pub number: String,
    /// The number of the provider: give it to `find_agreement` and, once it is valid, to `charge`.
    pub id: String,
    /// Whether we may collect.
    pub valid: bool,
    /// Since when it is as it is, if the provider says it.
    pub at: Option<Timestamp>,
}

/// What the provider says to a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer<T> {
    /// It did it, and this came of it.
    Done(T),
    /// It did not and will not: nothing has changed.
    Refused(Why, Said),
    /// Nobody knows whether it did. Send the same once more, with the same number, or ask how far it is.
    Unknown(Said),
}

impl<T> Answer<T> {
    /// The same with something else in it.
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> Answer<U> {
        match self {
            Self::Done(value) => Answer::Done(change(value)),
            Self::Refused(why, said) => Answer::Refused(why, said),
            Self::Unknown(said) => Answer::Unknown(said),
        }
    }
}

/// Why a provider refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// There is no such payment, refund or payout.
    NotFound,
    /// Your number was used already, with something else in it or for something that is over.
    Used,
    /// The customer or their bank did not want to, or has not enough.
    Declined,
    /// We have not enough at the provider.
    Funds,
    /// Our keys, our signature or our rights: nothing will work until somebody has put it right.
    Rights,
    /// What we asked for cannot be done.
    Wrong,
}

impl Why {
    /// Its name in small letters.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::Used => "used",
            Self::Declined => "declined",
            Self::Funds => "funds",
            Self::Rights => "rights",
            Self::Wrong => "wrong",
        }
    }
}

/// What a provider said, in its own words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// Its code.
    pub code: String,
    /// Its text: for those who look after the system, not for customers.
    pub text: String,
    /// Its number of this request, which it asks for if one has a question; may be empty.
    pub trace: String,
}

/// Something a provider sent us by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Its number: the same one may come several times.
    pub id: String,
    /// When it was sent.
    pub at: Option<Timestamp>,
    /// What happened.
    pub what: What,
}

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Something with a payment.
    Payment(Payment),
    /// Something with a refund.
    Refund(Refund),
    /// Something with money we paid.
    Payout(Payout),
    /// Something with an agreement.
    Agreement(Agreement),
    /// A customer has their bank take a payment back: answer in time, or it is lost.
    Dispute {
        /// The payment.
        payment: Which,
        /// How much.
        amount: i64,
        /// Three capital letters.
        currency: String,
        /// Until when it can be answered.
        until: Option<Timestamp>,
        /// Why, as the provider calls it.
        reason: String,
    },
    /// Something else, by the name of the provider: nothing has to be done.
    Other(String),
}

/// What moved money.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A payment.
    Payment,
    /// A refund.
    Refund,
    /// Anything else: fees by themselves, payouts to our bank, disputes.
    Other,
}

/// A line of the statement of a provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// What moved it.
    pub kind: Kind,
    /// Your number of the payment or refund; empty if it has none.
    pub number: String,
    /// The number of the provider.
    pub id: String,
    /// The payment a refund is of; else the same as `number` and `id`.
    pub payment: Which,
    /// Above nought if it came in, below if it went out; before the fee.
    pub amount: i64,
    /// What the provider kept of it; below nought if it gave some back.
    pub fee: i64,
    /// Three capital letters.
    pub currency: String,
    /// When.
    pub at: Timestamp,
    /// What it was for.
    pub title: String,
}

/// The next request for a statement.
#[derive(Debug)]
pub struct Step {
    /// Send this, and give the answer to `billed` together with the step.
    pub request: Request<Vec<u8>>,
    pub(crate) then: Then,
}

/// What a step gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Then {
    /// The address of a file.
    Address,
    /// The file, with the check sum it has to have.
    File(String),
    /// Lines, and what they were asked for.
    Page(String),
}

/// A part of a statement.
#[derive(Debug)]
pub struct Part {
    /// Its lines.
    pub rows: Vec<Row>,
    /// How to get the rest; None if this was all.
    pub next: Option<Step>,
}

/// A provider: what they all can do, each in its own way.
///
/// For every matter there are two functions: one says what to send, the other what the answer means. Nothing is sent from here.
pub trait Provider {
    /// Begins a payment.
    fn collect(&self, order: &Order, way: &Way, call: &Call) -> Result<Collect, Error>;
    /// What the answer to [`Provider::collect`] means.
    fn collected(
        &self,
        order: &Order,
        way: &Way,
        answer: &Response<Vec<u8>>,
        call: &Call,
    ) -> Answer<Start>;

    /// Asks how far a payment is.
    fn find(&self, payment: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// What the answer to [`Provider::find`] or [`Provider::charge`] means.
    fn found(&self, answer: &Response<Vec<u8>>) -> Answer<Payment>;

    /// Closes a payment nobody has paid, so that nobody can any more.
    fn close(&self, payment: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// What the answer to [`Provider::close`] means.
    fn closed(&self, answer: &Response<Vec<u8>>) -> Answer<()>;

    /// Pays back a payment or a part of it.
    fn refund(&self, back: &Back, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// Asks how far a refund is.
    fn find_refund(
        &self,
        payment: &Which,
        refund: &Which,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error>;
    /// What the answer to [`Provider::refund`] or [`Provider::find_refund`] means. `number` is yours of the refund: an answer about another one is not known.
    fn refunded(&self, number: &str, answer: &Response<Vec<u8>>) -> Answer<Refund>;

    /// Pays somebody.
    fn pay_out(&self, pay: &Pay, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// Asks how far a payout is.
    fn find_payout(&self, payout: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// What the answer to [`Provider::pay_out`] or [`Provider::find_payout`] means.
    fn paid_out(&self, answer: &Response<Vec<u8>>) -> Answer<Payout>;

    /// Asks the customer whether we may collect again and again.
    fn agree(&self, agree: &Agree, way: &Way, call: &Call) -> Result<Collect, Error>;
    /// What the answer to [`Provider::agree`] means, if there was something to send.
    fn agreed(&self, answer: &Response<Vec<u8>>) -> Answer<Start>;
    /// Asks whether an agreement is valid.
    fn find_agreement(&self, agreement: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// Ends an agreement.
    fn end_agreement(&self, agreement: &Which, call: &Call) -> Result<Request<Vec<u8>>, Error>;
    /// What the answer to [`Provider::find_agreement`] or [`Provider::end_agreement`] means.
    fn agreement(&self, answer: &Response<Vec<u8>>) -> Answer<Agreement>;
    /// Collects by an agreement: the customer need not be there. The answer is for [`Provider::found`].
    fn charge(
        &self,
        order: &Order,
        agreement: &str,
        call: &Call,
    ) -> Result<Request<Vec<u8>>, Error>;

    /// Asks for all that moved on a day.
    fn bill(&self, day: Date, call: &Call) -> Result<Step, Error>;
    /// What the answer to a step means. `most` is how many bytes a file may have when unpacked.
    fn billed(
        &self,
        step: &Step,
        answer: &Response<Vec<u8>>,
        most: usize,
        call: &Call,
    ) -> Answer<Part>;

    /// Checks that something sent to `notify` comes from the provider, is for us and is new, and reads it.
    fn event(&self, sent: &Request<Vec<u8>>, now: Timestamp) -> Result<Event, Error>;
    /// What to answer: true once it is stored, false so that it comes again.
    fn heard(&self, stored: bool) -> Response<Vec<u8>>;
}
