use std::fmt;

/// Why something could not be done. [`Error::code`] is what programs go by.
///
/// What a provider says to a request is never one of these: see [`crate::Answer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The provider has no such thing, or not by this interface: which.
    NotOffered(&'static str),
    /// A key, certificate or number of the shop that cannot be right: which field.
    BadKey(&'static str),
    /// Something in the order, refund or payout that cannot be so: which field.
    BadField(&'static str),
    /// Something in a payment of a file for the bank: which payment, from 0 on, and which field.
    BadLine(usize, &'static str),
    /// It does not come from the provider, or was changed on the way.
    BadSignature,
    /// It is signed, but was sent too long ago: somebody may be sending it again.
    Stale,
    /// It is signed, but meant for another shop or app.
    NotOurs,
    /// It cannot be read.
    Damaged,
    /// More than a limit.
    TooLarge,
}

impl Error {
    /// What it is called: never changes once published.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotOffered(_) => "not_offered",
            Self::BadKey(_) => "bad_key",
            Self::BadField(_) => "bad_field",
            Self::BadLine(..) => "bad_line",
            Self::BadSignature => "bad_signature",
            Self::Stale => "stale",
            Self::NotOurs => "not_ours",
            Self::Damaged => "damaged",
            Self::TooLarge => "too_large",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOffered(what) | Self::BadKey(what) | Self::BadField(what) => {
                write!(f, "{}: {what}", self.code())
            }
            Self::BadLine(line, what) => write!(f, "{}: {line} {what}", self.code()),
            _ => f.write_str(self.code()),
        }
    }
}

impl std::error::Error for Error {}
