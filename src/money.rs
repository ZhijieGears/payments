//! Amounts as each provider writes them.

/// How many digits a currency has behind the point, by ISO 4217 as of 2026: 2 for all but these.
pub(crate) fn decimals(currency: &str) -> u32 {
    match currency {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

pub(crate) fn is_currency(text: &str) -> bool {
    text.len() == 3 && text.bytes().all(|b| b.is_ascii_uppercase())
}

/// 1250 of EUR is `12.50`.
pub(crate) fn decimal(amount: i64, currency: &str) -> String {
    let places = decimals(currency) as usize;
    let digits = format!("{:0>1$}", amount.unsigned_abs(), places + 1);
    let sign = if amount < 0 { "-" } else { "" };
    match digits.split_at_checked(digits.len() - places) {
        Some((whole, part)) if places > 0 => format!("{sign}{whole}.{part}"),
        _ => format!("{sign}{digits}"),
    }
}

/// `12.5` of EUR is 1250; None if it is no number or finer than the currency.
pub(crate) fn units(text: &str, currency: &str) -> Option<i64> {
    let text = text.trim();
    let (less, digits) = text.strip_prefix('-').map_or((false, text), |d| (true, d));
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let part = part.trim_end_matches('0');
    let places = decimals(currency) as usize;
    let all_digits = whole
        .bytes()
        .chain(part.bytes())
        .all(|b| b.is_ascii_digit());
    if whole.is_empty() || part.len() > places || !all_digits {
        return None;
    }
    let mut all: i64 = 0;
    let noughts = std::iter::repeat_n(b'0', places - part.len());
    for digit in whole.bytes().chain(part.bytes()).chain(noughts) {
        all = all.checked_mul(10)?.checked_add(i64::from(digit - b'0'))?;
    }
    Some(if less { -all } else { all })
}
