//! Thai edition: letters restyled one by one, the way people do it, in every kind of font.
//!
//! The owner's reports on text typed with Ctrl+T and then restyled a letter at a time:
//! - letters grew wider at each edit;
//! - slanted letters came apart into a box of their own;
//! - sizes read wrong;
//! - an underline would not come off.
//!
//! Each was one edit breaking what an earlier one had set. The sweep below runs many edits in a
//! fixed pseudo-random order: colour, font, bold, italic, size, underline, spacing and raise. It
//! checks every letter after each edit against what was asked of it. A failure names the seed
//! and the step, and lists every edit that led there.

use super::*;
use crate::added::Family;

/// What each letter should read back as.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    bold: bool,
    italic: bool,
    size: f64,
    color: [f64; 3],
    underline: bool,
}

/// A letter as read back: its style, the resource it is drawn in and its line's box.
struct Read {
    look: Look,
    font: String,
    base_font: String,
}

/// The paragraph's letters as read back from page 0, in order, or why they can't be.
fn read_letters(doc: &Document, text: &str) -> Result<Vec<Read>, String> {
    let blocks = text::text_blocks(doc, 0).map_err(|e| format!("{e:?}"))?;
    let texts: Vec<&str> = blocks.iter().map(|b| b.text.as_str()).collect();
    let [block] = blocks.as_slice() else {
        let runs: Vec<String> = text::text_lines(doc, 0)
            .map_err(|e| format!("{e:?}"))?
            .iter()
            .map(|l| {
                format!(
                    "{:?} x {:.3}..{:.3} y {:.3} size {} rise {:.3} italic {}",
                    l.text,
                    l.rect[0],
                    l.rect[2],
                    l.origin_baseline(),
                    l.size,
                    l.rise(),
                    l.italic
                )
            })
            .collect();
        return Err(format!("one paragraph expected: {texts:?}\n{}", runs.join("\n")));
    };
    let mut lines = text::text_lines(doc, 0).map_err(|e| format!("{e:?}"))?;
    if block.text != text {
        let runs: Vec<String> = lines
            .iter()
            .map(|l| format!("{:?} x {:.3}..{:.3} y {:.3} size {} rise {:.3}", l.text, l.rect[0], l.rect[2], l.origin_baseline(), l.size, l.rise()))
            .collect();
        return Err(format!("text became {:?}\n{}", block.text, runs.join("\n")));
    }
    lines.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    let joined: String = lines.iter().map(|l| l.text.as_str()).collect();
    if joined != text {
        return Err(format!("runs read {:?}", lines.iter().map(|l| &l.text).collect::<Vec<_>>()));
    }
    let underlined = |at: usize| block.underlined_parts.iter().any(|r| r.contains(&at));
    let mut out = Vec::new();
    let mut at = 0;
    for line in &lines {
        for c in line.text.chars() {
            let look = Look { bold: line.bold, italic: line.italic, size: line.size, color: line.color, underline: underlined(at) };
            out.push(Read { look, font: line.font.clone(), base_font: line.base_font.clone() });
            at += c.len_utf8();
        }
    }
    Ok(out)
}

/// A small fixed pseudo-random sequence (no dependency, the same on every run).
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % below.max(1) as u64) as usize
    }
}

/// The families a letter can be changed to here: the standard three, and Sarabun when this
/// build has the Thai fonts.
fn families() -> Vec<Family> {
    let mut all = vec![Family::Helvetica, Family::Times, Family::Courier];
    if Family::Sarabun.craft(false, false).is_some() {
        all.push(Family::Sarabun);
    }
    all.extend(installed());
    all
}

/// Fonts installed on this machine the owner's tests used, when it has them: Britannic Bold (one
/// face: bold and italic drawn by hand) and Arial (four faces).
fn installed() -> Vec<Family> {
    let families = pdfcraft_fonts::installed_families();
    ["Britannic Bold", "Arial"]
        .into_iter()
        .filter_map(|name| families.iter().position(|f| f.name == name))
        .filter_map(|i| u16::try_from(i).ok())
        .map(Family::Installed)
        .collect()
}

/// The family a letter drawn in `base_font` is in, when it is one of [`families`]; `None` for a
/// font of the file's own (Arial here), which B and I keep and draw bold or italic by hand.
fn family_of(base_font: &str) -> Option<Family> {
    let name = base_font.rsplit('+').next().unwrap_or(base_font).to_ascii_lowercase();
    let plain = |s: &str| s.to_ascii_lowercase().replace([' ', '-'], "");
    let all = pdfcraft_fonts::installed_families();
    // The longest name that fits: "Arial" is not "Arial Black".
    let own = installed()
        .into_iter()
        .filter_map(|f| match f {
            Family::Installed(i) => all.get(usize::from(i)).map(|fam| (f, plain(fam.name))),
            _ => None,
        })
        .filter(|(_, fam)| plain(&name).starts_with(fam.as_str()))
        .max_by_key(|(_, fam)| fam.len());
    if let Some((family, _)) = own {
        return Some(family);
    }
    [
        ("helvetica", Family::Helvetica),
        ("times", Family::Times),
        ("courier", Family::Courier),
        ("thsarabun", Family::Sarabun),
        ("sarabun", Family::Sarabun),
    ]
    .into_iter()
    .find(|(prefix, _)| name.starts_with(prefix))
    .map(|(_, f)| f)
}

/// Runs `steps` edits from `seed` on a paragraph opened from `content`, holding `text`.
fn sweep(content: &str, text: &str, seed: u64, steps: usize) {
    sweep_doc(reopen(&text_page(content)), text, seed, steps);
}

/// Where letters start in `text` (bytes), and its end: a range of letters is cut only there. A
/// Thai vowel or tone mark above or below goes with the letter before it, as the cursor does.
fn letter_starts(text: &str) -> Vec<usize> {
    let mark = |c: char| matches!(c, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}');
    let mut starts: Vec<usize> = text.char_indices().filter(|(_, c)| !mark(*c)).map(|(i, _)| i).collect();
    starts.push(text.len());
    starts
}

/// [`sweep`] on a document already holding the paragraph.
fn sweep_doc(mut doc: Document, text: &str, seed: u64, steps: usize) {
    let mut text = text.to_owned();
    let first = read_letters(&doc, &text).unwrap_or_else(|e| panic!("seed {seed}, before any edit: {e}"));
    let mut want: Vec<Look> = first.iter().map(|r| r.look).collect();
    let mut raised = vec![false; want.len()];
    // Letters just typed: what they take on is the editor's to choose, read back after the edit.
    let mut fresh = vec![false; want.len()];
    let mut dice = Dice(seed);
    let mut history: Vec<String> = Vec::new();
    let colours = [[1.0, 0.0, 0.0], [0.0, 0.47, 0.84], [1.0, 0.94, 0.0], [0.54, 0.25, 0.82], [0.0, 0.0, 0.0]];
    let sizes = [8.0, 12.0, 18.0, 24.0, 36.0];
    for step in 0..steps {
        let now = read_letters(&doc, &text).unwrap_or_else(|e| panic!("seed {seed}, step {step}: {e}\n{}", history.join("\n")));
        let starts = letter_starts(&text);
        let letters = starts.len() - 1;
        // The chars of letters `a..b`, as indexes into `want`.
        let chars_of = |a: usize, b: usize| {
            let (from, to) = (starts[a], starts[b]);
            let first = text[..from].chars().count();
            first..first + text[from..to].chars().count()
        };
        let first = dice.next(letters);
        let last = (first + 1 + dice.next(3)).min(letters);
        let range = starts[first]..starts[last];
        let chars = chars_of(first, last);
        let mut edit = text::RangeStyle {
            range: range.clone(),
            family: None,
            resource: None,
            size: None,
            color: None,
            underline: None,
            char_spacing: None,
            scale: None,
            rise: None,
        };
        let one_font = now.get(chars.clone()).is_some_and(|r| r.iter().all(|l| l.font == now[chars.start].font));
        let here = &now[chars.start];
        let mut typed: Option<String> = None;
        // Letter `i` of the text, or "" past either end.
        let letter_at = |i: usize| if i < letters { &text[starts[i]..starts[i + 1]] } else { "" };
        let roll = dice.next(10);
        let pick = dice.next(letters);
        // A letter typed or deleted beside one like it can't be told apart from its neighbour
        // from the text alone (the editor hands over only the text): those are left out.
        let typable = letter_at(pick) != letter_at(first) && (first == 0 || letter_at(pick) != letter_at(first - 1));
        let deletable = letters > 2 && letter_at(first + 1) != letter_at(first) && (first == 0 || letter_at(first - 1) != letter_at(first));
        let roll = if (roll == 8 && !typable) || (roll == 9 && !deletable) { 0 } else { roll };
        let label = match roll {
            8 => {
                // A letter typed in: a copy of one of the paragraph's (its font has it), at a
                // letter's start.
                let letter = letter_at(pick).to_owned();
                let at = starts[first];
                let mut new = text.clone();
                new.insert_str(at, &letter);
                let n = letter.chars().count();
                let i = chars.start;
                want.splice(i..i, std::iter::repeat_n(want[i], n));
                raised.splice(i..i, std::iter::repeat_n(false, n));
                fresh.splice(i..i, std::iter::repeat_n(true, n));
                typed = Some(new);
                format!("type {letter:?} at {at}")
            }
            9 => {
                let mut new = text.clone();
                let gone = starts[first]..starts[first + 1];
                let letter = new[gone.clone()].to_owned();
                new.replace_range(gone.clone(), "");
                let one = chars_of(first, first + 1);
                want.drain(one.clone());
                raised.drain(one.clone());
                fresh.drain(one);
                typed = Some(new);
                format!("delete {letter:?} at {}", gone.start)
            }
            0 => {
                let c = colours[dice.next(colours.len())];
                edit.color = Some(c);
                want[chars.clone()].iter_mut().for_each(|l| l.color = c);
                format!("colour {c:?}")
            }
            1 => {
                let all = families();
                let family = all[dice.next(all.len())];
                let (bold, italic) = (dice.next(2) == 1, dice.next(2) == 1);
                edit.family = Some((family, bold, italic));
                want[chars.clone()].iter_mut().for_each(|l| (l.bold, l.italic) = (bold, italic));
                format!("font {family:?} bold {bold} italic {italic}")
            }
            k @ (2 | 3) if one_font => {
                // B or I on letters in one font, as the panel does: the same family with the
                // style turned, and a file's own font kept and drawn bold or italic by hand.
                let (bold, italic) = if k == 2 { (!here.look.bold, here.look.italic) } else { (here.look.bold, !here.look.italic) };
                match family_of(&here.base_font) {
                    Some(family) => edit.family = Some((family, bold, italic)),
                    None => {
                        edit.family = Some((Family::Helvetica, bold, italic));
                        edit.resource = Some(here.font.clone());
                    }
                }
                want[chars.clone()].iter_mut().for_each(|l| (l.bold, l.italic) = (bold, italic));
                format!("{} → bold {bold} italic {italic} (in {} {})", if k == 2 { "B" } else { "I" }, here.font, here.base_font)
            }
            4 => {
                let size = sizes[dice.next(sizes.len())];
                edit.size = Some(size);
                want[chars.clone()].iter_mut().for_each(|l| l.size = size);
                format!("size {size}")
            }
            5 => {
                // U: on unless all of it is underlined already.
                let on = !now.get(chars.clone()).is_some_and(|r| r.iter().all(|l| l.look.underline));
                edit.underline = Some(on);
                want[chars.clone()].iter_mut().for_each(|l| l.underline = on);
                format!("underline {on}")
            }
            6 => {
                let spacing = [0.0, 0.5, 2.0][dice.next(3)];
                edit.char_spacing = Some(spacing);
                format!("spacing {spacing}")
            }
            _ => {
                // x² and x₂ as the panel does them: two thirds of the line's size, raised or
                // lowered from it; off, back on the line at its size.
                let line = (0..want.len()).filter(|i| !raised[*i]).map(|i| want[i].size).reduce(f64::max).unwrap_or(12.0);
                let (size, rise) = [(line, 0.0), (line * 0.65, line * 0.33), (line * 0.65, -line * 0.14)][dice.next(3)];
                edit.size = Some(size);
                edit.rise = Some(rise);
                want[chars.clone()].iter_mut().for_each(|l| l.size = size);
                raised[chars.clone()].iter_mut().for_each(|r| *r = rise != 0.0);
                format!("raise {rise} size {size}")
            }
        };
        history.push(format!("step {step}: bytes {range:?}: {label}"));
        let style = if typed.is_some() { text::BlockStyle::default() } else { text::BlockStyle { ranges: vec![edit], ..Default::default() } };
        if let Some(new) = typed {
            text = new;
        }
        let kept = doc.clone();
        if let Err(e) = text::rewrite_block(&mut doc, 0, 0, Some(&text), &style) {
            panic!("seed {seed}, step {step}: the edit failed: {e:?}\n{}", history.join("\n"));
        }
        doc = reopen(&doc);
        let page = String::from_utf8_lossy(&page_content_bytes(&doc, 0)).into_owned();
        let read = read_letters(&doc, &text).unwrap_or_else(|e| panic!("seed {seed}, step {step}: {e}\n{}\n{page}", history.join("\n")));
        for (at, got) in read.iter().enumerate() {
            if fresh.get(at).copied().unwrap_or(false) {
                want[at] = got.look;
                fresh[at] = false;
                continue;
            }
            let asked = &want[at];
            let same = got.look.bold == asked.bold
                && got.look.italic == asked.italic
                && (got.look.size - asked.size).abs() < 0.01
                && got.look.color.iter().zip(asked.color).all(|(a, b)| (a - b).abs() < 0.01)
                && got.look.underline == asked.underline;
            assert!(
                same,
                "seed {seed}, step {step}: letter {at} reads {:?} in {} {}, wanted {asked:?}\n{}\n{page}",
                got.look,
                got.font,
                got.base_font,
                history.join("\n")
            );
        }
        let stretched = pdfcraft_content::parse(page.as_bytes())
            .ops
            .iter()
            .any(|op| op.is("Tz") && op.operands.first().and_then(|o| o.as_f64()).is_some_and(|z| (z - 100.0).abs() > 1e-6));
        if stretched {
            let before: Vec<String> = text::text_lines(&kept, 0)
                .unwrap()
                .iter()
                .map(|l| format!("{:?} x {:.3}..{:.3} size {} font {} {}", l.text, l.rect[0], l.rect[2], l.size, l.font, l.base_font))
                .collect();
            panic!("seed {seed}, step {step}: letters stretched (Tz)\n{}\nbefore:\n{}\n{page}", history.join("\n"), before.join("\n"));
        }
    }
}

/// How many sequences each sweep runs, and how long: `PDFCRAFT_SWEEP=<sequences>x<steps>` runs a
/// longer search locally (CI keeps the default).
fn rounds() -> (u64, usize) {
    std::env::var("PDFCRAFT_SWEEP")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
        .unwrap_or((12, 40))
}

/// Text in a standard font, as Ctrl+T types it (Helvetica), restyled letter by letter.
#[test]
fn letters_in_a_standard_font_restyled_one_by_one_keep_what_was_asked() {
    let (count, steps) = rounds();
    for seed in 1..1 + count {
        sweep("BT /F1 12 Tf 72 700 Td (abcdefghijk) Tj ET", "abcdefghijk", seed, steps);
    }
}

/// Text Word drew slanted (its italic: a leaning text matrix) among upright text.
#[test]
fn letters_beside_a_slant_word_drew_restyled_one_by_one_keep_what_was_asked() {
    let content = "BT /F2 12 Tf 1 0 0 1 72 700 Tm (ab) Tj 1 0 0.33 1 84.24 700 Tm (ab) Tj 1 0 0 1 96.48 700 Tm (abababa) Tj ET";
    let (count, steps) = rounds();
    for seed in 201..201 + count {
        sweep(content, "abababababa", seed, steps);
    }
}

/// Thai typed into a box (set in TH Sarabun), restyled a letter at a time.
#[test]
fn thai_letters_restyled_one_by_one_keep_what_was_asked() {
    if Family::Sarabun.craft(false, false).is_none() {
        return;
    }
    let text = "สวัสดีครับทุกคน";
    let mut doc = text_page("BT /F1 12 Tf 72 700 Td (abc) Tj ET");
    let thai = text::BlockStyle { family: Some((Family::Sarabun, false, false)), ..Default::default() };
    text::rewrite_block(&mut doc, 0, 0, Some(text), &thai).unwrap();
    let (count, steps) = rounds();
    // Thai is shaped at every edit, and slower: half as many.
    for seed in 301..301 + count.div_ceil(2) {
        sweep_doc(reopen(&doc), text, seed, steps);
    }
}

/// Text in a font of the file's own (a subset of Arial with no bold or italic face beside it).
#[test]
fn letters_in_a_files_own_font_restyled_one_by_one_keep_what_was_asked() {
    let (count, steps) = rounds();
    let only: Option<u64> = std::env::var("PDFCRAFT_SWEEP_SEED").ok().and_then(|v| v.parse().ok());
    for seed in (101..101 + count).filter(|s| only.is_none_or(|o| o == *s)) {
        sweep("BT /F2 12 Tf 72 700 Td (abababababa) Tj ET", "abababababa", seed, steps);
    }
}

/// No range style: each field left as it is.
fn plain(range: std::ops::Range<usize>) -> text::RangeStyle {
    text::RangeStyle { range, family: None, resource: None, size: None, color: None, underline: None, char_spacing: None, scale: None, rise: None }
}

/// Restyles page 0's only paragraph, holding `text`, with `ranges`, and reopens it.
fn restyled(doc: &Document, text: &str, ranges: Vec<text::RangeStyle>) -> Document {
    let mut doc = doc.clone();
    text::rewrite_block(&mut doc, 0, 0, Some(text), &text::BlockStyle { ranges, ..Default::default() }).unwrap();
    reopen(&doc)
}

/// The texts of page 0's paragraphs.
fn paragraphs(doc: &Document) -> Vec<String> {
    text::text_blocks(doc, 0).unwrap().into_iter().map(|b| b.text).collect()
}

/// The underlined parts of page 0's only paragraph, as text.
fn underlined(doc: &Document) -> Vec<String> {
    let blocks = text::text_blocks(doc, 0).unwrap();
    let [b] = blocks.as_slice() else { panic!("one paragraph: {:?}", paragraphs(doc)) };
    b.underlined_parts.iter().filter_map(|r| b.editor_text.get(r.clone()).map(str::to_owned)).collect()
}

/// Thai in TH Sarabun on page 0, or `None` in a build without the Thai fonts.
fn thai_page(text: &str) -> Option<Document> {
    Family::Sarabun.craft(false, false)?;
    let mut doc = text_page("BT /F1 12 Tf 72 700 Td (abc) Tj ET");
    text::rewrite_block(&mut doc, 0, 0, Some(text), &text::BlockStyle { family: Some((Family::Sarabun, false, false)), ..Default::default() })
        .ok()?;
    Some(reopen(&doc))
}

/// Making "hij" bigger, with only "ij" underlined, underlined "h" too; a range over part of an
/// underline took it off the rest.
#[test]
fn restyling_past_an_underline_does_not_spread_it() {
    let text = "abcdefghijk";
    let doc = reopen(&text_page("BT /F1 12 Tf 72 700 Td (abcdefghijk) Tj ET"));
    let doc = restyled(&doc, text, vec![text::RangeStyle { underline: Some(true), ..plain(8..10) }]);
    let doc = restyled(&doc, text, vec![text::RangeStyle { size: Some(18.0), ..plain(7..10) }]);
    assert_eq!(underlined(&doc), ["ij"]);
    let doc = restyled(&doc, text, vec![text::RangeStyle { color: Some([1.0, 0.0, 0.0]), ..plain(9..11) }]);
    assert_eq!(underlined(&doc), ["ij"]);
}

/// Letter spacing asked for was squeezed back into the letters' old width (`Tz`).
#[test]
fn letter_spacing_asked_for_is_not_squeezed_away() {
    let doc = reopen(&text_page("BT /F1 12 Tf 72 700 Td (abcdefghijk) Tj ET"));
    let doc = restyled(&doc, "abcdefghijk", vec![text::RangeStyle { char_spacing: Some(2.0), ..plain(1..4) }]);
    let page = String::from_utf8_lossy(&page_content_bytes(&doc, 0)).into_owned();
    assert!(!page.lines().any(|l| l.ends_with(" Tz") && l != "100 Tz"), "{page}");
    let lines = text::text_lines(&doc, 0).unwrap();
    let spaced = lines.iter().find(|l| l.text == "bcd").unwrap_or_else(|| panic!("{lines:?}"));
    // b, c and d in Helvetica at 12 points, and 2 points after each.
    let width = spaced.rect[2] - spaced.rect[0];
    assert!((width - (6.672 + 6.0 + 6.672 + 6.0)).abs() < 0.01, "{width}");
    // Spacing for the whole paragraph, with a part in another colour.
    let doc = reopen(&text_page("BT /F1 12 Tf 72 700 Td (abcdefghijk) Tj ET"));
    let mut spaced = doc.clone();
    let style = text::BlockStyle {
        char_spacing: Some(2.0),
        ranges: vec![text::RangeStyle { color: Some([1.0, 0.0, 0.0]), ..plain(1..4) }],
        ..Default::default()
    };
    text::rewrite_block(&mut spaced, 0, 0, Some("abcdefghijk"), &style).unwrap();
    let page = String::from_utf8_lossy(&page_content_bytes(&reopen(&spaced), 0)).into_owned();
    assert!(!page.lines().any(|l| l.ends_with(" Tz") && l != "100 Tz"), "{page}");
}

/// In "abababababa" with 2..4 underlined, the underline read as on 0..2, the first "ab".
#[test]
fn an_underline_reads_on_its_own_letters_in_repeated_text() {
    let doc = reopen(&text_page("BT /F2 12 Tf 72 700 Td (abababababa) Tj ET"));
    let doc = restyled(&doc, "abababababa", vec![text::RangeStyle { underline: Some(true), ..plain(2..4) }]);
    assert_eq!(text::text_blocks(&doc, 0).unwrap()[0].underlined_parts, std::slice::from_ref(&(2..4)));
}

/// A letter typed or deleted before an underline moved it onto the letters beside it. One typed
/// inside it or right after it is underlined too, as a typed letter takes the look before it.
#[test]
fn an_underline_moves_with_its_letters_as_text_is_typed() {
    let doc = reopen(&text_page("BT /F1 12 Tf 72 700 Td (abcdefgh) Tj ET"));
    let doc = restyled(&doc, "abcdefgh", vec![text::RangeStyle { underline: Some(true), ..plain(2..4) }]);
    for (typed, want) in [("bcdefgh", "cd"), ("xabcdefgh", "cd"), ("abxcdefgh", "cd"), ("abcxdefgh", "cxd"), ("abcdxefgh", "cdx")] {
        let mut edited = doc.clone();
        text::rewrite_block(&mut edited, 0, 0, Some(typed), &text::BlockStyle::default()).unwrap();
        assert_eq!(underlined(&reopen(&edited)), [want], "{typed}");
    }
}

/// Thai with a bold or italic word lost it when a letter was typed: redrawn in one face.
#[test]
fn bold_and_italic_thai_keep_their_face_as_text_is_typed() {
    let text = "สวัสดีครับ";
    let Some(doc) = thai_page(text) else { return };
    for (bold, italic) in [(true, false), (false, true)] {
        let mut typed = restyled(&doc, text, vec![text::RangeStyle { family: Some((Family::Sarabun, bold, italic)), ..plain(9..18) }]);
        text::rewrite_block(&mut typed, 0, 0, Some("สวัสดีครับก"), &text::BlockStyle::default()).unwrap();
        let lines = text::text_lines(&reopen(&typed), 0).unwrap();
        let word = lines.iter().find(|l| l.text == "สดี").unwrap_or_else(|| panic!("{:?}", lines.iter().map(|l| &l.text).collect::<Vec<_>>()));
        assert_eq!((word.bold, word.italic), (bold, italic));
    }
}

/// Thai letters spaced out, beside letters that aren't, read with a space after them: the
/// spacing after a shaped run's last letter was left out of the run.
#[test]
fn spaced_thai_beside_other_letters_reads_without_spaces() {
    let text = "สวัสดีครับ";
    let Some(doc) = thai_page(text) else { return };
    for spaced in [9..18, 0..9, 18..27] {
        let doc = restyled(&doc, text, vec![text::RangeStyle { char_spacing: Some(2.0), ..plain(spaced.clone()) }]);
        let doc = restyled(&doc, text, vec![text::RangeStyle { color: Some([1.0, 0.0, 0.0]), ..plain(spaced.end..text.len()) }]);
        assert_eq!(paragraphs(&doc), [text], "{spaced:?}");
    }
}

/// A superscript beside a subscript (x² then x₂, each two thirds of the line's size) came apart
/// into paragraphs of their own.
#[test]
fn a_superscript_beside_a_subscript_stays_in_its_paragraph() {
    let doc = reopen(&text_page("BT /F1 12 Tf 72 700 Td (abcdefghijk) Tj ET"));
    let doc = restyled(
        &doc,
        "abcdefghijk",
        vec![
            text::RangeStyle { size: Some(7.8), rise: Some(3.96), ..plain(2..4) },
            text::RangeStyle { size: Some(7.8), rise: Some(-1.68), ..plain(4..6) },
        ],
    );
    assert_eq!(paragraphs(&doc), ["abcdefghijk"]);
}

/// A slanted letter raised or lowered was drawn the lean's width from its place: a gap that read
/// as a space.
#[test]
fn a_slanted_letter_raised_stays_beside_its_neighbours() {
    let text = "abababababa";
    let doc = reopen(&text_page("BT /F2 12 Tf 72 700 Td (abababababa) Tj ET"));
    let italic = text::RangeStyle { family: Some((Family::Helvetica, false, true)), resource: Some("F2".into()), ..plain(4..6) };
    let doc = restyled(&doc, text, vec![italic]);
    for rise in [3.96, -1.68] {
        let raised = restyled(&doc, text, vec![text::RangeStyle { size: Some(7.8), rise: Some(rise), ..plain(4..6) }]);
        let again = restyled(&raised, text, vec![text::RangeStyle { size: Some(7.8), rise: Some(-rise), ..plain(4..6) }]);
        assert_eq!(paragraphs(&raised), [text], "{rise}");
        assert_eq!(paragraphs(&again), [text], "{rise}, then {}", -rise);
        // Made upright and slanted again while raised.
        for italic in [false, true] {
            let turned = text::RangeStyle { family: Some((Family::Helvetica, false, italic)), resource: Some("F2".into()), ..plain(4..6) };
            let turned = restyled(&raised, text, vec![turned]);
            assert_eq!(paragraphs(&turned), [text], "{rise}, italic {italic}");
        }
    }
}

/// Typed with Ctrl+T, each letter set in a font installed here (Britannic Bold, Arial), and
/// restyled one by one: the owner's own tests. Skipped on a machine without those fonts.
#[test]
fn letters_in_installed_fonts_restyled_one_by_one_keep_what_was_asked() {
    let fonts = installed();
    if fonts.is_empty() {
        return;
    }
    let text = "abcdefghijk";
    let mut doc = text_page("BT /F1 12 Tf 72 700 Td (abcdefghijk) Tj ET");
    let ranges = (0..text.len()).map(|i| text::RangeStyle { family: Some((fonts[i % fonts.len()], false, false)), ..plain(i..i + 1) }).collect();
    text::rewrite_block(&mut doc, 0, 0, Some(text), &text::BlockStyle { ranges, ..Default::default() }).unwrap();
    let doc = reopen(&doc);
    let (count, steps) = rounds();
    // Each edit embeds the installed faces again, and is slower: half as many.
    for seed in 401..401 + count.div_ceil(2) {
        sweep_doc(doc.clone(), text, seed, steps);
    }
}

/// Thai and English in one box, a part recoloured: every letter keeps its width. The Thai, drawn
/// shaped, can't be measured back from its font, so the run read about 1.4 times wider than its
/// letters, and each part was drawn stretched to that (`Tz` 140): a copy of the owner's
/// "บริษัท สมิติเวช จำกัด (มหาชน) Samitivej Public Company Limited", made part by part
/// (Ctrl+drag, Copy and Paste), wrapped and ran over the paragraph below.
#[test]
fn thai_and_english_in_one_run_keep_their_widths_when_a_part_is_recoloured() {
    use crate::added::{AddedText, Content};
    if Family::Sarabun.craft(false, false).is_none() {
        return; // built without craft-fonts
    }
    for bold in [false, true] {
        let mut doc = text_page("BT /F1 12 Tf 72 700 Td (x) Tj ET");
        let text = AddedText {
            text: "บริษัท สมิติเวช จำกัด (มหาชน)   Samitivej Public Company Limited".into(),
            rect: [100.0, 500.0, 500.0, 518.0],
            family: Family::Sarabun,
            bold,
            size: 16.0,
            ..Default::default()
        };
        let at = crate::added::add_content(&mut doc, 0, &Content::Text(text)).unwrap();
        crate::added::release_content(&mut doc, 0, at).unwrap();
        let doc = reopen(&doc);
        let width = |doc: &Document| {
            let lines = text::text_lines(doc, 0).unwrap();
            let mine: Vec<_> = lines.iter().filter(|l| l.rect[1] < 600.0).collect();
            mine.iter().map(|l| l.rect[2]).fold(f64::MIN, f64::max) - mine.iter().map(|l| l.rect[0]).fold(f64::MAX, f64::min)
        };
        let before = width(&doc);
        let blocks = text::text_blocks(&doc, 0).unwrap();
        let b = blocks.iter().position(|b| b.text.contains("Sami")).unwrap();
        let et = blocks[b].editor_text.clone();
        let mut out = doc.clone();
        let pink = text::RangeStyle { color: Some([1.0, 0.4, 0.6]), ..plain(0.."บริษัท".len()) };
        text::rewrite_block(&mut out, 0, b, Some(&et), &text::BlockStyle { ranges: vec![pink], ..Default::default() }).unwrap();
        let out = reopen(&out);
        let page = String::from_utf8_lossy(&page_content_bytes(&out, 0)).into_owned();
        assert!(!page.lines().any(|l| l.ends_with(" Tz") && l != "100 Tz"), "bold {bold}: {page}");
        let after = width(&out);
        assert!((after - before).abs() < before * 0.02, "bold {bold}: {before} wide, then {after}");
    }
}

/// Thai letters set in a font without Thai whose family name says "Bold" (Britannic Bold, one
/// regular face) stand in regular, as asked: they stood in bold.
#[test]
fn thai_in_a_font_named_bold_without_thai_stands_in_regular() {
    let fams = pdfcraft_fonts::installed_families();
    let Some(britannic) = fams.iter().position(|f| f.name == "Britannic Bold").and_then(|i| u16::try_from(i).ok()) else { return };
    let text = "สวัสดีครับ";
    let Some(doc) = thai_page(text) else { return };
    let bold = restyled(&doc, text, vec![text::RangeStyle { family: Some((Family::Sarabun, true, false)), ..plain(0..9) }]);
    for doc in [&doc, &bold] {
        let set = restyled(doc, text, vec![text::RangeStyle { family: Some((Family::Installed(britannic), false, false)), ..plain(0..9) }]);
        let lines = text::text_lines(&set, 0).unwrap();
        let first = lines.iter().find(|l| l.text.starts_with('ส')).unwrap();
        assert!(!first.bold, "{lines:?}");
    }
}

#[test]
fn recolouring_a_later_row_keeps_a_paragraph_whose_first_word_is_a_span() {
    // A first word in its own `/Span` (shaped Thai carries one with its `/ActualText`): the
    // marker around a paragraph whose second row alone is rewritten opened inside that span and
    // closed past it, and the paragraph read back as its first word alone.
    let doc = text_page(concat!(
        "/Span <</ActualText <FEFF0041006C007000680061>>> BDC BT /F1 12 Tf 72 700 Td (Alpha) Tj ET EMC ",
        "BT /F1 12 Tf 102.684 700 Td ( beta gamma) Tj ET BT /F1 12 Tf 72 686 Td (Limited) Tj ET"
    ));
    let b = text::text_blocks(&doc, 0).unwrap().remove(0);
    let at = b.editor_text.find("ited").unwrap();
    let r = text::RangeStyle { color: Some([0.1, 0.4, 0.9]), ..plain(at..at + 4) };
    let out = restyled(&doc, &b.editor_text, vec![r]);
    assert_eq!(paragraphs(&out), paragraphs(&doc));
}

#[test]
fn spaces_between_two_recoloured_words_are_all_kept() {
    // Three black spaces between two words recoloured green: drawn black between green parts,
    // they read back as one space.
    let doc = text_page("BT /F1 12 Tf 72 700 Td (Alpha   Beta) Tj ET");
    let b = text::text_blocks(&doc, 0).unwrap().remove(0);
    let green = |r: std::ops::Range<usize>| text::RangeStyle { color: Some([0.0, 0.6, 0.2]), ..plain(r) };
    let out = restyled(&doc, &b.editor_text, vec![green(0..5), green(8..12)]);
    assert_eq!(paragraphs(&out), ["Alpha   Beta"]);
}

#[test]
fn spaces_left_between_a_spaced_word_and_a_coloured_one_are_all_kept() {
    // "Alpha " spaced, "Beta" green: the two spaces left between were drawn on their own, and
    // read back as one.
    let doc = text_page("BT /F1 12 Tf 72 700 Td (Alpha   Beta) Tj ET");
    let b = text::text_blocks(&doc, 0).unwrap().remove(0);
    let out = restyled(
        &doc,
        &b.editor_text,
        vec![text::RangeStyle { char_spacing: Some(0.5), ..plain(0..6) }, text::RangeStyle { color: Some([0.0, 0.6, 0.2]), ..plain(8..12) }],
    );
    assert_eq!(paragraphs(&out), ["Alpha   Beta"]);
}

#[test]
fn spaced_thai_keeps_its_spacing_when_another_part_is_restyled() {
    // Thai is drawn shaped, its spacing in each glyph's place: written with no `Tc`, it read back
    // as none, and recolouring another word drew the spaced letters close again.
    let text = "สวัสดีครับทุกคน";
    let Some(doc) = thai_page(text) else { return };
    let width = |d: &Document| text::text_blocks(d, 0).unwrap().first().map_or(0.0, |b| b.rect[2] - b.rect[0]);
    let spaced = restyled(&doc, text, vec![text::RangeStyle { char_spacing: Some(1.0), ..plain(12..27) }]);
    assert!(width(&spaced) > width(&doc) + 4.0, "{} then {}", width(&doc), width(&spaced));
    let lines = text::text_lines(&spaced, 0).unwrap();
    assert!(lines.iter().any(|l| (l.char_spacing() - 1.0).abs() < 0.01), "{lines:?}");
    let again = restyled(&spaced, text, vec![text::RangeStyle { color: Some([1.0, 0.0, 0.0]), ..plain(36..39) }]);
    assert!((width(&again) - width(&spaced)).abs() < 0.05, "{} then {}", width(&spaced), width(&again));
    assert_eq!(paragraphs(&again), [text]);
}

#[test]
fn spaced_thai_keeps_its_marks_over_their_letter() {
    // A letter's marks are glyphs after it with no text of their own: the letter's spacing was
    // given before them, and moved them over the next letter ("ส ว ัส").
    let text = "วั";
    let Some(doc) = thai_page(text) else { return };
    let spaced = restyled(&doc, text, vec![text::RangeStyle { char_spacing: Some(6.0), ..plain(0..text.len()) }]);
    let ink = |d: &Document| {
        let bytes = pdfcraft_cos::write_incremental(d, &pdfcraft_cos::SaveOptions::default()).unwrap();
        let mut r = pdfcraft_render::PageRenderer::new(std::sync::Arc::new(bytes), pdfcraft_render::RenderConfig::default());
        let p = r.render(pdfcraft_render::RenderRequest { page: 0, kind: pdfcraft_render::RequestKind::Pixels, scale: 4.0, ..Default::default() });
        let dark = (0..p.width * p.height).filter(|i| p.rgba.get(*i as usize * 4).is_some_and(|v| *v < 128)).map(|i| i % p.width);
        let (lo, hi) = dark.fold((u32::MAX, 0), |(lo, hi), x| (lo.min(x), hi.max(x)));
        hi.saturating_sub(lo)
    };
    let (plain_ink, spaced_ink) = (ink(&doc), ink(&spaced));
    assert!(plain_ink > 0 && spaced_ink.abs_diff(plain_ink) <= 2, "{plain_ink} px wide, then {spaced_ink}");
}

/// Thai slanted by hand, as a fake italic is (a face installed without an italic, or another
/// program's slant), raised, with small letters raised as far right after it (the letter sweep's
/// seed 304: "ค" at 18 pt, then "รั" at 7.8 pt). A slanted span was read from where its box
/// starts, its descenders' lean left of where its pen does, so each edit drew it that much
/// further right: into the letters after it, and the paragraph came apart there.
#[test]
fn thai_slanted_by_hand_stays_in_place_and_in_its_paragraph() {
    let text = "สวัครั";
    let Some(doc) = thai_page(text) else { return };
    let mut doc = restyled(
        &doc,
        text,
        vec![
            text::RangeStyle { size: Some(18.0), rise: Some(3.96), ..plain(9..12) },
            text::RangeStyle { size: Some(7.8), rise: Some(3.96), ..plain(12..18) },
        ],
    );
    // The "ค" leaned as a fake italic: the text matrix sheared, its glyph kept where it was.
    let content = String::from_utf8_lossy(&page_content_bytes(&doc, 0)).into_owned();
    let start = content.find("<FEFF0E04>").unwrap();
    let tm_at = start + content[start..].find(" Tm").unwrap();
    let line_at = content[..tm_at].rfind('\n').unwrap() + 1;
    let x: f64 = content[line_at..tm_at].split_whitespace().nth(4).unwrap().parse().unwrap();
    let leaned = format!("{}1 0 0.2126 1 {} 700 Tm{}", &content[..line_at], x - 0.2126 * 3.96, &content[tm_at + 3..]);
    let stream = doc.add(Object::Stream(pdfcraft_cos::Stream::from_raw(pdfcraft_cos::Dict::new(), leaned.into_bytes())));
    let page = pdfcraft_model::pages(&doc)[0].obj;
    doc.update_dict(page, |d| d.set(b"Contents".to_vec(), Object::Ref(stream))).unwrap();
    let doc = reopen(&doc);
    let place = |doc: &Document| text::text_lines(doc, 0).unwrap().iter().find(|l| l.text == "ค").map(|l| l.rect).unwrap();
    let before = place(&doc);
    // Another part recoloured, twice: the slanted letter is redrawn where it was read.
    let mut doc = doc;
    for colour in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
        doc = restyled(&doc, text, vec![text::RangeStyle { color: Some(colour), ..plain(0..3) }]);
        assert_eq!(paragraphs(&doc), [text]);
    }
    let after = place(&doc);
    assert!((after[0] - before[0]).abs() < 0.01 && (after[2] - before[2]).abs() < 0.01, "it stays where it was: {before:?} -> {after:?}");
}

/// A justified Thai paragraph with a code in it set in a wider font (the owner's test file: the
/// "(WI-S0-MIS-015-00)" of a form set in Calibri bold). The wider code wraps the row's last words
/// to the next row and the rest of the row is spread across its few spaces, a gap wider than
/// one and a half times the size beside the code. The rewrite drew both in its own paragraph
/// marker, yet the row was read back as two paragraphs, and with the row after it three: a font
/// set on them then drew each where it starts, on top of each other.
#[test]
fn a_justified_row_spread_wide_by_a_wider_part_stays_one_paragraph() {
    let text = "สำหรับผู้ใช้ทั่วไป (WI-S0-MIS-015-00) ของบริษัทสมิติเวช จำกัด (มหาชน) อย่างเคร่งครัด โดยถือว่าคู่มือฉบับนี้";
    let Some(doc) = thai_page(text) else { return };
    let justified = |ranges: Vec<text::RangeStyle>| text::BlockStyle {
        align: Some(crate::added::Align::Justify),
        width: Some(360.0),
        ranges,
        ..Default::default()
    };
    let mut doc = doc;
    text::rewrite_block(&mut doc, 0, 0, Some(text), &justified(Vec::new())).unwrap();
    let doc = reopen(&doc);
    assert_eq!(paragraphs(&doc), [text]);
    let code = text.find('(').unwrap()..text.find(')').unwrap() + 1;
    for size in [14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0] {
        let mut wide = doc.clone();
        let range = text::RangeStyle { family: Some((Family::Helvetica, true, false)), size: Some(size), ..plain(code.clone()) };
        text::rewrite_block(&mut wide, 0, 0, Some(text), &justified(vec![range])).unwrap();
        let wide = reopen(&wide);
        assert_eq!(paragraphs(&wide), [text], "the code at {size} pt");
        // Set back as the rest, it rewraps as one paragraph again, as many rows as it had.
        let range = text::RangeStyle { family: Some((Family::Sarabun, false, false)), size: Some(12.0), ..plain(code.clone()) };
        let mut back = wide.clone();
        text::rewrite_block(&mut back, 0, 0, Some(text), &justified(vec![range])).unwrap();
        let back = reopen(&back);
        assert_eq!(paragraphs(&back), [text], "set back from {size} pt");
        assert_eq!(rows(&back), rows(&doc), "set back from {size} pt");
    }
}

/// How many rows page 0's only paragraph has.
fn rows(doc: &Document) -> usize {
    text::text_blocks(doc, 0).unwrap().first().map_or(0, |b| b.editor_text.lines().count())
}

/// A Thai paragraph wrapped where a word ends with no space after it ("โดย|ถือว่า"), read back:
/// its text is the text as typed. Its rows were joined with a space each, so "โดยถือว่า" read
/// "โดย ถือว่า", though the wrap recorded it took no space (`/PCSoft` with `/N 0`).
#[test]
fn a_thai_paragraph_wrapped_between_words_reads_back_without_a_space_there() {
    let text = "สำหรับผู้ใช้ทั่วไป (WI-S0-MIS-015-00) ของบริษัทสมิติเวช จำกัด (มหาชน) อย่างเคร่งครัด โดยถือว่าคู่มือฉบับนี้";
    let Some(mut doc) = thai_page(text) else { return };
    let style = text::BlockStyle { align: Some(crate::added::Align::Justify), width: Some(300.0), ..Default::default() };
    text::rewrite_block(&mut doc, 0, 0, Some(text), &style).unwrap();
    let doc = reopen(&doc);
    assert!(rows(&doc) > 1, "it wraps");
    assert_eq!(paragraphs(&doc), [text]);
}
