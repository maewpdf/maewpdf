//! The "certified true copy" stamp of Thai paperwork (MaewPDF): สำเนาถูกต้อง, a signature or a
//! dotted line to sign on, the signer's name and position, the date, and what the copy may be
//! used for. It is made as a one-page PDF the size of the stamp, which is then placed like any
//! custom stamp ([`crate::Edit::AddCustomStamp`]) and stays vector.

use std::sync::Arc;

use pdfcraft_cos::{Dict, Object, Stream};
use pdfcraft_edit::{AddedText, Align, Content, Family, added::text_width};
use pdfcraft_sign::Graphic;

/// The words at the top of the stamp.
pub const HEADING: &str = "สำเนาถูกต้อง";

/// The file name of a stamp made here (its extension says it is a PDF page).
pub const FILE_NAME: &str = "certified-copy.pdf";

/// The longest text a line of the stamp keeps.
pub const MAX_LINE: usize = 80;

/// The space left at each side, and the least width of the stamp, in points.
const PAD: f64 = 8.0;
const MIN_WIDTH: f64 = 130.0;
/// The room the signature is drawn in.
const SIGNATURE: [f64; 2] = [110.0, 34.0];

/// What the stamp says. Empty lines are left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CertifiedCopy {
    /// What the copy may be used for: "สมัครงาน" reads "ใช้สำหรับ สมัครงาน เท่านั้น".
    pub purpose: String,
    /// Drawn above the name; without one a dotted line is left to sign on.
    pub signature: Option<Graphic>,
    pub name: String,
    pub position: String,
    /// Already written out ("30 ธันวาคม 2569").
    pub date: String,
    pub color: [f64; 3],
    /// A frame round the stamp.
    pub frame: bool,
}

/// A line of the stamp: its text, size and whether it is bold.
type Line = (String, f64, bool);

/// `text` on one line, at most [`MAX_LINE`] characters.
fn line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_LINE).collect()
}

impl CertifiedCopy {
    /// The stamp's lines above and below the signature: text, size and whether it is bold.
    fn lines(&self) -> (Vec<Line>, Vec<Line>) {
        let some = |t: &str, wrap: &dyn Fn(&str) -> String| Some(line(t)).filter(|t| !t.is_empty()).map(|t| wrap(&t));
        let mut above = vec![(HEADING.to_owned(), 20.0, true)];
        above.extend(some(&self.purpose, &|t| format!("ใช้สำหรับ {t} เท่านั้น")).map(|t| (t, 14.0, false)));
        let below = [some(&self.name, &|t| format!("({t})")), some(&self.position, &str::to_owned), some(&self.date, &|t| format!("วันที่ {t}"))];
        (above, below.into_iter().flatten().map(|t| (t, 14.0, false)).collect())
    }

    fn text(&self, text: &str, size: f64, bold: bool) -> AddedText {
        AddedText { text: text.to_owned(), family: Family::Sarabun, bold, size, color: self.color, align: Align::Center, ..Default::default() }
    }

    /// The stamp as a one-page PDF. Refused when this build has no Thai face to write it in, or a
    /// line has a character no face can draw.
    pub fn pdf(&self) -> Result<Arc<Vec<u8>>, String> {
        if !Family::bundled().contains(&Family::Sarabun) {
            return Err("this build has no Thai font to write the stamp in".into());
        }
        let (above, below) = self.lines();
        // Checked, and measured, as it will be drawn: one line each in a box wide enough.
        let mut width: f64 = MIN_WIDTH;
        for (text, size, bold) in above.iter().chain(&below) {
            let t = AddedText { rect: [0.0, 0.0, 10_000.0, *size], ..self.text(text, *size, *bold) };
            if let Some(c) = pdfcraft_edit::first_undrawable(&t) {
                return Err(format!("the PDF text fonts can't draw \"{}\" (U+{:04X}) in the stamp", c.escape_debug(), u32::from(c)));
            }
            width = width.max(text_width(&t) + 2.0 * PAD + 2.0);
        }
        let leading = |size: f64| size * 1.05;
        let tall = |lines: &[Line]| lines.iter().map(|(_, size, _)| leading(*size)).sum::<f64>();
        let height = 2.0 * PAD + tall(&above) + SIGNATURE[1] + tall(&below);
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let mut doc = pdfcraft_create::blank(width, height, 1).map_err(|e| err(&e))?;

        let mut top = height - PAD;
        let mut texts = Vec::new();
        let mut lay = |lines: &[Line], top: &mut f64| {
            for (text, size, bold) in lines {
                texts.push(AddedText { rect: [1.0, *top - size, width - 1.0, *top], ..self.text(text, *size, *bold) });
                *top -= leading(*size);
            }
        };
        lay(&above, &mut top);
        let bottom = top - SIGNATURE[1];
        let area = [(width - SIGNATURE[0]) / 2.0, bottom + 3.0, SIGNATURE[0], SIGNATURE[1] - 5.0];
        top = bottom;
        lay(&below, &mut top);

        let mut resources = Dict::new();
        let [r, g, b] = self.color.map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 });
        let mut content = match &self.signature {
            Some(graphic) => {
                let (ops, image) = graphic.draw_in(&mut doc, area, [r, g, b]).map_err(|e| err(&e))?;
                if let Some(image) = image {
                    let mut pictures = Dict::new();
                    pictures.set(b"Im1".to_vec(), Object::Ref(image));
                    resources.set(b"XObject".to_vec(), Object::Dict(pictures));
                }
                ops
            }
            // Round dots, a hand's width of them.
            None => format!(
                "q {r:.3} {g:.3} {b:.3} RG 0.9 w 1 J [0 2.6] 0 d {:.2} {:.2} m {:.2} {:.2} l S Q\n",
                area[0],
                area[1] + 3.0,
                area[0] + area[2],
                area[1] + 3.0
            ),
        };
        if self.frame {
            content.push_str(&format!("q {r:.3} {g:.3} {b:.3} RG 1.2 w 0.6 0.6 {:.2} {:.2} re S Q\n", width - 1.2, height - 1.2));
        }
        let page = pdfcraft_model::pages(&doc).first().map(|p| p.obj).ok_or("the stamp has no page")?;
        let stream = doc.add(Object::Stream(Stream::flate(Dict::new(), content.as_bytes())));
        doc.update_dict(page, |d| {
            d.set(b"Contents".to_vec(), Object::Ref(stream));
            d.set(b"Resources".to_vec(), Object::Dict(resources));
        })
        .map_err(|e| err(&e))?;
        for t in texts {
            pdfcraft_edit::add_content(&mut doc, 0, &Content::Text(t)).map_err(|e| err(&e))?;
        }
        pdfcraft_cos::write_full(&doc, &pdfcraft_cos::SaveOptions::default()).map(Arc::new).map_err(|e| err(&e))
    }

    /// The stamp as the picture of a custom stamp.
    pub fn file(&self) -> Result<crate::MarkFile, String> {
        Ok(crate::MarkFile { name: FILE_NAME.into(), bytes: self.pdf()?, page: 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp() -> CertifiedCopy {
        CertifiedCopy {
            name: "สมหญิง ใจดี".into(),
            position: "เจ้าหน้าที่".into(),
            date: "๓๐ ธันวาคม ๒๕๖๙".into(),
            color: [0.0, 0.2, 0.7],
            ..Default::default()
        }
    }

    /// The page's size and pixels at 144 dpi.
    fn drawn(c: &CertifiedCopy) -> (u32, u32, Vec<u8>) {
        let mut r = pdfcraft_render::PageRenderer::new(c.pdf().unwrap(), Default::default());
        let out = r.render(pdfcraft_render::RenderRequest { page: 0, scale: 2.0, ..Default::default() });
        assert!(out.error.is_none(), "{:?}", out.error);
        (out.width, out.height, out.rgba.to_vec())
    }

    /// Inked pixels in the rows from `from` to `to`, as shares of the height.
    fn ink(c: &CertifiedCopy, from: f64, to: f64) -> usize {
        let (w, h, px) = drawn(c);
        let row = |share: f64| (f64::from(h) * share) as usize * w as usize * 4;
        px[row(from)..row(to)].as_chunks::<4>().0.iter().filter(|p| p[3] > 128 && p[0] < 150).count()
    }

    #[test]
    fn the_stamp_draws_its_lines_and_grows_with_them() {
        if !Family::bundled().contains(&Family::Sarabun) {
            assert!(stamp().pdf().is_err(), "a build without the Thai face says so");
            return;
        }
        let (w, h, _) = drawn(&stamp());
        assert!(ink(&stamp(), 0.0, 0.3) > 100 && ink(&stamp(), 0.7, 1.0) > 100);
        let longer = CertifiedCopy {
            purpose: "ประกอบการสมัครงานกับบริษัทตัวอย่างที่มีชื่อยาวมาก".into(), ..stamp()
        };
        let (w2, h2, _) = drawn(&longer);
        assert!(w2 > w && h2 > h, "{w}x{h} then {w2}x{h2}");
        // Only the heading and a line to sign on.
        let bare = CertifiedCopy::default();
        assert!(drawn(&bare).1 < h);
        assert!(CertifiedCopy { name: "\u{10FFFF}".into(), ..stamp() }.pdf().is_err(), "a character nothing draws is refused");
    }

    #[test]
    fn a_signature_replaces_the_dotted_line_and_a_frame_goes_round() {
        if !Family::bundled().contains(&Family::Sarabun) {
            return;
        }
        let signed = |g: Graphic| CertifiedCopy { signature: Some(g), ..stamp() };
        let dots = ink(&stamp(), 0.35, 0.6);
        let strokes = Graphic::Strokes(vec![vec![[0.0, 0.0], [0.2, 0.3], [0.5, 0.0], [1.0, 0.3]]]);
        let image = Graphic::Image { width: 20, height: 8, rgba: Arc::new([0, 0, 0, 255].repeat(160)) };
        assert_ne!(ink(&signed(strokes), 0.35, 0.6), dots);
        assert!(ink(&signed(image), 0.35, 0.6) > dots * 4);
        assert!(ink(&CertifiedCopy { frame: true, ..stamp() }, 0.0, 0.02) > 100);
        assert!(signed(Graphic::Strokes(vec![vec![[f64::NAN, 0.0], [1.0, 1.0]]])).pdf().is_err(), "a damaged signature is an error");
    }
}
