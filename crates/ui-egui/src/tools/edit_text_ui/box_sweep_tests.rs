//! Thai edition: text boxes (Ctrl+T) styled part by part as a user would, with letters typed and
//! deleted between, then saved, opened again and made text of the page. Each must read as asked:
//! every letter's weight, slant, size, colour and height on its line, in as many rows and as wide.

use pdfcraft_engine::{AddedContent, AddedText, Edit, FontFamily, Session};

/// One letter as read: its text, bold, italic, size, colour and how far it is raised.
type Look = (char, bool, bool, i64, [i64; 3], i64);

/// A pseudo-random sequence, the same on every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

fn families() -> Vec<FontFamily> {
    let mut all = vec![FontFamily::Helvetica, FontFamily::Times];
    if FontFamily::Sarabun.craft(false, false).is_some() {
        all.push(FontFamily::Sarabun);
    }
    let installed = pdfcraft_fonts::installed_families();
    for name in ["AngsanaUPC", "Arial"] {
        if let Some(i) = installed.iter().position(|f| f.name == name).and_then(|i| u16::try_from(i).ok()) {
            all.push(FontFamily::Installed(i));
        }
    }
    all
}

fn is_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0E31 | 0x0E33..=0x0E3A | 0x0E47..=0x0E4E)
}

/// A random part of `text`, in characters, never starting or ending inside a Thai cluster.
fn part(text: &str, dice: &mut Dice) -> std::ops::Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let starts: Vec<usize> = (0..chars.len()).filter(|&i| !is_mark(chars[i]) && chars[i] != '\n').collect();
    let a = starts[dice.next(starts.len())];
    let ends: Vec<usize> = (a + 1..=chars.len()).filter(|&i| chars.get(i).is_none_or(|c| !is_mark(*c))).collect();
    let b = ends[dice.next(ends.len().min(6))];
    a..b
}

/// What each letter of `t` was asked to look like. A Thai mark is drawn in its letter's look,
/// whatever part it is in: a deletion can leave a mark of one look after a letter of another.
fn asked(t: &AddedText) -> Vec<Look> {
    let chars: Vec<char> = t.text.chars().collect();
    let look_at = |at: usize| {
        let r = t.runs.iter().find(|r| r.chars.contains(&at));
        let (bold, italic, size, color, rise) = r.map_or((t.bold, t.italic, t.size, t.color, 0.0), |r| (r.bold, r.italic, r.size, r.color, r.rise));
        (bold, italic, (size * 10.0).round() as i64, color.map(|v| (v * 100.0).round() as i64), (rise * 10.0).round() as i64)
    };
    let mut letter = 0;
    let mut out = Vec::new();
    for (at, &c) in chars.iter().enumerate() {
        if !is_mark(c) || at == 0 {
            letter = at;
        }
        if !c.is_whitespace() {
            let (bold, italic, size, color, rise) = look_at(letter);
            out.push((c, bold, italic, size, color, rise));
        }
    }
    out
}

/// What each letter of the page's one paragraph reads as, row by row, its height the row's
/// baseline it is drawn on.
fn read(doc: &pdfcraft_engine::Document) -> Result<(Vec<Vec<Look>>, f64), String> {
    let blocks = doc.text_blocks(0);
    let lines = doc.text_lines(0);
    let [b] = blocks.as_slice() else {
        return Err(format!("one paragraph expected: {:?}", blocks.iter().map(|b| &b.text).collect::<Vec<_>>()));
    };
    let mut rows = Vec::new();
    for row in &b.rows {
        let mut row_lines: Vec<_> = row.iter().filter_map(|i| lines.get(*i)).collect();
        row_lines.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        let mut out = Vec::new();
        for l in row_lines {
            let base = (l.baseline()[1] * 10.0).round() as i64;
            for c in l.text.chars().filter(|c| !c.is_whitespace()) {
                out.push((c, l.bold, l.italic, (l.size * 10.0).round() as i64, l.color.map(|v| (v * 100.0).round() as i64), base));
            }
        }
        rows.push(out);
    }
    Ok((rows, b.rect[2] - b.rect[0]))
}

/// `rows` of letters with each letter's height made relative to its row's first letter, and
/// `want` cut into rows as long and made relative the same way.
fn relative(want: &[Look], rows: &[Vec<Look>]) -> (Vec<Look>, Vec<Look>) {
    let (mut w, mut g) = (Vec::new(), Vec::new());
    let mut at = 0;
    for row in rows {
        let wanted = want.get(at..(at + row.len()).min(want.len())).unwrap_or_default();
        at += row.len();
        let (w0, g0) = (wanted.first().map_or(0, |l| l.5), row.first().map_or(0, |l| l.5));
        w.extend(wanted.iter().map(|l| (l.0, l.1, l.2, l.3, l.4, l.5 - w0)));
        g.extend(row.iter().map(|l| (l.0, l.1, l.2, l.3, l.4, l.5 - g0)));
    }
    w.extend(want.get(at..).unwrap_or_default().iter().cloned());
    (w, g)
}

fn compare(what: &str, want: &[Look], got: &[Look], history: &[String]) {
    if want != got {
        let at = want.iter().zip(got).position(|(a, b)| a != b).unwrap_or(want.len().min(got.len()));
        panic!(
            "{what}: letter {at} reads {:?}, wanted {:?} ({} and {} letters)\n{}",
            got.get(at),
            want.get(at),
            got.len(),
            want.len(),
            history.join("\n")
        );
    }
}

fn the_box(s: &Session, id: pdfcraft_engine::DocId) -> AddedText {
    match s.get(id).unwrap().added().iter().find(|a| a.page == 0).map(|a| &a.content) {
        Some(AddedContent::Text(t)) => t.clone(),
        other => panic!("no text box: {other:?}"),
    }
}

fn sweep(seed: u64, text: &str, steps: usize) {
    let fams = families();
    let mut dice = Dice(seed);
    let mut s = Session::new();
    let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[255; 16]).unwrap())]).unwrap();
    let id = s.open("scan.pdf", None, pdf, None).unwrap();
    let family = fams[dice.next(fams.len())];
    let start = AddedText { text: text.into(), rect: [40.0, 600.0, 400.0, 620.0], family, size: 16.0, ..Default::default() };
    s.apply(id, Edit::AddText { page: 0, text: pdfcraft_engine::fitted_text(&start, 612.0) }).unwrap();
    let mut history = vec![format!("seed {seed}: {text:?} in {family:?}")];
    for step in 0..steps {
        let now = the_box(&s, id);
        let chars = part(&now.text, &mut dice);
        let size = now.size;
        let (new, what) = match dice.next(10) {
            0 => {
                let c = [[1.0, 0.37, 0.64], [0.0, 0.0, 0.0], [0.1, 0.4, 0.9]][dice.next(3)];
                (pdfcraft_engine::restyle_part(&now, chars.clone(), |r| r.color = c), format!("colour {c:?}"))
            }
            1 => {
                let z = [10.0, 16.0, 24.0][dice.next(3)];
                (pdfcraft_engine::restyle_part(&now, chars.clone(), |r| r.size = z), format!("size {z}"))
            }
            2 => {
                let (b, i) = (dice.next(2) == 1, dice.next(2) == 1);
                (pdfcraft_engine::restyle_part(&now, chars.clone(), |r| (r.bold, r.italic) = (b, i)), format!("bold {b} italic {i}"))
            }
            3 => {
                let u = dice.next(2) == 1;
                (pdfcraft_engine::restyle_part(&now, chars.clone(), |r| r.underline = u), format!("underline {u}"))
            }
            4 => {
                let f = fams[dice.next(fams.len())];
                (pdfcraft_engine::restyle_part(&now, chars.clone(), |r| r.family = Some(f)), format!("font {f:?}"))
            }
            5 => {
                let (z, rise, name) =
                    [(size * 0.65, size * 0.33, "x²"), (size * 0.65, -size * 0.14, "x₂"), (size, 0.0, "back on the line")][dice.next(3)];
                (pdfcraft_engine::restyle_part(&now, chars.clone(), |r| (r.size, r.rise) = (z, rise)), name.to_string())
            }
            9 => {
                use pdfcraft_engine::TextDirection as D;
                let d = [D::Horizontal, D::Stacked, D::Rotated][dice.next(3)];
                history.push(format!("step {step}: direction {d:?}"));
                let next = AddedText { direction: d, ..now.clone() };
                s.apply(id, Edit::UpdateContent { page: 0, index: 0, content: AddedContent::Text(pdfcraft_engine::fitted_text(&next, 612.0)) })
                    .unwrap();
                check(&s, id, &history);
                continue;
            }
            6 | 7 => {
                // Typed where the part starts: a word, Thai or English.
                let typed = ["ทดสอบ", "abc", "ก่อน", " 42 "][dice.next(4)];
                let at = chars.start;
                let mut t: String = now.text.chars().take(at).collect();
                t.push_str(typed);
                t.extend(now.text.chars().skip(at));
                let runs = pdfcraft_engine::remap_runs(&now.text, &t, &now.runs);
                let next = AddedText { text: t, runs, ..now.clone() };
                history.push(format!("step {step}: type {typed:?} at {at}"));
                s.apply(id, Edit::UpdateContent { page: 0, index: 0, content: AddedContent::Text(pdfcraft_engine::fitted_text(&next, 612.0)) })
                    .unwrap();
                check(&s, id, &history);
                continue;
            }
            _ => {
                if now.text.chars().count() < 6 {
                    continue;
                }
                let t: String = now.text.chars().enumerate().filter(|(i, _)| !chars.contains(i)).map(|(_, c)| c).collect();
                let runs = pdfcraft_engine::remap_runs(&now.text, &t, &now.runs);
                let next = AddedText { text: t, runs, ..now.clone() };
                history.push(format!("step {step}: delete {chars:?}"));
                s.apply(id, Edit::UpdateContent { page: 0, index: 0, content: AddedContent::Text(pdfcraft_engine::fitted_text(&next, 612.0)) })
                    .unwrap();
                check(&s, id, &history);
                continue;
            }
        };
        history.push(format!("step {step}: {chars:?} {what}"));
        let next = AddedText { runs: new, ..now.clone() };
        s.apply(id, Edit::UpdateContent { page: 0, index: 0, content: AddedContent::Text(pdfcraft_engine::fitted_text(&next, 612.0)) }).unwrap();
        check(&s, id, &history);
    }
}

/// The box reads as asked, kept through a save, and as text of the page reads the same.
fn check(s: &Session, id: pdfcraft_engine::DocId, history: &[String]) {
    let t = the_box(s, id);
    let asked = asked(&t);
    if t.direction != pdfcraft_engine::TextDirection::Horizontal {
        return check_turned(s, id, &t, &asked, history);
    }
    let (got, width) = read(s.get(id).unwrap()).unwrap_or_else(|e| panic!("the box: {e}\n{}", history.join("\n")));
    let (want, read_as) = relative(&asked, &got);
    compare("the box", &want, &read_as, history);
    // Saved and opened again.
    let bytes = s.save_bytes(id).unwrap();
    let mut again = Session::new();
    let id2 = again.open("again.pdf", None, bytes, None).unwrap();
    let kept = the_box(&again, id2);
    if (kept.text.as_str(), &kept.runs) != (t.text.as_str(), &t.runs) {
        panic!("saved: {:?} {:?}, wanted {:?} {:?}\n{}", kept.text, kept.runs, t.text, t.runs, history.join("\n"));
    }
    // Made text of the page.
    again.apply(id2, Edit::ReleaseContent { page: 0, index: 0 }).unwrap();
    let (released, width2) = read(again.get(id2).unwrap()).unwrap_or_else(|e| panic!("as text: {e}\n{}", history.join("\n")));
    let (want2, read_as2) = relative(&asked, &released);
    compare("as text of the page", &want2, &read_as2, history);
    let (rows, rows2) = (got.len(), released.len());
    if rows2 != rows || (width2 - width).abs() > width * 0.03 + 1.0 {
        panic!("as text of the page: {rows2} rows {width2:.1} wide, the box {rows} rows {width:.1} wide\n{}", history.join("\n"));
    }
}

fn rounds() -> (u64, usize) {
    std::env::var("PDFCRAFT_BOX_SWEEP")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))))
        .unwrap_or((6, 12))
}

#[test]
fn text_boxes_styled_part_by_part_read_as_asked() {
    let (count, steps) = rounds();
    let texts = ["สวัสดีครับ Hello world", "Price 1,250 บาท (รวม VAT)\nบรรทัดที่สอง", "หนังสือมอบอำนาจ", "Dell Latitude 5440"];
    let only: Option<u64> = std::env::var("PDFCRAFT_BOX_SEED").ok().and_then(|v| v.parse().ok());
    for seed in (1..=count).filter(|s| only.is_none_or(|o| o == *s)) {
        sweep(seed, texts[(seed as usize) % texts.len()], steps);
    }
}

/// Every letter of the page's text, in reading order over all its paragraphs, without its height.
fn letters(doc: &pdfcraft_engine::Document) -> Vec<Look> {
    let lines = doc.text_lines(0);
    doc.text_blocks(0)
        .iter()
        .flat_map(|b| b.rows.concat())
        .filter_map(|i| lines.get(i))
        .flat_map(|l| {
            l.text
                .chars()
                .filter(|c| !c.is_whitespace())
                .map(|c| (c, l.bold, l.italic, (l.size * 10.0).round() as i64, l.color.map(|v| (v * 100.0).round() as i64), 0))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// [`check`] for a box of letters stacked or turned: each letter's look in reading order, in the
/// box, saved, and made text of the page.
fn check_turned(s: &Session, id: pdfcraft_engine::DocId, t: &AddedText, asked: &[Look], history: &[String]) {
    let want: Vec<Look> = asked.iter().map(|l| (l.0, l.1, l.2, l.3, l.4, 0)).collect();
    compare(&format!("the box, {:?}", t.direction), &want, &letters(s.get(id).unwrap()), history);
    let bytes = s.save_bytes(id).unwrap();
    let mut again = Session::new();
    let id2 = again.open("again.pdf", None, bytes, None).unwrap();
    let kept = the_box(&again, id2);
    if (kept.text.as_str(), &kept.runs, kept.direction) != (t.text.as_str(), &t.runs, t.direction) {
        panic!("saved: {:?} {:?} {:?}\n{}", kept.text, kept.runs, kept.direction, history.join("\n"));
    }
    again.apply(id2, Edit::ReleaseContent { page: 0, index: 0 }).unwrap();
    compare(&format!("as text of the page, {:?}", t.direction), &want, &letters(again.get(id2).unwrap()), history);
}
