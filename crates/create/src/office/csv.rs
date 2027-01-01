//! A CSV file as a workbook Excel and LibreOffice open (XML Spreadsheet 2003), with every value as
//! it is written in the file (MaewPDF). Opened directly, a spreadsheet program reads a CSV file's
//! values its own way: `00123` loses its zeros, a long account number becomes `1.23E+12`, `1-2`
//! becomes a date, and Thai text without a byte order mark turns into other letters.

use std::fmt::Write as _;

/// The extension the workbook is saved under.
pub(super) const EXTENSION: &str = "xml";

/// The most rows and columns a sheet has.
const MAX_ROWS: usize = 1_048_576;
const MAX_COLUMNS: usize = 16_384;

/// Whether `bytes` can be a text file: no NUL outside UTF-16, which starts with a mark.
pub(super) fn is_text(bytes: &[u8]) -> bool {
    let head = bytes.get(..bytes.len().min(4096)).unwrap_or_default();
    !head.is_empty() && (head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) || !head.contains(&0))
}

/// The separator `text` uses: the one of comma, semicolon and tab its first line has most of,
/// outside quotes.
fn separator(text: &str) -> char {
    let (mut counts, mut quoted) = ([(',', 0usize), (';', 0), ('\t', 0)], false);
    for c in text.chars().take(64 * 1024) {
        match c {
            '"' => quoted = !quoted,
            '\n' | '\r' if !quoted => break,
            _ if !quoted => counts.iter_mut().filter(|(s, _)| *s == c).for_each(|(_, n)| *n += 1),
            _ => {}
        }
    }
    // The first of equals: a comma.
    counts.iter().rev().max_by_key(|(_, n)| *n).map_or(',', |(s, _)| *s)
}

/// The rows of `text` (RFC 4180): quoted values may hold separators, line breaks and `""`.
fn rows(text: &str) -> Vec<Vec<String>> {
    let separator = separator(text);
    let (mut rows, mut row, mut value) = (Vec::new(), Vec::new(), String::new());
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                value.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if value.is_empty() => quoted = true,
            _ if quoted => value.push(c),
            _ if c == separator => row.push(std::mem::take(&mut value)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut value));
                rows.push(std::mem::take(&mut row));
            }
            _ => value.push(c),
        }
    }
    if !value.is_empty() || !row.is_empty() {
        row.push(value);
        rows.push(row);
    }
    rows
}

/// Whether a value reads as an amount, which is set to the right as spreadsheets set numbers.
fn is_amount(value: &str) -> bool {
    let value = value.trim();
    value.chars().any(|c| c.is_ascii_digit()) && value.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | '(' | ')' | '%'))
}

fn escape(out: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\r' => out.push_str("&#10;"),
            // Not characters XML 1.0 can hold.
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => out.push('\u{fffd}'),
            _ => out.push(c),
        }
    }
}

/// The workbook for the CSV file `bytes`, or why there is none.
pub(super) fn workbook(bytes: &[u8]) -> Result<String, String> {
    let rows = rows(&crate::decode_text(bytes));
    if rows.len() > MAX_ROWS || rows.iter().any(|r| r.len() > MAX_COLUMNS) {
        return Err("it has more rows or columns than a spreadsheet can hold".into());
    }
    if rows.iter().flatten().all(|v| v.trim().is_empty()) {
        return Err("it has no values in it".into());
    }
    // Widths for programs that don't fit columns to their text: about 6 points a character.
    let mut widths: Vec<usize> = Vec::new();
    for row in &rows {
        for (i, value) in row.iter().enumerate() {
            let longest = value.lines().map(|l| l.chars().filter(|c| !is_mark(*c)).count()).max().unwrap_or(0);
            match widths.get_mut(i) {
                Some(w) => *w = (*w).max(longest),
                None => widths.push(longest),
            }
        }
    }
    let mut out = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<?mso-application progid=\"Excel.Sheet\"?>\n",
        "<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\" ",
        "xmlns:ss=\"urn:schemas-microsoft-com:office:spreadsheet\">\n<Styles>",
        "<Style ss:ID=\"Default\" ss:Name=\"Normal\"><Alignment ss:Vertical=\"Top\"/></Style>",
        "<Style ss:ID=\"text\"><Alignment ss:Horizontal=\"Left\" ss:Vertical=\"Top\"/><NumberFormat ss:Format=\"@\"/></Style>",
        "<Style ss:ID=\"lines\"><Alignment ss:Horizontal=\"Left\" ss:Vertical=\"Top\" ss:WrapText=\"1\"/><NumberFormat ss:Format=\"@\"/></Style>",
        "<Style ss:ID=\"amount\"><Alignment ss:Horizontal=\"Right\" ss:Vertical=\"Top\"/><NumberFormat ss:Format=\"@\"/></Style>",
        "</Styles>\n<Worksheet ss:Name=\"CSV\"><Table>\n",
    ));
    for width in &widths {
        let _ = writeln!(out, "<Column ss:AutoFitWidth=\"1\" ss:Width=\"{}\"/>", (width * 6 + 10).clamp(30, 400));
    }
    for row in &rows {
        out.push_str("<Row>");
        for value in row {
            let style = if value.contains(['\n', '\r']) {
                "lines"
            } else if is_amount(value) {
                "amount"
            } else {
                "text"
            };
            let _ = write!(out, "<Cell ss:StyleID=\"{style}\"><Data ss:Type=\"String\">");
            escape(&mut out, value);
            out.push_str("</Data></Cell>");
        }
        out.push_str("</Row>\n");
    }
    out.push_str(concat!(
        "</Table><WorksheetOptions xmlns=\"urn:schemas-microsoft-com:office:excel\">",
        "<Print><ValidPrinterInfo/><PaperSizeIndex>9</PaperSizeIndex><Gridlines/></Print></WorksheetOptions></Worksheet></Workbook>\n"
    ));
    Ok(out)
}

/// Thai vowels and tone marks above and below a letter take no width of their own.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_values_keep_separators_line_breaks_and_quotes() {
        assert_eq!(rows("a,\"b,c\",\"d \"\"e\"\"\"\r\n1,\"two\nlines\",\n"), [vec!["a", "b,c", "d \"e\""], vec!["1", "two\nlines", ""]]);
        assert_eq!(rows("last,row"), [["last", "row"]], "no line break at the end");
        assert!(rows("").is_empty());
        assert_eq!(rows("\"never closed, 1\n2"), [["never closed, 1\n2"]]);
    }

    #[test]
    fn the_separator_is_the_one_the_first_line_uses() {
        assert_eq!(separator("ชื่อ;ยอด;วันที่\n1,5;2;3"), ';');
        assert_eq!(separator("a\tb\tc"), '\t');
        assert_eq!(separator("\"a;b;c;d\",e"), ',', "not one inside quotes");
        assert_eq!(separator("one"), ',');
    }

    /// What a spreadsheet program changes when it opens the file itself.
    #[test]
    fn values_stay_as_they_are_written() {
        let book = workbook("รหัส,เลขบัญชี,ช่วง,ยอด\n00123,1234567890123456,1-2,\"1,250.50\"\nA&B,<x>,=1+1,-5\n".as_bytes()).unwrap();
        for value in ["00123", "1234567890123456", "1-2", "1,250.50", "A&amp;B", "&lt;x&gt;", "=1+1", "รหัส"] {
            assert!(book.contains(&format!("<Data ss:Type=\"String\">{value}</Data>")), "{value} in {book}");
        }
        assert!(book.contains("ss:StyleID=\"amount\"><Data ss:Type=\"String\">1,250.50"), "amounts to the right");
        assert!(book.contains("ss:StyleID=\"text\"><Data ss:Type=\"String\">A&amp;B"));
    }

    #[test]
    fn nothing_to_show_or_too_much_is_said() {
        assert!(workbook(b"").is_err());
        assert!(workbook(b",,\n,,\n").is_err());
        assert!(workbook(",".repeat(MAX_COLUMNS).as_bytes()).is_err());
        assert!(workbook(b"a\x01b").unwrap().contains("a\u{fffd}b"), "no character XML can't hold");
    }

    #[test]
    fn a_binary_file_is_not_csv() {
        assert!(is_text("ชื่อ,ยอด".as_bytes()));
        assert!(is_text(&[0xFF, 0xFE, b'a', 0]), "UTF-16");
        assert!(!is_text(b"a\0b"));
        assert!(!is_text(b""));
    }
}
