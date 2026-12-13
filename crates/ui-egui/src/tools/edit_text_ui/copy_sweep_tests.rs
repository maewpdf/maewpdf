//! Thai edition: paragraphs styled as a user would, letter by letter, then copied as Ctrl+drag and
//! Copy and Paste copy them. A copy of "บริษัท สมิติเวช จำกัด (มหาชน) Samitivej Public Company
//! Limited" with its first word pink came out 1.4 times wider and wrapped over the paragraph below
//! (owner's report, 2026-12-10). Each copy must read as its paragraph does: every letter's weight,
//! slant, size, colour, underline and face, in as many rows and as wide.

use super::*;
use pdfcraft_engine::{Edit, FontFamily, ObjectKind, ObjectTarget, RangeStyle, Session};

/// One letter as read: its text, bold, italic, size, colour, underline and face.
type Look = (String, bool, bool, i64, [i64; 3], bool, String);

/// The face's family as its name gives it: "Arial" of "ABCDEF+Arial-BoldItalic".
fn face_family(base_font: &str) -> String {
    let name = base_font.split_once('+').filter(|(tag, _)| tag.len() == 6).map_or(base_font, |(_, rest)| rest);
    name.split(['-', ',']).next().unwrap_or(name).to_ascii_lowercase()
}

fn looks(b: &pdfcraft_engine::TextBlock, lines: &[pdfcraft_engine::TextLine]) -> Vec<Look> {
    let text = &b.editor_text;
    let mut out = Vec::new();
    for (range, index) in b.edited_spans(text) {
        let Some(line) = lines.get(index) else { continue };
        for (at, c) in text.get(range.clone()).unwrap_or_default().char_indices() {
            if c.is_whitespace() {
                continue;
            }
            let at = range.start + at;
            let under = b.underlined && (b.underlined_parts.is_empty() || b.underlined_parts.iter().any(|p| p.contains(&at)));
            let colour = line.color.map(|v| (v * 100.0).round() as i64);
            out.push((c.to_string(), line.bold, line.italic, (line.size * 10.0).round() as i64, colour, under, face_family(&line.base_font)));
        }
    }
    out
}

/// A pseudo-random sequence, the same on every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

fn plain(range: std::ops::Range<usize>) -> RangeStyle {
    RangeStyle { range, family: None, resource: None, size: None, color: None, underline: None, char_spacing: None, scale: None, rise: None }
}

fn families() -> Vec<FontFamily> {
    let mut all = vec![FontFamily::Helvetica, FontFamily::Times];
    if FontFamily::Sarabun.craft(false, false).is_some() {
        all.push(FontFamily::Sarabun);
    }
    let installed = pdfcraft_fonts::installed_families();
    for name in ["AngsanaUPC", "Britannic Bold", "Arial"] {
        if let Some(i) = installed.iter().position(|f| f.name == name).and_then(|i| u16::try_from(i).ok()) {
            all.push(FontFamily::Installed(i));
        }
    }
    all
}

/// A Thai mark that sits on the letter before it: a part never starts with one.
fn is_thai_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E)
}

/// A random part of `text`, at character boundaries, not empty.
fn part(text: &str, dice: &mut Dice) -> std::ops::Range<usize> {
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).filter(|&i| !text[i..].chars().next().is_some_and(is_thai_mark)).collect();
    let a = starts[dice.next(starts.len())];
    let after: Vec<usize> = starts.iter().copied().filter(|&i| i > a).chain(std::iter::once(text.len())).collect();
    let b = after[dice.next(after.len().min(6))];
    a..b
}

/// The copy of block 0 that Ctrl+drag, or Copy and Paste in Edit text & images, drops `down`
/// points lower: the paragraph as a box, fitted again and as wide as it, with its parts.
fn dragged_copy(s: &mut Session, id: pdfcraft_engine::DocId, down: f64) {
    let doc = s.get(id).unwrap();
    let b = doc.text_blocks(0).remove(0);
    let runs = layout::copied_runs(&b, &doc.text_lines(0));
    let text = pdfcraft_engine::AddedText {
        text: pdfcraft_fonts::thai_text::from_presentation_forms(&b.editor_text).into_owned(),
        rect: [b.rect[0], b.rect[1] - down, b.rect[2], b.rect[3] - down],
        ..look_of(&b)
    };
    let text = layout::refitted(&text, 612.0);
    let edit = if runs.is_empty() { Edit::AddText { page: 0, text } } else { Edit::AddStyledText { page: 0, text, runs } };
    s.apply(id, edit).unwrap();
}

fn pasted_copy(s: &mut Session, id: pdfcraft_engine::DocId, down: f64) {
    let doc = s.get(id).unwrap();
    let clip = doc.copy_objects(0, &[ObjectTarget { kind: ObjectKind::Text, index: 0 }]).unwrap();
    s.apply(id, Edit::PasteObjects { page: 0, clip: std::sync::Arc::new(clip), offset: [0.0, -down] }).unwrap();
}

fn check(s: &Session, id: pdfcraft_engine::DocId, down: f64, how: &str, history: &[String]) -> Result<(), String> {
    let doc = s.get(id).unwrap();
    let blocks = doc.text_blocks(0);
    let lines = doc.text_lines(0);
    let original = blocks.first().ok_or("no paragraph")?;
    let near = |b: &pdfcraft_engine::TextBlock| (b.rect[3] - (original.rect[3] - down)).abs() < original.size.max(4.0);
    let copies: Vec<_> = blocks.iter().filter(|b| near(b)).collect();
    let [copy] = copies.as_slice() else {
        let all: Vec<_> = blocks.iter().map(|b| (b.text.clone(), b.rect)).collect();
        return Err(format!("{how}: one copy {down} lower expected: {all:?}\n{}", history.join("\n")));
    };
    let (want, got) = (looks(original, &lines), looks(copy, &lines));
    if want != got {
        let first = want.iter().zip(&got).position(|(a, b)| a != b).unwrap_or(want.len().min(got.len()));
        return Err(format!(
            "{how}: letter {first} reads {:?}, wanted {:?} ({} and {} letters)\n{}",
            got.get(first),
            want.get(first),
            got.len(),
            want.len(),
            history.join("\n")
        ));
    }
    if copy.rows.len() != original.rows.len() {
        return Err(format!("{how}: {} rows, wanted {}\n{}", copy.rows.len(), original.rows.len(), history.join("\n")));
    }
    let (w0, w1) = (original.rect[2] - original.rect[0], copy.rect[2] - copy.rect[0]);
    if (w1 - w0).abs() > w0 * 0.03 + 1.0 {
        let parts = |b: &pdfcraft_engine::TextBlock| {
            b.lines
                .iter()
                .filter_map(|i| lines.get(*i))
                .map(|l| {
                    format!(
                        "{:?} {} Tz {:.1} Tc {:.2} {:.1} wide",
                        l.text,
                        l.base_font,
                        l.horizontal_scale(),
                        l.char_spacing(),
                        l.rect[2] - l.rect[0]
                    )
                })
                .collect::<Vec<_>>()
                .join("\n  ")
        };
        return Err(format!("{how}: {w1:.1} wide, wanted {w0:.1}\n  {}\nthe copy:\n  {}\n{}", parts(original), parts(copy), history.join("\n")));
    }
    Ok(())
}

fn sweep(seed: u64, text: &str, steps: usize) {
    let fams = families();
    let mut dice = Dice(seed);
    let mut s = Session::new();
    let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[255; 16]).unwrap())]).unwrap();
    let id = s.open("scan.pdf", None, pdf, None).unwrap();
    let family = fams[dice.next(fams.len())];
    let start = pdfcraft_engine::AddedText { text: text.into(), rect: [20.0, 560.0, 560.0, 580.0], family, size: 14.0, ..Default::default() };
    let start = pdfcraft_engine::fitted_text(&start, 612.0);
    s.apply(id, Edit::AddText { page: 0, text: start }).unwrap();
    s.apply(id, Edit::ReleaseContent { page: 0, index: 0 }).unwrap();
    let mut history = vec![format!("seed {seed}: {text:?} in {family:?}")];
    for step in 0..steps {
        let doc = s.get(id).unwrap();
        let b = doc.text_blocks(0).remove(0);
        let range = part(&b.editor_text, &mut dice);
        let mut r = plain(range.clone());
        let what = match dice.next(8) {
            6 => {
                r.scale = Some([90.0, 95.0, 97.0, 110.0][dice.next(4)]);
                format!("scale {:?}", r.scale)
            }
            7 => {
                r.char_spacing = Some([-0.5, 0.5, 1.0][dice.next(3)]);
                format!("spacing {:?}", r.char_spacing)
            }
            0 => {
                r.color = Some([[1.0, 0.37, 0.64], [0.0, 0.0, 0.0], [0.1, 0.4, 0.9], [0.0, 0.6, 0.2]][dice.next(4)]);
                format!("colour {:?}", r.color)
            }
            1 => {
                let f = fams[dice.next(fams.len())];
                r.family = Some((f, false, false));
                format!("font {f:?}")
            }
            2 | 3 => {
                let (bold, italic) = (dice.next(2) == 1, dice.next(2) == 1);
                let line = doc.text_lines(0);
                let own = b
                    .edited_spans(&b.editor_text)
                    .iter()
                    .find(|(sp, _)| sp.contains(&range.start))
                    .and_then(|(_, i)| line.get(*i))
                    .map(|l| l.base_font.clone());
                let f = own.as_deref().map(|base| layout::source_look(base, 12.0, [0.0; 3], false, false).family).unwrap_or(family);
                r.family = Some((f, bold, italic));
                format!("{f:?} bold {bold} italic {italic}")
            }
            4 => {
                r.size = Some([10.0, 14.0, 18.0][dice.next(3)]);
                format!("size {:?}", r.size)
            }
            _ => {
                r.underline = Some(dice.next(2) == 1);
                format!("underline {:?}", r.underline)
            }
        };
        history.push(format!("step {step}: {range:?} {what}"));
        let style = pdfcraft_engine::BlockStyle { ranges: vec![r], ..Default::default() };
        s.apply(id, Edit::EditTextBlock { page: 0, block: 0, text: b.editor_text.clone(), style }).unwrap();
        // Copied both ways, checked, and taken back.
        for (how, down) in [("Ctrl+drag or Ctrl+C", 200.0), ("Copy and Paste", 400.0)] {
            if how == "Ctrl+drag or Ctrl+C" {
                dragged_copy(&mut s, id, down)
            } else {
                pasted_copy(&mut s, id, down)
            }
            if let Err(e) = check(&s, id, down, how, &history) {
                panic!("{e}");
            }
            s.undo(id).unwrap();
        }
    }
}

fn rounds() -> (u64, usize) {
    std::env::var("PDFCRAFT_COPY_SWEEP")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
        .unwrap_or((6, 12))
}

#[test]
fn styled_paragraphs_copy_letter_for_letter() {
    let (count, steps) = rounds();
    let texts = ["บริษัท สมิติเวช จำกัด (มหาชน)   Samitivej Public Company Limited", "Dell Latitude 5440 notebook", "สวัสดีครับทุกคน"];
    let only: Option<u64> = std::env::var("PDFCRAFT_COPY_SEED").ok().and_then(|v| v.parse().ok());
    for seed in (1..=count).filter(|s| only.is_none_or(|o| o == *s)) {
        let text = texts[(seed as usize) % texts.len()];
        sweep(seed, text, steps);
    }
}
