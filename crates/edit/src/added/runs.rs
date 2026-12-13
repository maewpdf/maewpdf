//! Parts of an added text with a look of their own (Thai edition): a heading of several colours,
//! sizes or weights keeps them when it is turned upright or rotated.
//!
//! The box's text is laid out as before (its lines, in its own look); each line is then cut where
//! a part starts or ends, and each piece is drawn in its part's look by the ordinary drawing of a
//! single-look text, side by side on the line's baseline. A cut never falls inside a Thai cluster:
//! a vowel or tone mark stays with its letter.

use super::layout::{lines, natural_width};
use super::types::{AddedRun, AddedText, TextDirection};

/// A Thai (or combining) mark that belongs to the letter before it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{0E31}' | '\u{0E33}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' | '\u{0300}'..='\u{036F}')
}

/// `t` in the look of `run` (or its own look where `run` is `None`), with no parts of its own.
pub(super) fn part_look(t: &AddedText, run: Option<&AddedRun>) -> AddedText {
    let mut part = AddedText { runs: Vec::new(), ..t.clone() };
    if let Some(r) = run {
        part.family = r.family.unwrap_or(t.family);
        part.bold = r.bold;
        part.italic = r.italic;
        part.underline = r.underline;
        if r.size.is_finite() && r.size > 0.0 {
            part.size = r.size;
        }
        part.set_color(r.color);
    }
    part
}

/// The part covering character `at` of the text.
fn run_at(t: &AddedText, at: usize) -> Option<&AddedRun> {
    t.runs.iter().find(|r| r.chars.contains(&at))
}

/// How far character `at` of `t`'s text is raised (negative: lowered), in points.
pub(super) fn rise_at(t: &AddedText, at: usize) -> f64 {
    run_at(t, at).map_or(0.0, |r| if r.rise.is_finite() { r.rise } else { 0.0 })
}

/// `t`'s parts with characters `chars` of its text restyled by `change` (each starting from its
/// part's look, or the box's where no part covers it); the other characters keep theirs. Parts of
/// the box's own look are left out again, so a text put back as it was has none.
pub fn restyle_part(t: &AddedText, chars: std::ops::Range<usize>, change: impl Fn(&mut AddedRun)) -> Vec<AddedRun> {
    let len = t.text.chars().count();
    let own = AddedRun { chars: 0..0, color: t.color, size: t.size, bold: t.bold, italic: t.italic, underline: t.underline, family: None, rise: 0.0 };
    let look = |r: &AddedRun| AddedRun { chars: 0..0, ..r.clone() };
    let mut each: Vec<AddedRun> = (0..len).map(|at| run_at(t, at).map_or_else(|| own.clone(), look)).collect();
    for (at, part) in each.iter_mut().enumerate() {
        if chars.contains(&at) {
            change(part);
        }
    }
    let mut out: Vec<AddedRun> = Vec::new();
    for (at, part) in each.into_iter().enumerate() {
        match out.last_mut() {
            Some(last) if last.chars.end == at && AddedRun { chars: 0..0, ..last.clone() } == part => last.chars.end = at + 1,
            _ => out.push(AddedRun { chars: at..at + 1, ..part }),
        }
    }
    out.retain(|r| AddedRun { chars: 0..0, ..r.clone() } != own);
    out
}

/// Where each of `t`'s lines starts in its text, in characters: the lines are pieces of the text
/// in order, with only the spaces and line breaks between them left out. A line that can't be
/// found again (it never should) is placed after the one before.
pub(super) fn line_starts(t: &AddedText, lines: &[String]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut byte = 0;
    for line in lines {
        let rest = t.text.get(byte..).unwrap_or_default();
        let found = if line.is_empty() { Some(0) } else { rest.find(line.as_str()) };
        let at = byte + found.unwrap_or(0);
        starts.push(t.text.get(..at).map_or(0, |s| s.chars().count()));
        byte = (at + line.len()).min(t.text.len());
    }
    starts
}

/// `line` (starting at character `start` of `t`'s text) cut into pieces of one look each, in
/// order: each piece's text and the look it is drawn in. A cut that would fall before a mark
/// moves back to the letter the mark is on.
pub(super) fn pieces(t: &AddedText, line: &str, start: usize) -> Vec<(String, AddedText)> {
    let mut out: Vec<(String, Option<&AddedRun>)> = Vec::new();
    for (i, c) in line.chars().enumerate() {
        let run = run_at(t, start + i);
        match out.last_mut() {
            // A mark stays with its letter, in the letter's look.
            Some((text, _)) if is_mark(c) => text.push(c),
            Some((text, last)) if *last == run => text.push(c),
            _ => out.push((c.to_string(), run)),
        }
    }
    out.into_iter().map(|(text, run)| (text, part_look(t, run))).collect()
}

/// `t`'s lines wrapped at `width` with each word measured in its parts' looks: a word that would
/// pass the edge starts the next line; a word wider than a whole line stays on one. Each line with
/// whether its paragraph runs right to left (never, here) and which paragraph it is in.
pub(super) fn wrapped_parts(t: &AddedText, width: f64) -> Vec<(String, bool, usize)> {
    let space = piece_width(&part_look(t, None), " ");
    let mut out = Vec::new();
    let mut at = 0;
    for (index, para) in t.text.split('\n').enumerate() {
        // Thai (Thai edition): rows end between the words the dictionary finds, as in a box of
        // one look, each letter measured in its part's look. Broken only at spaces, a Thai
        // paragraph of several looks ran on past the box's edge as one row.
        if para.chars().any(super::layout::is_thai)
            && !para.chars().any(|c| super::layout::is_arabic(c) || super::layout::is_hebrew(c))
            && let Ok(rows) = thai_rows(t, para, at, width)
        {
            out.extend(rows.into_iter().map(|row| (row, false, index)));
            at += para.chars().count() + 1;
            continue;
        }
        let (mut line, mut used) = (String::new(), 0.0);
        let mut start = at;
        for word in para.split(' ') {
            let w: f64 = pieces(t, word, start).iter().map(|(text, look)| piece_width(look, text)).sum();
            let candidate = if line.is_empty() { w } else { used + space + w };
            if !line.is_empty() && candidate > width {
                out.push((std::mem::take(&mut line), false, index));
                line.push_str(word);
                used = w;
            } else {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                used = candidate;
            }
            start += word.chars().count() + 1;
        }
        out.push((line, false, index));
        at += para.chars().count() + 1;
    }
    out
}

/// Thai edition: the rows of Thai paragraph `para` (starting at character `start` of `t`'s text)
/// wrapped at `width`: its letters, as the box's look shapes them, each measured in its own part's
/// look, grouped into words as in a box of one look.
fn thai_rows(t: &AddedText, para: &str, start: usize, width: f64) -> Result<Vec<String>, crate::EditError> {
    let (laid, _) = super::layout::shaped_layout(&part_look(t, None), para, false)?;
    let mut atoms = Vec::new();
    let mut at = start;
    let mut push = |text: String| {
        let w: f64 = pieces(t, &text, at).iter().map(|(s, look)| piece_width(look, s)).sum();
        at += text.chars().count();
        atoms.push((text, w));
    };
    for piece in laid {
        match piece {
            super::layout::Piece::Shaped(clusters) => clusters.into_iter().for_each(|c| push(c.text)),
            super::layout::Piece::Latin(s) => s.chars().for_each(|c| push(c.to_string())),
        }
    }
    Ok(super::layout::wrap_words(super::layout::thai_words(atoms), width))
}

/// The width of `text` in the look `look`, as one line.
pub(super) fn piece_width(look: &AddedText, text: &str) -> f64 {
    natural_width(&AddedText { text: text.to_owned(), direction: TextDirection::Horizontal, ..look.clone() })
}

/// The widest of `t`'s paragraphs (or, stacked, letters) with each part in its own look.
pub(super) fn natural_width_of_parts(t: &AddedText) -> f64 {
    let units: Vec<String> = if t.direction == TextDirection::Stacked { lines(t) } else { t.text.split('\n').map(str::to_owned).collect() };
    let starts = line_starts(t, &units);
    units
        .iter()
        .zip(starts)
        .map(|(unit, start)| pieces(t, unit, start).iter().map(|(text, look)| piece_width(look, text)).sum::<f64>())
        .fold(0.0, f64::max)
}

/// The parts of a text kept through an edit of it from `old` to `new`: the text before and after
/// what changed keeps its parts; what was typed takes the look of the text it was typed after (at
/// the very start, of the text after it). Parts left empty go.
pub fn remap_runs(old: &str, new: &str, runs: &[AddedRun]) -> Vec<AddedRun> {
    if old == new {
        return runs.to_vec();
    }
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count().min(a.len() - prefix).min(b.len() - prefix);
    let (old_end, new_end) = (a.len() - suffix, b.len() - suffix);
    let insertion = old_end == prefix;
    let shift = |x: usize| x + new_end - old_end;
    let map = |x: usize| -> usize {
        if insertion {
            // Typed after the text before it: a part ending where the typing is grows, the one
            // starting there moves on; at the very start the first part grows.
            if x > prefix || (x == prefix && prefix > 0) { x - old_end + new_end } else { x }
        } else if x <= prefix {
            x
        } else if x >= old_end {
            shift(x)
        } else {
            // Inside what was replaced: the new text goes to the part it starts in, so a part
            // ending there takes all of it and one starting there starts after it.
            new_end
        }
    };
    runs.iter()
        .filter_map(|r| {
            let (start, end) = (map(r.chars.start.min(a.len())), map(r.chars.end.min(a.len())));
            (start < end).then(|| AddedRun { chars: start.min(b.len())..end.min(b.len()), ..r.clone() })
        })
        .filter(|r| r.chars.start < r.chars.end)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chars: std::ops::Range<usize>, color: [f64; 3]) -> AddedRun {
        AddedRun { chars, color, size: 12.0, bold: false, italic: false, underline: false, family: None, rise: 0.0 }
    }

    #[test]
    fn typing_keeps_the_parts_around_it() {
        let red = [1.0, 0.0, 0.0];
        let blue = [0.0, 0.0, 1.0];
        let runs = [run(0..3, red), run(3..6, blue)];
        // Typed at the end of the red part: red grows, blue moves on.
        let after = remap_runs("abcdef", "abcXdef", &runs);
        assert_eq!(after, [run(0..4, red), run(4..7, blue)]);
        // Typed at the very start: the first part grows.
        assert_eq!(remap_runs("abcdef", "Xabcdef", &runs), [run(0..4, red), run(4..7, blue)]);
        // Deleted across the boundary.
        assert_eq!(remap_runs("abcdef", "abef", &runs), [run(0..2, red), run(2..4, blue)]);
        // A whole part deleted goes.
        assert_eq!(remap_runs("abcdef", "abc", &runs), [run(0..3, red)]);
        // Replaced across the boundary: the new text takes the look of the part it starts in.
        assert_eq!(remap_runs("abcdef", "abZZZf", &runs), [run(0..5, red), run(5..6, blue)]);
        // Thai: typed in the middle of the second part.
        let thai = [run(0..4, red), run(4..8, blue)];
        assert_eq!(remap_runs("ทดสอบภาษา", "ทดสอบภาษา", &thai), thai);
        // Parts past the end of the text (a hostile file) are cut to it.
        assert_eq!(remap_runs("ab", "abc", &[run(0..9, red)]), [run(0..3, red)]);
    }

    #[test]
    fn a_cut_never_parts_a_mark_from_its_letter() {
        // "นั" with only the mark in another part: the mark stays with its letter, in its look.
        let t = AddedText { text: "นั".into(), runs: vec![run(1..2, [1.0, 0.0, 0.0])], ..AddedText::default() };
        let p = pieces(&t, "นั", 0);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, "นั");
        assert_eq!(p[0].1.color, [0.0; 3], "the letter's look");
    }

    /// Words are measured in their parts' looks: a heading whose last word is small fits the line
    /// the parts' widths give it (it wrapped, measured in the box's larger look).
    #[test]
    fn a_line_of_parts_wraps_by_the_parts_widths() {
        let big = |chars: std::ops::Range<usize>, size: f64| AddedRun { size, ..run(chars, [0.0; 3]) };
        let mut t = AddedText { text: "Red Bold small".into(), size: 28.0, runs: vec![big(0..9, 28.0), big(9..14, 12.0)], ..AddedText::default() };
        let w = natural_width_of_parts(&t);
        t.rect = [0.0, 0.0, w + 1.0, 100.0];
        assert_eq!(super::super::layout::lines(&t), ["Red Bold small"]);
    }

    #[test]
    fn a_part_is_restyled_and_put_back() {
        let t = AddedText { text: "H2O".into(), size: 12.0, ..AddedText::default() };
        let lowered = restyle_part(&t, 1..2, |r| {
            r.size = 8.0;
            r.rise = -1.7;
        });
        assert_eq!(lowered.len(), 1);
        assert_eq!((lowered[0].chars.clone(), lowered[0].size, lowered[0].rise), (1..2, 8.0, -1.7));
        let back = restyle_part(&AddedText { runs: lowered, ..t.clone() }, 1..2, |r| {
            r.size = 12.0;
            r.rise = 0.0;
        });
        assert!(back.is_empty(), "the box's own look again: {back:?}");
    }

    #[test]
    fn lines_are_found_again_in_the_text() {
        let t = AddedText { text: "ab cd\nef".into(), ..AddedText::default() };
        assert_eq!(line_starts(&t, &["ab".into(), "cd".into(), "ef".into()]), [0, 3, 6]);
        let thai = AddedText { text: "หนังสือ".into(), ..AddedText::default() };
        assert_eq!(line_starts(&thai, &["ห".into(), "นั".into(), "ง".into()]), [0, 1, 3]);
    }
}
