//! What reading out loud says (MaewPDF): a page's text as passages, each in one language, so a
//! Thai voice reads the Thai and another the rest. The voices are the platform's.

use pdfcraft_render::PageRenderer;
use pdfcraft_render::text::TextFilter;

use crate::export::ExportSource;

/// The longest passage, in characters: short enough that a changed speed or a stop is soon heard.
const MAX_PASSAGE: usize = 400;

/// A stretch of text for one voice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passage {
    pub text: String,
    pub thai: bool,
}

impl Passage {
    /// The language of its voice.
    pub fn language(&self) -> &'static str {
        if self.thai { "th" } else { "en" }
    }
}

fn is_thai(c: char) -> bool {
    ('\u{0E01}'..='\u{0E5B}').contains(&c)
}

/// `text` as passages. Lines are joined: a page breaks them for its width, not for the voice. A
/// line with any Thai is Thai, as a Thai voice reads the English words within it.
pub fn passages(text: &str) -> Vec<Passage> {
    let mut out: Vec<Passage> = Vec::new();
    // Whether the last line ended what it said (an empty line, or a full stop).
    let mut ended = true;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.chars().any(char::is_alphanumeric) {
            ended = true;
            continue;
        }
        // A line of figures alone goes with the language around it.
        let thai = if line.chars().any(char::is_alphabetic) { line.chars().any(is_thai) } else { out.last().is_some_and(|p| p.thai) };
        for piece in pieces(&line) {
            match out.last_mut() {
                Some(last) if !ended && last.thai == thai && last.text.chars().count() + piece.chars().count() < MAX_PASSAGE => {
                    // Thai runs on over a line end without a space.
                    if !(last.text.ends_with(is_thai) && piece.starts_with(is_thai)) {
                        last.text.push(' ');
                    }
                    last.text.push_str(&piece);
                }
                _ => out.push(Passage { text: piece, thai }),
            }
            ended = false;
        }
        ended = line.ends_with(['.', '!', '?', ':', '…']);
    }
    out
}

/// `line` cut at spaces into parts of at most [`MAX_PASSAGE`] characters.
fn pieces(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut part = String::new();
    let mut n = 0;
    for word in line.split_inclusive(' ') {
        let len = word.chars().count();
        if n > 0 && n + len > MAX_PASSAGE {
            out.push(std::mem::take(&mut part).trim_end().to_owned());
            n = 0;
        }
        if len <= MAX_PASSAGE {
            part.push_str(word);
            n += len;
            continue;
        }
        // Thai without a space anywhere: cut where the count says, before no combining mark.
        for c in word.chars() {
            let combining = matches!(c, '\u{0E31}' | '\u{0E33}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}');
            if n >= MAX_PASSAGE && !combining {
                out.push(std::mem::take(&mut part));
                n = 0;
            }
            part.push(c);
            n += 1;
        }
    }
    if !part.trim().is_empty() {
        out.push(part.trim_end().to_owned());
    }
    out
}

/// The pages of a document as passages, read one page at a time.
pub struct Reader {
    renderer: PageRenderer,
    pages: usize,
}

impl Reader {
    pub fn new(source: ExportSource) -> Self {
        Self { pages: source.pages, renderer: PageRenderer::new(source.bytes, source.config) }
    }

    pub fn pages(&self) -> usize {
        self.pages
    }

    /// What page `page` (from 0) says, in reading order.
    pub fn page(&mut self, page: usize) -> Result<Vec<Passage>, String> {
        if page >= self.pages {
            return Err(format!("there is no page {}", page.saturating_add(1)));
        }
        let renderer = &mut self.renderer;
        let text =
            crate::guard(|| renderer.filtered_text(page, TextFilter::default()))?.map_err(|e| format!("page {}: {e}", page.saturating_add(1)))?;
        Ok(passages(&text.plain_text()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> Vec<(String, bool)> {
        passages(text).into_iter().map(|p| (p.text, p.thai)).collect()
    }

    #[test]
    fn lines_are_joined_and_languages_kept_apart() {
        let got = said("สวัสดี\nครับทุกคน ใช้ PDF\nได้ 100\nHello there,\nworld.\nNext one\n\n---\nlast");
        let want = [("สวัสดีครับทุกคน ใช้ PDF ได้ 100", true), ("Hello there, world.", false), ("Next one", false), ("last", false)];
        assert_eq!(got, want.map(|(t, thai)| (t.to_owned(), thai)));
        assert_eq!(said("ราคา\n1,250"), [("ราคา 1,250".to_owned(), true)]);
        assert!(said(" \n --- \n").is_empty());
    }

    #[test]
    fn long_text_is_cut_without_losing_any() {
        let words = "word ".repeat(500);
        let parts = passages(&words);
        assert!(parts.len() > 4 && parts.iter().all(|p| p.text.chars().count() <= MAX_PASSAGE));
        assert_eq!(parts.iter().map(|p| p.text.split(' ').count()).sum::<usize>(), 500);
        let thai = "ที่".repeat(700);
        let parts = passages(&thai);
        assert_eq!(parts.iter().map(|p| p.text.as_str()).collect::<String>(), thai);
        assert!(parts.iter().all(|p| p.text.starts_with('ท')), "never cut before a vowel or tone mark");
    }
}
