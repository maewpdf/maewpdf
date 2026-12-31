//! Which cells hold a number. What is only made of digits (an identity card, a telephone number,
//! "0012") is not: read as a number it loses its zeros or its last digits.

/// Excel keeps this many digits of a number and turns the rest to zeros.
const MAX_DIGITS: usize = 15;
/// A whole number with no separators and this many digits is a code: account, card and telephone
/// numbers are written so, amounts this large are not.
const CODE_DIGITS: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Number(Number),
    /// Digits that name something.
    Code,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Number {
    /// As the file holds it: "-1250.50".
    pub value: String,
    /// The number format that shows it as the page does: `#,##0.00`.
    pub format: String,
    /// Bare digits ("1024"), which may be a code when its column holds codes.
    pub whole: bool,
}

pub(super) fn read(text: &str) -> Value {
    let mut t = text.trim();
    // "(1,250.00)" is a negative amount; "(1)" is an item's number.
    let bracketed = t.strip_prefix('(').and_then(|t| t.strip_suffix(')')).filter(|t| t.contains([',', '.']));
    let mut negative = bracketed.is_some();
    if let Some(inside) = bracketed {
        t = inside.trim();
    }
    let sign = |t: &mut &str, negative: &mut bool| {
        if !*negative && let Some(rest) = t.strip_prefix(['-', '\u{2212}']) {
            *t = rest;
            *negative = true;
        }
    };
    sign(&mut t, &mut negative);
    let (mut before, mut after) = (String::new(), String::new());
    if let Some(symbol) = t.chars().next().filter(|c| matches!(c, '฿' | '$' | '€' | '£' | '¥')) {
        let rest = t.get(symbol.len_utf8()..).unwrap_or_default();
        before.push(symbol);
        if rest.starts_with(char::is_whitespace) {
            before.push(' ');
        }
        t = rest.trim_start();
        sign(&mut t, &mut negative);
    }
    let mut percent = false;
    // "1,250.-", as Thai bills write whole amounts.
    if let Some(rest) = t.strip_suffix(".-") {
        after.push_str(".-");
        t = rest;
    } else if let Some(rest) = t.strip_suffix('%') {
        percent = true;
        t = rest.trim_end();
    } else if let Some(rest) = t.strip_suffix("บาท") {
        after.push_str(if rest.ends_with(char::is_whitespace) { " บาท" } else { "บาท" });
        t = rest.trim_end();
    }

    let thai = t.chars().any(|c| ('๐'..='๙').contains(&c));
    if thai && t.chars().any(|c| c.is_ascii_digit()) {
        return Value::Text;
    }
    // Thai digits as the digits they are.
    let plain: String = t.chars().map(ascii_digit).collect();
    let (whole, fraction) = match plain.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (plain.as_str(), None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let grouped = whole.contains(',');
    let whole_ok = if grouped {
        let mut parts = whole.split(',');
        parts.next().is_some_and(|p| digits(p) && p.len() <= 3) && parts.all(|p| digits(p) && p.len() == 3)
    } else {
        digits(whole)
    };
    if !whole_ok || fraction.is_some_and(|f| !digits(f) || after == ".-") {
        return Value::Text;
    }
    let bare = !grouped && fraction.is_none() && before.is_empty() && after.is_empty() && !percent && !negative;
    let whole: String = whole.chars().filter(|c| *c != ',').collect();
    let count = whole.len() + fraction.map_or(0, str::len);
    if whole.len() > 1 && whole.starts_with('0') || count > MAX_DIGITS || bare && whole.len() >= CODE_DIGITS {
        return if bare { Value::Code } else { Value::Text };
    }

    let mut value = match fraction {
        Some(f) => format!("{whole}.{f}"),
        None => whole,
    };
    if percent {
        let Ok(v) = value.parse::<f64>() else { return Value::Text };
        value = format!("{}", v / 100.0);
    }
    if negative {
        value.insert(0, '-');
    }
    let quoted = |s: &str| if s.is_empty() { String::new() } else { format!("\"{s}\"") };
    let mut format = format!("{}{}", quoted(&before), if grouped { "#,##0" } else { "0" });
    if let Some(f) = fraction {
        format.push('.');
        format.push_str(&"0".repeat(f.len()));
    }
    if percent {
        format.push('%');
    }
    format.push_str(&quoted(&after));
    // Excel shows the number in Thai digits.
    let shape = if thai { "[$-D00041E]" } else { "" };
    let format = if bracketed.is_some() { format!("{shape}{format};{shape}({format})") } else { format!("{shape}{format}") };
    Value::Number(Number { value, format, whole: bare })
}

/// A Thai digit as the ASCII one; any other character as it is.
fn ascii_digit(c: char) -> char {
    match u32::from(c).checked_sub(u32::from('๐')) {
        Some(d @ 0..=9) => char::from_digit(d, 10).unwrap_or(c),
        _ => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(text: &str) -> (String, String) {
        match read(text) {
            Value::Number(n) => (n.value, n.format),
            other => panic!("{text}: {other:?}"),
        }
    }

    #[test]
    fn amounts_are_numbers_that_look_the_same() {
        for (text, value, format) in [
            ("1,250.00", "1250.00", "#,##0.00"),
            (" 12 ", "12", "0"),
            ("0", "0", "0"),
            ("0.50", "0.50", "0.00"),
            ("-1,000", "-1000", "#,##0"),
            ("\u{2212}5.5", "-5.5", "0.0"),
            ("(1,250.00)", "-1250.00", "#,##0.00;(#,##0.00)"),
            ("฿ 99.00", "99.00", "\"฿ \"0.00"),
            ("$-5", "-5", "\"$\"0"),
            ("7%", "0.07", "0%"),
            ("12.5 %", "0.125", "0.0%"),
            ("1,250.-", "1250", "#,##0\".-\""),
            ("1,250 บาท", "1250", "#,##0\" บาท\""),
            ("๑,๒๕๐.๕๐", "1250.50", "[$-D00041E]#,##0.00"),
            ("999,999,999,999.99", "999999999999.99", "#,##0.00"),
        ] {
            assert_eq!(number(text), (value.to_string(), format.to_string()), "{text}");
        }
    }

    #[test]
    fn codes_and_words_stay_text() {
        for code in ["0812345678", "0012", "1103700123456", "1234567890", "๐๑๒"] {
            assert_eq!(read(code), Value::Code, "{code}");
        }
        for text in [
            "",
            "-",
            "(1)",
            "1.",
            "1)",
            "31/12/2569",
            "10:30",
            "1-1037-00123-45-6",
            "081-234-5678",
            "1,25",
            "1,2500",
            "1.250,00",
            "1.2.3",
            ",5",
            ".5",
            "12a",
            "1 250",
            "๑2",
            "+5",
            "00.5",
            "1.5.-",
            "%",
            "฿",
            "บาท",
            "--5",
            "1234567890123456.5",
            "=1+1",
            "1e5",
            "NaN",
            "inf",
        ] {
            assert_eq!(read(text), Value::Text, "{text}");
        }
    }
}
