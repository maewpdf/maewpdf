use super::super::interp::{TextState, fake_style, set_fill, synthetic_style};
use super::grouping::{across, is_centred, row_rect};
use super::{
    BlockStyle, CraftFont, Dict, Document, EditError, HashMap, LineEdit, MAX_TYPE3_GLYPHS, Matrix, Metrics, Object, Op, PdfString, Pieces,
    RangeStyle, TextBlock, TextLine, Type3Glyph, coincident_ops, content_streams, fallback_face, japanese_glyph_from, needs_type3, no_fallback_font,
    no_glyph_for, page_dict, reveal_ops, rewritten_contents, row_break, source_encodes, source_family, source_program, source_show, source_space,
    source_width, strip_subset_tag, type3_faces, type3_font, type3_glyph, write_type3_glyphs,
};
use crate::text::fallback::{is_thai, joins_previous};

// The draft is capped at 4 MiB; also bound the outline data prepared across all fallback faces.
// A glyph budget worth 64 full batches (15,360 glyphs with the production batch size).
// Lowering the internal batch size for tests lowers the budget by the same ratio.
const MAX_STYLED_FALLBACK_BATCHES: usize = 64;

struct FallbackGroup {
    face: &'static CraftFont,
    seen: std::collections::HashSet<char>,
    glyphs: Vec<Type3Glyph>,
    positions: Vec<usize>,
}

struct FallbackBuilder {
    groups: Vec<FallbackGroup>,
    names: std::collections::BTreeMap<(String, bool, char), usize>,
    glyphs: usize,
    per_font: usize,
    budget: usize,
}

/// Bold and italic a styled part is drawn with by hand (Thai edition).
#[derive(Clone, Copy, Debug)]
enum Fake {
    /// In a family: what its face lacks of what was asked ([`fake_style`]).
    Drawn((bool, bool)),
    /// In a font of the file: the bold and italic asked, less what that font is.
    Lacking(bool, bool),
}

impl Fake {
    /// What is drawn by hand on text in the font `metrics` describes. Bold or italic asked of a
    /// font of the file that isn't is drawn on it, as Word does, not in a standard family in its
    /// place; nothing when its metrics are unknown.
    fn drawn(self, metrics: Option<&Metrics>) -> (bool, bool) {
        match self {
            Fake::Drawn(fake) => fake,
            Fake::Lacking(bold, italic) => metrics.map_or((false, false), |m| (bold && !m.bold, italic && !m.italic)),
        }
    }
}

/// The face of `source`'s family in its style that this computer or the edition has, when it has
/// `text` (Thai edition).
fn family_face_with(source: &TextLine, text: &str) -> Option<(crate::added::Family, bool, bool)> {
    let family = crate::added::Family::like_font(&source.base_font)?;
    // Through the face as loaded: an installed face may be one of a collection's.
    let face = family.craft(source.bold, source.italic)?;
    text.chars().all(|c| pdfcraft_fonts::script_face_has(face, c)).then_some((family, source.bold, source.italic))
}

/// Whether page font `resource` carries its glyphs (Thai edition): an embedded program, or a
/// Type 3 font's own drawings. A font that only names its face is drawn by each viewer in a face
/// of its own.
fn draws_own_glyphs(doc: &Document, fonts: &Dict, resource: &str) -> bool {
    let Some(font) = fonts.get(resource.as_bytes()).and_then(|f| doc.dict(f)) else { return false };
    if font.get(b"Subtype").and_then(Object::as_name) == Some(b"Type3".as_slice()) {
        return true;
    }
    let descendant = font.get(b"DescendantFonts").and_then(|o| doc.resolve(o).as_array().and_then(|a| a.first().cloned())).and_then(|d| doc.dict(&d));
    descendant
        .as_ref()
        .unwrap_or(&font)
        .get(b"FontDescriptor")
        .and_then(|d| doc.dict(d))
        .is_some_and(|d| [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"].iter().any(|key| d.get(key).is_some()))
}

struct FontResolver<'a> {
    doc: &'a mut Document,
    fonts: &'a mut Dict,
    metrics: &'a mut std::collections::BTreeMap<String, Metrics>,
    full_faces: HashMap<String, String>,
    programs: HashMap<String, Option<std::sync::Arc<Vec<u8>>>>,
}

impl FontResolver<'_> {
    fn encodable_font(&mut self, source: &TextLine, text: &str, requested: Option<&str>) -> Result<Option<String>, EditError> {
        if let Some(resource) = requested {
            if !self.metrics.get(resource).is_some_and(|metrics| source_encodes(metrics, text)) {
                return Err(EditError::Invalid(format!(
                    "the selected font resource {resource} cannot show U+{:04X}",
                    text.chars().next().map_or(0, u32::from)
                )));
            }
            return Ok(Some(resource.to_owned()));
        }
        if self.metrics.get(&source.font).is_some_and(|metrics| source_encodes(metrics, text)) {
            return Ok(Some(source.font.clone()));
        }
        // Another font of the family on the page, of the source's weight and slant (Thai edition):
        // a regular subset drew letters of a bold part regular. One that only names the face
        // (nothing embedded) is no match for an embedded source: it "encodes" any letter, and each
        // viewer draws it in a face of its own, a digit typed after Angsana came out in a sans.
        let embedded = draws_own_glyphs(self.doc, self.fonts, &source.font);
        if let Some((name, _)) = self.metrics.iter().find(|(name, metrics)| {
            pdfcraft_fonts::embedding::face_key(&metrics.base_font) == pdfcraft_fonts::embedding::face_key(&source.base_font)
                && metrics.bold == source.bold
                && metrics.italic == source.italic
                && source_encodes(metrics, text)
                && (!embedded || draws_own_glyphs(self.doc, self.fonts, name))
        }) {
            return Ok(Some(name.clone()));
        }
        if let Some(face) = pdfcraft_fonts::embedding::matching_faces_styled(&source.base_font, source.bold, source.italic)
            .into_iter()
            .find(|face| pdfcraft_fonts::embedding::covers(face.bytes, text))
        {
            return self.embed_face(face.name(), face.bytes, face.family, "the full source font could not be loaded").map(Some);
        }
        let Some(bytes) = self
            .programs
            .entry(source.font.clone())
            .or_insert_with(|| source_program(self.doc, self.fonts, &source.font).map(std::sync::Arc::new))
            .clone()
            .filter(|bytes| pdfcraft_fonts::embedding::covers(bytes, text))
        else {
            return Ok(None);
        };
        let key = format!("source {}", source.font);
        if let Some(name) = self.full_faces.get(&key) {
            return Ok(Some(name.clone()));
        }
        // Without names of its own, the source's without its subset tag (Thai edition): glued
        // into one name ("BCDHEETHSarabunPSK") it no longer read as its family.
        let family = pdfcraft_fonts::embedding::names(&bytes).map_or_else(|_| strip_subset_tag(&source.base_font).to_owned(), |(family, _)| family);
        self.embed_face(key, &bytes, &family, "the source font could not be loaded").map(Some)
    }

    fn embed_face(&mut self, key: String, bytes: &[u8], family: &str, missing_message: &str) -> Result<String, EditError> {
        if let Some(name) = self.full_faces.get(&key) {
            return Ok(name.clone());
        }
        let name = pdfcraft_fonts::embedding::embed(self.doc, self.fonts, bytes, family).map_err(EditError::Invalid)?;
        let font =
            self.fonts.get(name.as_bytes()).and_then(|resource| self.doc.dict(resource)).ok_or_else(|| EditError::Invalid(missing_message.into()))?;
        self.metrics.insert(name.clone(), Metrics::from_dict(self.doc, &font));
        self.full_faces.insert(key, name.clone());
        Ok(name)
    }

    fn substitute_font(&mut self, source: &TextLine) -> String {
        let family = source_family(&source.base_font);
        let base = family.base_font(source.bold, source.italic);
        let name = format!("PCEd{}", base.replace('-', ""));
        let mut font = Dict::new();
        font.set(b"Type".to_vec(), Object::name("Font"));
        font.set(b"Subtype".to_vec(), Object::name("Type1"));
        font.set(b"BaseFont".to_vec(), Object::name(base));
        font.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
        self.metrics.entry(name.clone()).or_insert_with(|| Metrics::from_dict(self.doc, &font));
        self.fonts.set(name.clone().into_bytes(), Object::Dict(font));
        name
    }
}

struct PreparedCharacters {
    values: Vec<StyledChar>,
    substituted: Option<String>,
}

struct CharacterPreparation<'a> {
    doc: &'a mut Document,
    first: &'a TextLine,
    lines: &'a [TextLine],
    draft: &'a str,
    spans: Vec<(std::ops::Range<usize>, usize)>,
    style: &'a BlockStyle,
    overrides: &'a HashMap<usize, &'a RangeStyle>,
    own_faces: &'a HashMap<usize, (crate::added::Family, bool, bool)>,
    fonts: &'a mut Dict,
    metrics: &'a mut std::collections::BTreeMap<String, Metrics>,
    max_glyphs: usize,
}

impl CharacterPreparation<'_> {
    fn prepare(self) -> Result<PreparedCharacters, EditError> {
        let Self { doc, first, lines, draft, spans, style, overrides, own_faces, fonts, metrics, max_glyphs } = self;
        // The fonts drawn from a chosen craft-fonts or installed family's face, by face and
        // character (Thai edition).
        let mut own_names: HashMap<(String, char), String> = HashMap::new();
        let mut chars = Vec::new();
        // Every family that stands in, not only the last (Thai edition): Find & Replace accepts
        // the paragraph's own family drawn from its complete face, and no other.
        let mut substituted: Vec<String> = Vec::new();
        let mut fallback = FallbackBuilder::new(max_glyphs);
        let mut resolver = FontResolver { doc, fonts, metrics, full_faces: HashMap::new(), programs: HashMap::new() };
        for (range, index) in spans {
            let source = lines.get(index).unwrap_or(first);
            let start = range.start;
            for (offset, ch) in draft.get(range).unwrap_or_default().char_indices() {
                // A row break moves to the next row instead of asking a font for a glyph (#6295).
                // The CR of a CRLF stays a `\r` the rows skip, so the pair is one break; every
                // other break is written as `\n`. Either way it keeps its place among the draft's
                // characters, which rows are counted in.
                if row_break(ch) {
                    let crlf = ch == '\r'
                        && start.checked_add(offset).and_then(|at| draft.get(at.saturating_add(1)..)).is_some_and(|rest| rest.starts_with('\n'));
                    chars.push((if crlf { '\r' } else { '\n' }, index, source.font.clone()));
                    continue;
                }
                let text = ch.to_string();
                let requested = overrides.get(&index).and_then(|range| range.resource.as_deref()).or(style.resource.as_deref());
                // A run set in a craft-fonts or installed family is drawn from that face (Thai edition).
                let own = if requested.is_none() { own_faces.get(&index).copied() } else { None };
                // What the file has for it, when no such face was asked for.
                let encodable = if own.is_none() { resolver.encodable_font(source, &text, requested)? } else { None };
                // A letter no font of the file has (a digit typed after a Thai subset): drawn from
                // the paragraph's family as this computer or the edition has it (Thai edition), as
                // it is once the part is restyled again, not in a standard face it doesn't look like.
                let own =
                    own.or_else(|| (requested.is_none() && encodable.is_none() && !is_thai(ch)).then(|| family_face_with(source, &text)).flatten());
                let name = if own.is_some() && pdfcraft_fonts::source_shaping::required(&text) {
                    // Thai and other shaped scripts: shaped as a run in the family's complete face.
                    source.font.clone()
                } else if let Some((family, bold, italic)) = own {
                    let key = (format!("own:{}", family.base_font(bold, italic)), ch);
                    if let Some(name) = own_names.get(&key) {
                        chars.push((ch, index, name.clone()));
                        continue;
                    }
                    if own_names.len() >= MAX_TYPE3_GLYPHS {
                        return Err(EditError::Invalid("the replacement has too many fallback glyphs".into()));
                    }
                    let drawn = type3_font(resolver.doc, resolver.fonts, &text, family, bold, italic, "", MAX_TYPE3_GLYPHS)?;
                    let name = drawn
                        .names
                        .first()
                        .cloned()
                        .ok_or_else(|| EditError::Invalid(format!("the {} font can't show \"{text}\"", family.label())))?;
                    let dict = resolver
                        .fonts
                        .get(name.as_bytes())
                        .and_then(|f| resolver.doc.resolve(f).as_dict().cloned())
                        .ok_or_else(|| EditError::Invalid("the chosen font could not be loaded".into()))?;
                    resolver.metrics.insert(name.clone(), Metrics::from_dict(resolver.doc, &dict));
                    own_names.insert(key, name.clone());
                    name
                } else if let Some(name) = encodable {
                    name
                } else if requested.is_none() && is_thai(ch) {
                    // Thai the source font can't encode one letter at a time (a subset written
                    // by glyph): shaped as a run in the source, or a complete Thai face like it,
                    // rather than letter by letter in a fallback face that has no Thai (Thai edition).
                    source.font.clone()
                } else if needs_type3(&text) {
                    fallback.prepare(source, ch, &text, chars.len())?
                } else {
                    let name = resolver.substitute_font(source);
                    let family = source_family(&source.base_font).base_font(source.bold, source.italic).to_owned();
                    if !substituted.contains(&family) {
                        substituted.push(family);
                    }
                    name
                };
                chars.push((ch, index, name));
            }
        }
        drop(resolver);
        for group in fallback.groups {
            let written = write_type3_glyphs(doc, fonts, group.face, false, group.glyphs, fallback.per_font);
            for name in &written.names {
                let font = fonts
                    .get(name.as_bytes())
                    .and_then(|resource| doc.dict(resource))
                    .ok_or_else(|| EditError::Invalid("the fallback font could not be loaded".into()))?;
                metrics.insert(name.clone(), Metrics::from_dict(doc, &font));
            }
            for position in group.positions {
                let item = chars.get_mut(position).ok_or_else(|| EditError::Invalid("the fallback character is missing".into()))?;
                let (font, _) = written.codes.get(&item.0).ok_or_else(|| EditError::Invalid("the fallback glyph is missing".into()))?;
                item.2 = written.names.get(*font).cloned().ok_or_else(|| EditError::Invalid("the fallback font is missing".into()))?;
            }
            let family = written.family.to_owned();
            if !substituted.contains(&family) {
                substituted.push(family);
            }
        }
        let substituted = (!substituted.is_empty()).then(|| substituted.join(" + "));
        Ok(PreparedCharacters { values: chars, substituted })
    }
}

impl FallbackBuilder {
    fn new(max_glyphs: usize) -> Self {
        let per_font = max_glyphs.clamp(1, MAX_TYPE3_GLYPHS);
        Self {
            groups: Vec::new(),
            names: std::collections::BTreeMap::new(),
            glyphs: 0,
            per_font,
            budget: per_font.saturating_mul(MAX_STYLED_FALLBACK_BATCHES),
        }
    }

    fn prepare(&mut self, source: &TextLine, ch: char, text: &str, position: usize) -> Result<String, EditError> {
        let key = (source.base_font.clone(), source.bold, ch);
        let group_index = if let Some(index) = self.names.get(&key) {
            *index
        } else {
            let (faces, _) = type3_faces(text, source_family(&source.base_font), source.bold)?;
            let face = fallback_face(&faces, &[ch], |face, ch| japanese_glyph_from(face, ch).is_ok()).ok_or_else(|| no_fallback_font(text))?;
            let index = self.groups.iter().position(|group| std::ptr::eq(group.face, face)).unwrap_or_else(|| {
                let index = self.groups.len();
                self.groups.push(FallbackGroup { face, seen: Default::default(), glyphs: Vec::new(), positions: Vec::new() });
                index
            });
            self.names.insert(key, index);
            index
        };
        let group = self.groups.get_mut(group_index).ok_or_else(|| EditError::Invalid("the fallback face is missing".into()))?;
        if group.seen.insert(ch) {
            if self.glyphs >= self.budget {
                return Err(EditError::Invalid(format!(
                    "the replacement needs more than {} fallback glyphs; edit a smaller paragraph or load a complete font",
                    self.budget
                )));
            }
            let (path, width) = type3_glyph(group.face, ch)?.ok_or_else(|| no_glyph_for(group.face, ch))?;
            let code = u8::try_from((group.glyphs.len() % self.per_font).saturating_add(1))
                .map_err(|_| EditError::Invalid("replacement text has too many unique characters".into()))?;
            group.glyphs.push(Type3Glyph { code, ch, path, width });
            self.glyphs = self.glyphs.saturating_add(1);
        }
        group.positions.push(position);
        Ok(String::new())
    }
}

struct StyledLines<'a> {
    lines: Vec<TextLine>,
    spans: Vec<(std::ops::Range<usize>, usize)>,
    underlines: HashMap<usize, bool>,
    overrides: HashMap<usize, &'a RangeStyle>,
    /// Styled lines set in a craft-fonts or installed family (Thai edition).
    own_faces: HashMap<usize, (crate::added::Family, bool, bool)>,
    /// Styled lines given a family or a bold or italic (Thai edition): what is drawn by hand
    /// ([`synthetic_style`]).
    fakes: HashMap<usize, Fake>,
}

type StyledChar = (char, usize, String);

/// End of a contiguous run sharing both its style and font resource.
fn styled_run_end(items: &[StyledChar], start: usize) -> usize {
    let Some(first) = items.get(start) else { return start };
    let mut end = start + 1;
    while items.get(end).is_some_and(|next| next.1 == first.1 && next.2 == first.2) {
        end += 1;
    }
    end
}

/// With no alignment asked for, whether the paragraph was set justified (Thai edition): its rows
/// drawn word by word with wide gaps, as a word processor justifies ([`crate::text::source_justified`]).
fn set_justified(
    doc: &Document,
    fonts: &Dict,
    metrics: &std::collections::BTreeMap<String, Metrics>,
    block: &TextBlock,
    lines: &[TextLine],
    first: &TextLine,
    style: &BlockStyle,
) -> bool {
    if style.align.is_some() || style.aligns.iter().any(Option::is_some) {
        return false;
    }
    let em = first.origin.state.font.as_ref().map_or(first.size, |(_, size)| *size) * first.origin.k;
    let space = metrics.get(&first.font).map_or(0.0, |m| source_space(doc, fonts, m));
    crate::text::source_justified(block, lines, em, space)
}

/// A row's alignment: its own or the paragraph's, else justified as it was set, else centred as
/// it was, else left.
fn row_align(asked: Option<crate::added::Align>, justified: bool, centered: bool) -> crate::added::Align {
    asked.or(justified.then_some(crate::added::Align::Justify)).unwrap_or(if centered {
        crate::added::Align::Center
    } else {
        crate::added::Align::Left
    })
}

/// The gaps a justified row is stretched at (Thai edition): where they go ([`interior_gaps`]) and
/// how wide each is, in user space. None when the row isn't stretched.
struct Gaps {
    at: Vec<usize>,
    width: f64,
}

impl Gaps {
    /// `free`: how far the row's words fall short of its width.
    fn of(justified: bool, row: &[StyledChar], free: f64) -> Self {
        let at = if justified { interior_gaps(row) } else { Vec::new() };
        let width = if at.is_empty() { 0.0 } else { Some(free / at.len() as f64).filter(|g| g.is_finite() && *g > 0.0).unwrap_or(0.0) };
        if width > 0.0 { Gaps { at, width } } else { Gaps { at: Vec::new(), width: 0.0 } }
    }

    /// How many gaps go before and after a glyph drawing the characters `chars` of a run starting
    /// at `start`: before its space, except that a run that starts with its gap's space takes the
    /// gap after it, so it still touches the run before it.
    fn around(&self, chars: std::ops::Range<usize>, start: usize) -> (f64, f64) {
        let first = chars.start == start;
        let before = chars.into_iter().any(|c| c != start && self.at.contains(&c));
        let after = first && self.at.contains(&start);
        (f64::from(u8::from(before)), f64::from(u8::from(after)))
    }

    /// A run's text shown in pieces with `show`, each gap a move in it; and the width the moves
    /// add. `unit`: the run's size times its horizontal scale and the text-to-user scale.
    fn show(
        &self,
        text: &str,
        start: usize,
        unit: f64,
        mut show: impl FnMut(&str) -> Result<Vec<Op>, EditError>,
    ) -> Result<(Vec<Op>, f64), EditError> {
        let moved = -1000.0 * self.width / unit;
        if self.at.is_empty() || !moved.is_finite() {
            return Ok((show(text)?, 0.0));
        }
        let mut ops = Vec::new();
        let mut added = 0.0;
        let mut piece = String::new();
        let mut gap = |ops: &mut Vec<Op>, piece: &mut String| -> Result<(), EditError> {
            if !piece.is_empty() {
                ops.extend(show(piece)?);
                piece.clear();
            }
            // In the show before it, as its last adjustment (Thai edition): drawn the same, but
            // read as part of that show's box. On its own, a gap shows no glyph and belongs to no
            // box, and a row spread wide (a Thai row has few spaces to spread across, and a part
            // set in a wider font left one gap past one and a half times the size) came apart
            // there into paragraphs, which a font set on them then drew on top of each other.
            let gap = pdfcraft_content::num(moved);
            match ops.iter_mut().rev().find(|op| op.is("Tj") || op.is("TJ")) {
                Some(op) if op.is("TJ") && matches!(op.operands.first(), Some(Object::Array(_))) => {
                    if let Some(Object::Array(items)) = op.operands.first_mut() {
                        items.push(gap);
                    }
                }
                Some(op) if op.is("Tj") && matches!(op.operands.first(), Some(Object::String(_))) => {
                    let shown = op.operands.first().cloned().unwrap_or(Object::Null);
                    *op = Op::new("TJ", vec![Object::Array(vec![shown, gap])]);
                }
                _ => ops.push(Op::new("TJ", vec![Object::Array(vec![gap])])),
            }
            added += self.width;
            Ok(())
        };
        for (j, ch) in text.chars().enumerate() {
            let here = self.at.contains(&(start + j));
            if here && j > 0 {
                gap(&mut ops, &mut piece)?;
            }
            piece.push(ch);
            if here && j == 0 {
                gap(&mut ops, &mut piece)?;
            }
        }
        if !piece.is_empty() {
            ops.extend(show(&piece)?);
        }
        Ok((ops, added))
    }

    /// The run's character widths with each gap added to its space.
    fn widen(&self, mut widths: Vec<f64>, start: usize) -> Vec<f64> {
        for (j, width) in widths.iter_mut().enumerate() {
            if self.at.contains(&(start + j)) {
                *width += self.width;
            }
        }
        widths
    }
}

/// Where a justified row's gaps go (Thai edition): before each space between its first and last
/// words, as indices into the row. A run of spaces is stretched at its last one only, like one
/// gap. Leading spaces (an indent) and trailing ones are left as they are. Each gap is a move
/// inside its run's text object, before the space is drawn, so the runs of a row still touch
/// and read back as one row.
fn interior_gaps(row: &[StyledChar]) -> Vec<usize> {
    let Some(first) = row.iter().position(|c| c.0 != ' ') else { return Vec::new() };
    let Some(last) = row.iter().rposition(|c| c.0 != ' ') else { return Vec::new() };
    (first..last).filter(|i| row.get(*i).is_some_and(|c| c.0 == ' ') && row.get(i + 1).is_some_and(|c| c.0 != ' ')).collect()
}

type StyledRows = Vec<Vec<StyledChar>>;
type RowRanges = Vec<std::ops::Range<usize>>;
type ShapedRunCache = HashMap<(usize, usize), (Vec<u8>, pdfcraft_fonts::source_shaping::ShapedRun, String)>;

struct ShapedRows {
    runs: ShapedRunCache,
    advances: HashMap<(usize, usize), f64>,
    char_advances: HashMap<(usize, usize), Vec<f64>>,
}

fn prepare_shaped_rows(
    doc: &Document,
    fonts: &Dict,
    rows: &[Vec<StyledChar>],
    kept: &[bool],
    advance: impl Fn(&StyledChar) -> f64,
) -> Result<ShapedRows, EditError> {
    let mut runs = HashMap::new();
    let mut advances = HashMap::new();
    let mut char_advances = HashMap::new();
    for (row_index, row) in rows.iter().enumerate().filter(|(index, _)| !kept.get(*index).copied().unwrap_or(false)) {
        let mut at = 0;
        while let Some(item) = row.get(at) {
            let end = styled_run_end(row, at);
            let segment = row.get(at..end).unwrap_or_default();
            let widths: Vec<f64> = segment.iter().map(&advance).collect();
            advances.insert((row_index, at), widths.iter().copied().sum());
            char_advances.insert((row_index, at), widths);
            let text: String = segment.iter().map(|character| character.0).collect();
            if let Some((bytes, shaped, family)) = shape_source(doc, fonts, &item.2, &text)? {
                runs.insert((row_index, at), (bytes, shaped, family));
            }
            at = end;
        }
    }
    Ok(ShapedRows { runs, advances, char_advances })
}

fn embed_shaped_resources(doc: &mut Document, fonts: &mut Dict, runs: &ShapedRunCache) -> Result<HashMap<(usize, usize), String>, EditError> {
    let mut resources = HashMap::new();
    for (key, (bytes, shaped, family)) in runs {
        let mappings: Vec<_> = shaped.glyphs.iter().map(|glyph| (glyph.text.clone(), glyph.id)).collect();
        let resource = pdfcraft_fonts::embedding::embed_mapping(doc, fonts, bytes, family, &mappings).map_err(EditError::Invalid)?;
        resources.insert(*key, resource);
    }
    Ok(resources)
}

fn validate_contextual_rows(rows: &[Vec<StyledChar>], kept: &[bool]) -> Result<(), EditError> {
    for (row, _) in rows.iter().zip(kept).filter(|(_, retained)| !**retained) {
        let text: String = row.iter().map(|character| character.0).collect();
        // Thai shapes within each style run: no letter joins across a run boundary, so a row may
        // change style or font between Thai clusters (not inside one, before a vowel or tone mark)
        // (Thai edition).
        let thai_runs = text.chars().all(|c| is_thai(c) || !pdfcraft_fonts::source_shaping::required(&c.to_string()))
            && row.windows(2).all(|w| (w[0].1 == w[1].1 && w[0].2 == w[1].2) || !joins_previous(w[1].0));
        if pdfcraft_fonts::source_shaping::required(&text)
            && !thai_runs
            && row.first().is_some_and(|first| row.iter().any(|character| character.1 != first.1 || character.2 != first.2))
        {
            return Err(EditError::Invalid(
                "contextual/bidi text across font or style boundaries needs a uniform full-face row; mixed contextual runs are not yet supported"
                    .into(),
            ));
        }
    }
    Ok(())
}

/// Each word of an OCR phrase redrawn at the phrase's size keeps the width the scan shows it at:
/// its calibration grows by its own size over the phrase's.
fn fit_to_phrase(calibration: &mut HashMap<usize, f64>, lines: &[TextLine], phrase: Option<f64>) {
    let Some(phrase) = phrase else { return };
    for (index, factor) in calibration.iter_mut() {
        let own = lines.get(*index).and_then(|source| Some(source.origin.state.font.as_ref()?.1 * source.origin.k));
        if let Some(own) = own.filter(|own| own.is_finite() && *own > 0.0) {
            let fitted = *factor * own / phrase;
            if fitted.is_finite() {
                *factor = fitted;
            }
        }
    }
}

/// The character spacing each source run is drawn with in the end (Thai edition), where it
/// differs from its `Tc`: Word writes some Thai runs with a negative `Tc` that a `TJ` adjustment
/// after every glyph cancels again, so the run is as wide as its glyphs. A run shaped in another
/// face loses those adjustments, and with the bare `Tc` its letters ran into each other. The
/// spacing comes from the run's width: what it has over its glyphs, a glyph at a time, and never
/// past the `Tc` written.
fn drawn_char_spacing(
    doc: &Document,
    fonts: &Dict,
    lines: &[TextLine],
    metrics: &std::collections::BTreeMap<String, Metrics>,
    space_of: impl Fn(&str, &Metrics) -> f64,
    wanted: impl Fn(usize) -> bool,
) -> HashMap<usize, f64> {
    let mut drawn = HashMap::new();
    for (index, source) in lines.iter().enumerate().filter(|(i, _)| wanted(*i)) {
        let written = source.origin.state.char_spacing;
        let glyphs = source.text.chars().count() as f64;
        if written.abs() < 1e-6 || glyphs < 1.0 {
            continue;
        }
        // The source's font, though none of the new text is written in it.
        let read;
        let m = match metrics.get(&source.font) {
            Some(m) => m,
            None => {
                let Some(font) = fonts.get(source.font.as_bytes()).and_then(|f| doc.dict(f)) else { continue };
                read = Metrics::from_dict(doc, &font);
                &read
            }
        };
        let to_user = source.origin.state.scale * across(source);
        let bare = source_width(
            m,
            &source.text,
            source.origin.state.font.as_ref().map_or(1.0, |(_, size)| *size),
            space_of(&source.font, m),
            0.0,
            source.origin.state.word_spacing,
        ) * to_user;
        let width = source.rect[2] - source.rect[0];
        // A slanted run's box is wider than its letters by its lean (Thai edition): read as
        // spacing, it spread the letters at every edit.
        let leaning = super::super::interp::slant_of(&Matrix(source.origin.tm).then(&Matrix(source.origin.ctm)).0).abs() > 1e-3;
        if leaning || !(bare > 0.0 && to_user > 0.0 && width.is_finite()) {
            continue;
        }
        let spacing = (width - bare) / to_user / glyphs;
        if spacing.is_finite() {
            drawn.insert(index, if written < 0.0 { spacing.clamp(written, 0.0) } else { spacing.clamp(0.0, written) });
        }
    }
    drawn
}

fn calibration_factors(
    lines: &[TextLine],
    metrics: &std::collections::BTreeMap<String, Metrics>,
    style: &BlockStyle,
    overrides: &HashMap<usize, &RangeStyle>,
    space_of: impl Fn(&str, &Metrics) -> f64,
    wanted: impl Fn(usize) -> bool,
) -> HashMap<usize, f64> {
    let mut calibration = HashMap::new();
    for (index, source) in lines.iter().enumerate().filter(|(i, _)| wanted(*i)) {
        if let Some(metrics) = metrics.get(&source.font) {
            let nominal = source_width(
                metrics,
                &source.text,
                source.origin.state.font.as_ref().map_or(1.0, |(_, size)| *size),
                space_of(&source.font, metrics),
                source.origin.state.char_spacing,
                source.origin.state.word_spacing,
            ) * source.origin.state.scale
                * across(source);
            // Spacing or a width asked for is not the run as drawn (Thai edition): measured with
            // it, its old box read narrow, and the letters were squeezed back into it (`Tz`), the
            // spacing asked for taken away again.
            let changed_face = style.resource.is_some()
                || style.family.is_some()
                || overrides
                    .get(&index)
                    .is_some_and(|range| range.family.is_some() || range.resource.is_some() || range.char_spacing.is_some() || range.scale.is_some());
            // Thai edition: a ratio past the bounds means the measure is wrong, not the line (the
            // widths of a font PdfCraft embedded may not be read back): such a line keeps its own
            // widths rather than being stretched to the bound.
            let ratio = (source.rect[2] - source.rect[0]) / nominal;
            // A run that is mostly spaces (" , " left by an edit of the words around it) is
            // measured mostly at the spaces' widths, which a subset rarely gives right: stretched
            // to its drawn width, it was drawn wider still, and every edit of the paragraph widened
            // it again by the same ratio (×1.5 each time). Such a run keeps its own widths (Thai
            // edition).
            let chars = source.text.chars().count();
            let guessed_spaces = metrics.encode(" ").is_none() && source.text.contains(' ')
                || source.text.chars().filter(|c| *c == ' ').count().saturating_mul(2) >= chars;
            // A word the font can't encode is measured as nothing (Thai edition): Thai drawn shaped
            // in a face PdfCraft embedded reads back only through its glyphs, so "บริษัท ...
            // Samitivej Public" was measured at its English alone, about 1.4 times narrower than
            // drawn, and every letter was stretched to that (`Tz` 140) when a part was recoloured.
            let unmeasured = metrics.encode(&source.text).is_none() && source.text.split(' ').any(|w| !w.is_empty() && metrics.encode(w).is_none());
            // A slanted run's box is wider than its letters by its lean (Thai edition: a letter
            // made italic by hand was stretched to it, wider at every edit of the paragraph).
            let leaning = super::super::interp::slant_of(&Matrix(source.origin.tm).then(&Matrix(source.origin.ctm)).0).abs() > 1e-3;
            // Within a thousandth it is the positions' rounding, not the font's widths (Thai
            // edition): kept, the letters were written at 99.9996% and drifted at each edit.
            let factor = if nominal > 0.0
                && !changed_face
                && !guessed_spaces
                && !unmeasured
                && !leaning
                && (0.5..=2.0).contains(&ratio)
                && (ratio - 1.0).abs() > 1e-3
            {
                ratio
            } else {
                1.0
            };
            calibration.insert(index, factor);
        }
    }
    calibration
}

fn validated_ranges<'a>(draft: &str, style: &'a BlockStyle) -> Result<Vec<&'a RangeStyle>, EditError> {
    let mut ranges: Vec<_> = style.ranges.iter().collect();
    ranges.sort_by_key(|range| range.range.start);
    let invalid_range = ranges.iter().any(|range| {
        range.range.start >= range.range.end
            || draft.get(range.range.clone()).is_none()
            || [range.size, range.char_spacing, range.scale].iter().flatten().any(|value| !value.is_finite())
            || range.size.is_some_and(|value| value <= 0.0 || value > 14_400.0)
            || range.color.is_some_and(|color| color.iter().any(|value| !value.is_finite() || !(0.0..=1.0).contains(value)))
    });
    if ranges.len() > 1024 || invalid_range || ranges.windows(2).any(|pair| pair[0].range.end > pair[1].range.start) {
        return Err(EditError::Invalid("text style ranges must be disjoint UTF-8 boundaries with finite formatting (at most 1024 ranges)".into()));
    }
    Ok(ranges)
}

fn replacement_text<'a>(block: &'a TextBlock, lines: &[TextLine], text: Option<&'a str>) -> Result<&'a str, EditError> {
    let draft = match text {
        Some(text) if text != block.text => text,
        // Its wraps rejoined to lay it out again (Thai edition, `rejoined_wraps`): read as the
        // text unchanged, the rows came back from the editor's text as line breaks typed in.
        Some(text) if super::rejoined_wraps(block, lines).is_some_and(|(joined, _)| joined == text) => text,
        _ => &block.editor_text,
    };
    if draft.len() > 4_000_000 {
        return Err(EditError::Invalid("the replacement text is too large".into()));
    }
    Ok(draft)
}

fn has_no_effective_style_change(block: &TextBlock, draft: &str, style: &BlockStyle) -> bool {
    draft == block.editor_text && *style == BlockStyle::default()
}

fn page_font_metrics(
    doc: &Document,
    resource_dict: &Dict,
    block: &TextBlock,
    lines: &[TextLine],
    source_count: usize,
) -> (Dict, std::collections::BTreeMap<String, Metrics>) {
    let mut fonts = resource_dict.get(b"Font").and_then(|resource| doc.resolve(resource).as_dict().cloned()).unwrap_or_default();
    // A run in a craft-fonts or installed family keeps this dictionary too: its Thai is shaped
    // from the family's complete face in the asked style through it (shape_source), while its
    // other letters draw from the face below.
    for line in lines.iter().filter(|line| line.font.starts_with("PCRange")) {
        let mut font = Dict::new();
        font.set(b"Type".to_vec(), Object::name("Font"));
        font.set(b"Subtype".to_vec(), Object::name("Type1"));
        font.set(b"BaseFont".to_vec(), Object::name(&line.base_font));
        font.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
        fonts.set(line.font.as_bytes().to_vec(), Object::Dict(font));
    }
    let mut metrics = std::collections::BTreeMap::new();
    for (name, object) in fonts.iter().take(256) {
        if let Some(font) = doc.resolve(object).as_dict() {
            metrics.insert(String::from_utf8_lossy(name).into_owned(), Metrics::from_dict(doc, font));
        }
    }
    // The paragraph's own runs and the styled parts made from them (`apply_range_styles`, past
    // the page's runs) always get theirs, past the cap above (Thai edition): a page given many
    // fonts by earlier edits left out a styled part's font, and changing the font of a coloured
    // part failed with "the paragraph font is missing".
    let styled = lines.get(source_count..).unwrap_or_default();
    for line in block.lines.iter().filter_map(|index| lines.get(*index)).chain(styled) {
        if !metrics.contains_key(&line.font)
            && let Some(font) = fonts.get(line.font.as_bytes()).and_then(|resource| doc.resolve(resource).as_dict().cloned())
        {
            metrics.insert(line.font.clone(), Metrics::from_dict(doc, &font));
        }
    }
    (fonts, metrics)
}

fn paragraph_geometry(
    doc: &Document,
    page: &pdfcraft_model::Page,
    block: &TextBlock,
    lines: &[TextLine],
    style: &BlockStyle,
) -> Result<(f64, f64, f64), EditError> {
    if [style.size, style.line_spacing, style.char_spacing, style.scale, style.width].iter().flatten().any(|value| !value.is_finite())
        || style.color.is_some_and(|color| color.iter().any(|value| !value.is_finite()))
    {
        return Err(EditError::Invalid("the paragraph's formatting must use finite numbers".into()));
    }
    let [dx, dy] = style.offset.unwrap_or([0.0, 0.0]);
    if !dx.is_finite() || !dy.is_finite() || style.width.is_some_and(|width| !width.is_finite()) {
        return Err(EditError::Invalid("the paragraph's position and width must be finite".into()));
    }
    // One line a rewrite wrapped too (Thai edition, [`TextBlock::one_wrapped_line`]).
    let natural = if block.invisible || block.rows.len() == 1 || block.one_wrapped_line(lines) {
        (page.crop(doc)[2] - 36.0 - (block.rect[0] + dx)).max(block.rect[2] - block.rect[0])
    } else {
        block.rect[2] - block.rect[0]
    };
    Ok((dx, dy, style.width.unwrap_or(natural).clamp(1.0, 14_400.0)))
}

/// How far below a row of `size` the next one is written: the source's leading unless a size
/// or line spacing is chosen.
fn row_step(style: &BlockStyle, size: f64, source_leading: f64) -> f64 {
    if style.line_spacing.is_none() && style.size.is_none() {
        source_leading
    } else {
        style.line_spacing.unwrap_or(1.5).clamp(0.5, 5.0) * style.size.unwrap_or(size)
    }
}

type WrappedStyledRows = (StyledRows, RowRanges, Vec<usize>, Vec<bool>, Vec<usize>);

fn wrap_styled_rows(
    chars: &[StyledChar],
    width: f64,
    measure: impl Fn(&[StyledChar]) -> Result<f64, EditError>,
) -> Result<WrappedStyledRows, EditError> {
    let mut rows: Vec<Vec<StyledChar>> = Vec::new();
    let mut row_ranges = Vec::new();
    // True when this row starts because the previous word did not fit, not because of a newline.
    let mut row_soft = Vec::new();
    let mut next_soft = false;
    // How many separator characters a wrap trimmed off the row that just ended, for the row
    // about to start (0 for a Chinese/Japanese word split, which trims none; meaningless unless
    // the row it belongs to is soft). Mirrors `next_soft`.
    let mut row_gap = Vec::new();
    let mut next_gap = 0usize;
    // Logical draft rows drive per-paragraph alignment independently of soft wraps.
    let mut row_lines: Vec<usize> = Vec::new();
    let mut draft_line = 0usize;
    let mut row_start = 0;
    let mut row = Vec::new();
    let mut row_width = 0.0;
    let mut at = 0;
    while at < chars.len() {
        let Some(item) = chars.get(at) else { break };
        if item.0 == '\r' {
            at += 1;
            continue;
        }
        if item.0 == '\n' {
            row_soft.push(next_soft);
            next_soft = false;
            row_gap.push(next_gap);
            next_gap = 0;
            row_ranges.push(row_start..row_start + row.len());
            row_lines.push(draft_line);
            draft_line = draft_line.saturating_add(1);
            rows.push(std::mem::take(&mut row));
            row_width = 0.0;
            at += 1;
            row_start = at;
            continue;
        }
        let mut end = at + 1;
        if !item.0.is_whitespace() {
            // A word ends at a space, or where Chinese or Japanese text may break between characters.
            while let (Some(before), Some(current)) = (chars.get(end - 1), chars.get(end))
                && !current.0.is_whitespace()
                && !crate::linebreak::between(before.0, current.0)
            {
                end += 1;
            }
        }
        let word = chars.get(at..end).unwrap_or_default();
        let word_width = measure(word)?;
        if !row.is_empty() && !item.0.is_whitespace() && row_width + word_width > width + 0.5 {
            let mut trimmed = 0usize;
            while row.last().is_some_and(|c: &StyledChar| c.0.is_whitespace()) {
                row.pop();
                trimmed += 1;
            }
            row_soft.push(next_soft);
            next_soft = true;
            row_gap.push(next_gap);
            next_gap = trimmed;
            row_ranges.push(row_start..row_start + row.len());
            row_lines.push(draft_line);
            rows.push(std::mem::take(&mut row));
            row_width = 0.0;
            row_start = at;
        }
        row.extend_from_slice(word);
        row_width += word_width;
        at = end;
    }
    if !row.is_empty() {
        row_soft.push(next_soft);
        row_gap.push(next_gap);
        row_ranges.push(row_start..row_start + row.len());
        row_lines.push(draft_line);
        rows.push(row);
    }
    // A Thai vowel or tone mark is drawn with its letter: it takes the letter's run and style even
    // where the edit's alignment with the source gave it the neighbouring run's.
    for row in &mut rows {
        for i in 1..row.len() {
            if is_thai(row[i].0) && joins_previous(row[i].0) {
                let (line, font) = (row[i - 1].1, row[i - 1].2.clone());
                row[i].1 = line;
                row[i].2 = font;
            }
        }
    }
    Ok((rows, row_ranges, row_lines, row_soft, row_gap))
}

/// The installed or craft-fonts face a part an earlier edit drew as generated glyphs comes from
/// (Thai edition: Angsana New Italic, from the machine's Angsana New): it is drawn from that face
/// again. Its generated font holds only the letters it had, and the rest fell to a fallback face:
/// bold on "5440" turned "ell Latitude" into another font.
fn generated_own_face(line: &TextLine) -> Option<(crate::added::Family, bool, bool)> {
    if !line.font.starts_with("PC") {
        return None;
    }
    let family = crate::added::Family::like_font(&line.base_font)?;
    family.craft(line.bold, line.italic).map(|_| (family, line.bold, line.italic))
}

fn apply_range_styles<'a>(
    first: &TextLine,
    lines: &[TextLine],
    sources: Vec<(std::ops::Range<usize>, usize)>,
    ranges: &[&'a RangeStyle],
    style: &BlockStyle,
) -> StyledLines<'a> {
    let mut styled_lines = lines.to_vec();
    let mut styled_spans = Vec::new();
    // The paragraph's own rise (Thai edition, see `TextBlock::base_rise`): that of its largest
    // text. A range's rise is measured from it.
    let base_rise = sources
        .iter()
        .filter_map(|(_, i)| lines.get(*i))
        .fold(None::<&TextLine>, |best, l| match best {
            Some(b) if b.size >= l.size => Some(b),
            _ => Some(l),
        })
        .map_or(0.0, TextLine::rise);
    let mut underlines = HashMap::new();
    let mut overrides = HashMap::new();
    // Styled runs set in a craft-fonts or installed family (TH Sarabun, a font on this machine):
    // a viewer has no such font, so their glyphs are drawn from the family's own face, as a whole
    // paragraph set in it is, rather than named in a font dictionary nobody can show.
    let mut own_faces: HashMap<usize, (crate::added::Family, bool, bool)> = HashMap::new();
    let mut fakes = HashMap::new();
    for (span, source) in sources {
        let mut edges = vec![span.start, span.end];
        for range in ranges {
            for edge in [range.range.start, range.range.end] {
                if span.contains(&edge) {
                    edges.push(edge);
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        for bounds in edges.windows(2) {
            let (Some(start), Some(end)) = (bounds.first().copied(), bounds.get(1).copied()) else { continue };
            let selected = ranges.iter().find(|range| range.range.contains(&start)).copied();
            let mut index = source;
            if selected.is_none()
                && style.family.is_none()
                && style.bold.is_none()
                && let Some(line) = lines.get(source)
                && let Some(face) = generated_own_face(line)
            {
                own_faces.insert(source, face);
            }
            if selected.is_some() || style.family.is_some() || style.bold.is_some() {
                let default_range = RangeStyle {
                    range: start..end,
                    family: None,
                    resource: None,
                    size: None,
                    color: None,
                    underline: None,
                    char_spacing: None,
                    scale: None,
                    rise: None,
                };
                let range = selected.unwrap_or(&default_range);
                let mut line = lines.get(source).unwrap_or(first).clone();
                let mut own_face = None;
                let mut fake = None;
                if let Some((family, bold, italic)) =
                    range.family.or(style.family).or_else(|| style.bold.map(|b| (source_family(&line.base_font), b, line.italic)))
                {
                    // A font of the file chosen with it draws the text (Thai edition): what that
                    // font lacks is known once its metrics are read.
                    fake = Some(if range.resource.is_some() || style.resource.is_some() {
                        Fake::Lacking(bold, italic)
                    } else {
                        Fake::Drawn(fake_style(Some((family, bold, italic))))
                    });
                    let base = family.base_font(bold, italic);
                    line.font = format!("PCRange{}", base.replace('-', ""));
                    line.base_font = base.to_owned();
                    line.bold = bold;
                    line.italic = italic;
                    if family.craft(bold, italic).is_some() {
                        own_face = Some((family, bold, italic));
                    }
                } else if range.resource.is_none()
                    && let Some(face) = generated_own_face(&line)
                {
                    own_face = Some(face);
                }
                if let Some(resource) = &range.resource {
                    line.font = resource.clone();
                }
                if let Some(size) = range.size {
                    line.size = size;
                }
                if let Some(color) = range.color {
                    line.color = color;
                    set_fill(&mut line.origin.state, vec![Op::new("rg", color.map(Object::Real).to_vec())]);
                }
                if let Some(spacing) = range.char_spacing {
                    line.origin.state.char_spacing = spacing / line.origin.k.max(1e-6);
                }
                if let Some(scale) = range.scale {
                    line.origin.state.scale = (scale / 100.0).clamp(0.1, 10.0);
                }
                // Raised or lowered (Thai edition: superscript, subscript), in the line's own
                // text space as `Ts` takes it.
                if let Some(rise) = range.rise.filter(|r| r.is_finite() && r.abs() <= 1000.0) {
                    let rise = base_rise + rise;
                    // Its baseline as read moves with it, which holds the rise (see `own_baseline`),
                    // and so does where it starts, along a slanted y axis (Thai edition: a slanted
                    // letter raised was drawn the lean's width away from its place).
                    let m = Matrix(line.origin.tm).then(&Matrix(line.origin.ctm)).0;
                    let up = (rise - line.rise()) / line.origin.k.max(1e-6);
                    if m[2].is_finite() && up.is_finite() {
                        line.origin.x += m[2] * up;
                    }
                    line.origin.baseline += rise - line.rise();
                    line.origin.state.rise = rise / line.origin.k.max(1e-6);
                }
                index = styled_lines.len();
                styled_lines.push(line);
                if let Some(face) = own_face {
                    own_faces.insert(index, face);
                }
                if let Some(fake) = fake {
                    fakes.insert(index, fake);
                }
                if let Some(range) = selected {
                    overrides.insert(index, range);
                }
                if let Some(underline) = range.underline {
                    underlines.insert(index, underline);
                }
            }
            styled_spans.push((start..end, index));
        }
    }
    StyledLines { lines: styled_lines, spans: styled_spans, underlines, overrides, own_faces, fakes }
}

/// Whether the paragraph's own font `name` (or a registered full face of it) can shape `text`:
/// an embedded TrueType/OpenType face whose character map covers it. Subset fonts that word
/// processors embed often can't (no usable cmap, or only the letters the document already had).
pub(crate) fn source_shapes(doc: &Document, fonts: &Dict, name: &str, text: &str) -> bool {
    matches!(shape_own(doc, fonts, name, text), Ok(Some(_)))
}

type Shaped = (Vec<u8>, pdfcraft_fonts::source_shaping::ShapedRun, String);

/// Shape in the source or an explicitly registered matching full face. Never use interface fonts.
/// Thai the source can't shape (word processors embed subsets without a usable character map)
/// takes a complete document face instead: the installed font the source names, else TH Sarabun
/// PSK, embedded whole so later edits can add letters.
fn shape_source(doc: &Document, fonts: &Dict, name: &str, text: &str) -> Result<Option<Shaped>, EditError> {
    match shape_own(doc, fonts, name, text) {
        Err(e) if text.chars().any(is_thai) => {
            let own = fonts.get(name.as_bytes()).and_then(|f| doc.dict(f)).map(|d| Metrics::from_dict(doc, &d));
            let family = own.as_ref().map(|m| m.base_font.clone()).unwrap_or_default();
            // Its weight and slant as the font says them, not only as its name does (Thai
            // edition): bold Thai written by Add text is named for its family alone.
            let (bold, italic) = own.as_ref().map_or((false, false), |m| (m.bold, m.italic));
            thai_face(&family, bold, italic, text).map(Some).ok_or(e)
        }
        other => other,
    }
}

/// A complete Thai document face for a source font that can't shape `text`, in its style.
fn thai_face(base_font: &str, bold: bool, italic: bool, text: &str) -> Option<Shaped> {
    // The style its name says, read as a font's is (Thai edition): "BritannicBold" is the regular
    // face of Britannic Bold, and its Thai stood in bold.
    let (named_bold, named_italic) = pdfcraft_fonts::pdf::style_from_name(base_font);
    let (bold, italic) = (bold || named_bold, italic || named_italic);
    let installed = pdfcraft_fonts::installed_family_like(base_font).and_then(|family| {
        let face = pdfcraft_fonts::installed_face(family, bold, italic)?;
        Some((face, pdfcraft_fonts::installed_families().get(usize::from(family))?.name.to_string()))
    });
    let sarabun = pdfcraft_fonts::document_family_font("TH Sarabun PSK", bold, italic).map(|face| (face, "TH Sarabun PSK".to_string()));
    installed.into_iter().chain(sarabun).find_map(|(face, family)| {
        // A face inside a collection is embedded as a font of its own.
        let (bytes, index) = pdfcraft_fonts::face_data(face)?;
        let bytes = pdfcraft_fonts::embedding::standalone_face(bytes, index)?;
        if !pdfcraft_fonts::embedding::covers(&bytes, text) || pdfcraft_fonts::embedding::validate(&bytes).is_err() {
            return None;
        }
        let shaped = pdfcraft_fonts::source_shaping::shape_bundled_thai(&bytes, text).ok()?;
        Some((bytes, shaped, family))
    })
}

thread_local! {
    /// Thai edition: the face programs [`shape_own`] read for each font resource name, kept for
    /// one rewrite ([`ProgramCache`]) and none outside it. A name is one font for all of it.
    static SOURCE_PROGRAMS: std::cell::RefCell<Option<ProgramsByName>> = const { std::cell::RefCell::new(None) };
    /// Thai edition: each font object's face program as read, for the same rewrite: the runs of
    /// a paragraph in several resources of one family each read all of the family's programs on
    /// the page (ninety of them on a much edited page, a sixth of a second for each resource).
    static SOURCE_SFNTS: std::cell::RefCell<Option<SfntsByObject>> = const { std::cell::RefCell::new(None) };
}

/// The face program of each font object read, by its object number; `None` for one without.
type SfntsByObject = HashMap<(u32, u16), Option<std::rc::Rc<Vec<u8>>>>;

#[cfg(test)]
thread_local! {
    /// Face programs [`embedded_program`] read from the file.
    static PROGRAMS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The face program font `object` embeds, read once a rewrite when it is an indirect object.
fn embedded_program(doc: &Document, object: &Object) -> Option<std::rc::Rc<Vec<u8>>> {
    let read = || {
        #[cfg(test)]
        PROGRAMS_READ.with(|c| c.set(c.get().saturating_add(1)));
        doc.dict(object).and_then(|font| pdfcraft_fonts::pdf::embedded_sfnt(doc, &font)).map(std::rc::Rc::new)
    };
    let Object::Ref(r) = object else { return read() };
    let key = (r.num, r.generation);
    if let Some(known) = SOURCE_SFNTS.with(|c| c.borrow().as_ref().and_then(|m| m.get(&key).cloned())) {
        return known;
    }
    let program = read();
    SOURCE_SFNTS.with(|c| {
        if let Some(m) = c.borrow_mut().as_mut() {
            m.insert(key, program.clone());
        }
    });
    program
}

/// The face programs read for each font resource name.
type ProgramsByName = HashMap<String, std::rc::Rc<Vec<Vec<u8>>>>;

/// Keeps the face programs read for as long as it lives: one rewrite.
struct ProgramCache(bool);

impl ProgramCache {
    fn open() -> Self {
        // A rewrite inside another (none today) shares the outer one's and leaves it open.
        let outer = SOURCE_PROGRAMS.with(|c| {
            let mut c = c.borrow_mut();
            let had = c.is_some();
            if !had {
                *c = Some(HashMap::new());
                SOURCE_SFNTS.with(|s| *s.borrow_mut() = Some(HashMap::new()));
            }
            had
        });
        Self(!outer)
    }
}

impl Drop for ProgramCache {
    fn drop(&mut self) {
        if self.0 {
            SOURCE_PROGRAMS.with(|c| *c.borrow_mut() = None);
            SOURCE_SFNTS.with(|c| *c.borrow_mut() = None);
        }
    }
}

/// Shape in the paragraph's own embedded face (or a registered full face of the same family).
fn shape_own(doc: &Document, fonts: &Dict, name: &str, text: &str) -> Result<Option<Shaped>, EditError> {
    if !pdfcraft_fonts::source_shaping::required(text) {
        return Ok(None);
    }
    let source =
        fonts.get(name.as_bytes()).and_then(|f| doc.dict(f)).ok_or_else(|| EditError::Invalid("the shaped text has no font resource".into()))?;
    let own = Metrics::from_dict(doc, &source);
    let family = own.base_font.clone();
    let key = pdfcraft_fonts::embedding::face_key(&family);
    // By name alone (Thai edition): reading every font of a page of many in full, its widths and
    // maps, to learn its name took a sixth of a second of each edit there.
    let source_object = fonts.get(name.as_bytes()).cloned().unwrap_or(Object::Null);
    let others = fonts
        .iter()
        .filter(|(_, f)| doc.dict(f).is_some_and(|f| pdfcraft_fonts::embedding::face_key(&pdfcraft_fonts::pdf::base_font_name(doc, &f)) == key))
        .map(|(_, f)| f.clone());
    // The source, then the family's other faces on the page of the source's weight and slant
    // (Thai edition): the program says, as a font embedded without its weight doesn't. A bold
    // title in the same family, the only full face on the page, wrote a regular row again in
    // bold; with none of its style here, the text takes a face of its style from elsewhere.
    // Read once a rewrite (Thai edition): each word measured and each run shaped pulled the
    // complete face out of the file and decoded it again, most of the time a colour or an
    // underline took.
    let cached = SOURCE_PROGRAMS.with(|c| c.borrow().as_ref().and_then(|m| m.get(name).cloned()));
    let programs = match cached {
        Some(programs) => programs,
        None => {
            let mut programs: Vec<Vec<u8>> = Vec::new();
            for (i, font) in std::iter::once(source_object).chain(others).enumerate() {
                let Some(bytes) = embedded_program(doc, &font).map(|b| b.as_ref().clone()) else { continue };
                if i > 0 && pdfcraft_fonts::embedding::program_style(&bytes).is_some_and(|style| style != (own.bold, own.italic)) {
                    continue;
                }
                programs.push(bytes);
            }
            let programs = std::rc::Rc::new(programs);
            SOURCE_PROGRAMS.with(|c| {
                if let Some(m) = c.borrow_mut().as_mut() {
                    m.insert(name.to_owned(), std::rc::Rc::clone(&programs));
                }
            });
            programs
        }
    };
    for bytes in programs.iter().cloned() {
        // A face with the Windows Thai mark forms places its marks with them (Thai edition).
        let shape = if pdfcraft_fonts::source_shaping::draws_thai_pua_forms(&bytes) {
            pdfcraft_fonts::source_shaping::shape_bundled_thai
        } else {
            pdfcraft_fonts::source_shaping::shape
        };
        if pdfcraft_fonts::embedding::covers(&bytes, text)
            && let Ok(shaped) = shape(&bytes, text)
        {
            return Ok(Some((bytes, shaped, family)));
        }
    }
    Err(EditError::Invalid("complex text needs the complete source TrueType/OpenType face; load that font before editing".into()))
}

/// For each output row (a range of the draft's characters), whether it is exactly the source row
/// at the same position: the same characters, none of them inserted or changed by the edit.
fn segment_underline_runs(
    widths: &[f64],
    segment_width: f64,
    x: f64,
    default_style: usize,
    row_styles: Option<&[Option<usize>]>,
    pos: usize,
) -> Vec<(usize, f64, f64)> {
    let width_sum = widths.iter().copied().sum::<f64>();
    let width_scale = if width_sum > 1e-6 { segment_width / width_sum } else { 0.0 };
    // Letters without widths of their own (Thai edition: a part set in another weight or slant,
    // shaped as a run) share the run's width: their underline was drawn with no length at all.
    let even = (width_sum <= 1e-6 && !widths.is_empty()).then(|| segment_width / widths.len() as f64);
    let mut cursor = x;
    let mut runs: Vec<(usize, f64, f64)> = Vec::new();
    for (offset, width) in widths.iter().enumerate() {
        let style_index = row_styles.and_then(|styles| styles.get(pos.saturating_add(offset))).and_then(|style| *style).unwrap_or(default_style);
        let next = cursor + even.unwrap_or(*width * width_scale);
        match runs.last_mut() {
            Some((prev, _, to)) if *prev == style_index => *to = next,
            _ => runs.push((style_index, cursor, next)),
        }
        cursor = next;
    }
    runs
}

/// Keep spaces in a subset without a space glyph attached to an adjacent glyph-bearing segment on
/// the same row so `source_show` wraps them in one `/ActualText` span (#4229).
///
/// The returned slot is the space's style index from before that reassignment, where the
/// grouping key changed. Underlines stay with that style; the row itself keeps the neighbour's
/// key so the space is not a group of its own.
fn assign_subset_space_fonts(row: &mut [(char, usize, String)], metrics: &std::collections::BTreeMap<String, Metrics>) -> Vec<Option<usize>> {
    let mut right_any = vec![None; row.len()];
    let mut next_any: Option<(usize, String)> = None;
    for (i, item) in row.iter().enumerate().rev() {
        if item.0 != ' ' {
            next_any = Some((item.1, item.2.clone()));
        } else if let Some(slot) = right_any.get_mut(i) {
            *slot = next_any.clone();
        }
    }
    let mut prev_any: Option<(usize, String)> = None;
    let mut underline_style = vec![None; row.len()];
    for (i, item) in row.iter_mut().enumerate() {
        if item.0 != ' ' {
            prev_any = Some((item.1, item.2.clone()));
            continue;
        }
        if metrics.get(&item.2).is_none_or(|m| m.encode(" ").is_some()) {
            continue;
        }
        if let Some((style, font)) = prev_any.as_ref().or_else(|| right_any.get(i).and_then(Option::as_ref)) {
            let original = item.1;
            item.1 = *style;
            item.2 = font.clone();
            if let Some(slot) = underline_style.get_mut(i)
                && item.1 != original
            {
                *slot = Some(original);
            }
        }
    }
    underline_style
}

/// Spaces that would be a part of their own between two parts of other looks take the look of
/// the part before them (Thai edition), when the size is the same: their spacing, scale and
/// colour, so a reader joins them to it. They keep their own font, which shows them, and their
/// own style for the underline (`underline_style`, as [`assign_subset_space_fonts`]). Drawn in a
/// look of their own (spacing set on a word and the space after it), they read back as one space
/// however many there were, and the next edit of the paragraph kept one.
fn spaces_ride_along(row: &mut [(char, usize, String)], underline_style: &mut [Option<usize>], same_size: impl Fn(usize, usize) -> bool) {
    let mut at = 0;
    while at < row.len() {
        let Some(first) = row.get(at) else { break };
        let (own, end) = (first.1, styled_run_end(row, at));
        let blank = row.get(at..end).is_some_and(|part| part.iter().all(|c| c.0 == ' '));
        let before = at.checked_sub(1).and_then(|i| row.get(i)).map(|c| c.1);
        let after = row.get(end).map(|c| c.1);
        if let (true, Some(style), Some(next)) = (blank, before, after)
            && style != own
            && next != own
            && same_size(style, own)
        {
            for i in at..end {
                if let Some(c) = row.get_mut(i) {
                    if let Some(slot) = underline_style.get_mut(i)
                        && slot.is_none()
                    {
                        *slot = Some(c.1);
                    }
                    c.1 = style;
                }
            }
        }
        at = end;
    }
}

/// Each row's spaces ridden along with a neighbour ([`assign_subset_space_fonts`],
/// [`spaces_ride_along`]), and the style each keeps for its underline. `size` is a source run's.
fn space_styles(
    rows: &mut [Vec<(char, usize, String)>],
    metrics: &std::collections::BTreeMap<String, Metrics>,
    size: impl Fn(usize) -> f64,
) -> Vec<Vec<Option<usize>>> {
    rows.iter_mut()
        .map(|row| {
            let mut styles = assign_subset_space_fonts(row, metrics);
            spaces_ride_along(row, &mut styles, |a, b| (size(a) - size(b)).abs() < 1e-6);
            styles
        })
        .collect()
}

/// The spacing, scale and colour asked for a run (`range`) or the whole paragraph (`style`), set
/// on `state`; `k` is the run's text-space unit in points.
fn asked_look(state: &mut TextState, range: Option<&RangeStyle>, style: &BlockStyle, k: f64) {
    if let Some(c) = range.and_then(|r| r.char_spacing).or(style.char_spacing) {
        state.char_spacing = c / k.max(1e-6);
    }
    if let Some(s) = range.and_then(|r| r.scale).or(style.scale) {
        state.scale = (s / 100.0).clamp(0.1, 10.0);
    }
    if let Some([r, g, b]) = range.and_then(|r| r.color).or(style.color) {
        let n = pdfcraft_content::num;
        set_fill(state, vec![Op::new("rg", vec![n(r), n(g), n(b)])]);
    }
}

fn untouched_rows(block: &TextBlock, draft: &str, rows: &[std::ops::Range<usize>]) -> Vec<bool> {
    let old: Vec<char> = block.editor_text.chars().collect();
    let new: Vec<char> = draft.chars().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old.iter().rev().zip(new.iter().rev()).take(old.len().min(new.len()).saturating_sub(prefix)).take_while(|(a, b)| a == b).count();
    // The source character a draft character is, if the edit left it alone.
    let origin = |i: usize| {
        if i < prefix {
            Some(i)
        } else if i >= new.len().saturating_sub(suffix) {
            (old.len() + i).checked_sub(new.len())
        } else {
            None
        }
    };
    let mut source_rows = Vec::new();
    let mut start = 0;
    for (i, ch) in old.iter().enumerate() {
        if *ch == '\n' {
            source_rows.push(start..i);
            start = i + 1;
        }
    }
    source_rows.push(start..old.len());
    // A line break inside a source run would pair editor rows with the wrong visual rows.
    if source_rows.len() != block.rows.len() {
        return vec![false; rows.len()];
    }
    rows.iter()
        .enumerate()
        .map(|(r, range)| {
            source_rows.get(r).is_some_and(|source| {
                !range.is_empty() && range.len() == source.len() && range.clone().zip(source.clone()).all(|(i, j)| origin(i) == Some(j))
            })
        })
        .collect()
}

/// Operator index of the paragraph's first text object, and of the next line's text object
/// when one follows.
fn paragraph_span(block: &TextBlock, lines: &[TextLine]) -> Option<(usize, Option<usize>)> {
    let belongs: std::collections::HashSet<usize> = block.lines.iter().copied().collect();
    let start = block.lines.iter().filter_map(|i| lines.get(*i)).map(|line| line.origin.bt_op).min()?;
    let end =
        block.lines.iter().filter_map(|i| lines.get(*i)).flat_map(|line| line.ops.iter().copied().chain(std::iter::once(line.origin.bt_op))).max()?;
    let next = lines
        .iter()
        .enumerate()
        .filter(|(index, _)| !belongs.contains(index))
        .filter_map(|(_, line)| (line.origin.bt_op > end).then_some(line.origin.bt_op))
        .min();
    Some((start, next))
}

/// The scope shared by every line of the paragraph, when each one is in the same marked region.
fn shared_scope(block: &TextBlock, lines: &[TextLine]) -> Option<usize> {
    let mut scopes = block.lines.iter().filter_map(|i| lines.get(*i)).map(|line| line.scope);
    let first = scopes.next().flatten()?;
    scopes.all(|scope| scope == Some(first)).then_some(first)
}

/// Where an extra `/P` marker belongs.
///
/// The marker is omitted when the paragraph is already one marked region and the next line is
/// in a different one. Otherwise it closes after the paragraph's last `ET` (`ops.len()` means
/// append it after the stream). Closing at the next line's `BT` is too late when that line's
/// region opened with `BDC` before the `BT`: the `EMC` would end the neighbour's region. Closing
/// inside the rewritten operators leaves a kept source row outside the marker.
///
/// A neighbour in the same text object has no `BT` of its own. Closing after the shared `ET`
/// would take that neighbour into the marker. The marker then opens after `BT` and closes
/// before the neighbour's text, so `BT` and `ET` stay matched.
fn paragraph_marker(block: &TextBlock, lines: &[TextLine], ops: &[Op]) -> Option<(usize, Option<usize>, usize)> {
    // A marker that opens inside another marked region and closes past its end (a row's
    // `/Span` with its `/ActualText`) would cross it: the regions no longer nest, and the
    // paragraph read back split at the crossing, all but its first word lost (Thai edition).
    paragraph_marker_unchecked(block, lines, ops).filter(|(open, _, close)| marks_nest(ops, *open, *close))
}

/// Whether the marked-content operators from `open` up to (not including) `close` nest within
/// themselves: none closes a region opened before `open`, and every one opened is closed.
fn marks_nest(ops: &[Op], open: usize, close: usize) -> bool {
    let mut depth = 0usize;
    for op in ops.get(open..close.min(ops.len())).unwrap_or_default() {
        match op.op.as_slice() {
            b"BMC" | b"BDC" => depth = depth.saturating_add(1),
            b"EMC" => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

fn paragraph_marker_unchecked(block: &TextBlock, lines: &[TextLine], ops: &[Op]) -> Option<(usize, Option<usize>, usize)> {
    let (start, next) = paragraph_span(block, lines)?;
    if let Some(region) = shared_scope(block, lines)
        && let Some(at) = next
    {
        let next_scope = lines.iter().find(|line| line.origin.bt_op == at).map(|line| line.scope);
        if next_scope != Some(Some(region)) {
            return None;
        }
    }
    let belongs: std::collections::HashSet<usize> = block.lines.iter().copied().collect();
    let end =
        block.lines.iter().filter_map(|i| lines.get(*i)).flat_map(|line| line.ops.iter().copied().chain(std::iter::once(line.origin.bt_op))).max()?;
    let after_text = ops
        .iter()
        .enumerate()
        .skip(end.saturating_add(1))
        .find(|(_, op)| op.op.as_slice() == b"ET")
        .map(|(index, _)| index.saturating_add(1))
        .unwrap_or(ops.len());
    let neighbour = lines
        .iter()
        .enumerate()
        .filter(|(index, _)| !belongs.contains(index))
        .filter_map(|(_, line)| line.ops.iter().copied().filter(|op| *op > end).min())
        .min();
    let open = block.lines.iter().filter_map(|i| lines.get(*i)).flat_map(|line| line.ops.iter().copied()).min()?;
    if let Some(op) = neighbour.filter(|op| *op < after_text) {
        // `BT` stays outside the marker. Both ends are inside the one text object.
        if open > start {
            return Some((open, None, op));
        }
    }
    // The last paragraph of a shared text object has no neighbour after it. Opening at the
    // shared `BT` would take the preceding paragraph into the marker. Open at this paragraph's
    // first operator instead, and close before the shared `ET`, so both ends stay inside it.
    let preceding =
        lines.iter().enumerate().filter(|(index, _)| !belongs.contains(index)).any(|(_, line)| line.ops.iter().any(|op| *op > start && *op < open));
    if preceding {
        if let Some(et) = after_text.checked_sub(1).filter(|index| ops.get(*index).is_some_and(|op| op.op.as_slice() == b"ET"))
            && open > start
            && open < et
        {
            return Some((open, None, et));
        }
        return None;
    }
    // `None` is the next-line index: the close is after this paragraph's `ET`, not at the
    // following line's `BT`.
    Some((start, None, after_text))
}

struct RewriteAnchor<'a> {
    lead: &'a TextLine,
    drop: std::collections::HashSet<usize>,
    start: usize,
    split: bool,
}

fn rewrite_anchor<'a>(
    block: &TextBlock,
    lines: &'a [TextLine],
    first: &'a TextLine,
    ops: &[Op],
    kept_lines: &std::collections::HashSet<usize>,
    kept: &mut [bool],
) -> RewriteAnchor<'a> {
    let rewritten: Vec<&TextLine> = block.lines.iter().filter(|index| !kept_lines.contains(index)).filter_map(|index| lines.get(*index)).collect();
    let lead = rewritten
        .last()
        .copied()
        .filter(|_| !rewritten.iter().flat_map(|line| &line.ops).any(|index| ops.get(*index).is_some_and(|op| op.is("'") || op.is("\""))));
    let (members, lead) = match lead {
        Some(lead) if !kept_lines.is_empty() => (rewritten, lead),
        _ => {
            kept.iter_mut().for_each(|value| *value = false);
            let all: Vec<&TextLine> = block.lines.iter().filter_map(|index| lines.get(*index)).collect();
            let last = all.last().copied().unwrap_or(first);
            (all, last)
        }
    };
    let origin = &lead.origin;
    let mut drop = coincident_ops(lines, &members);
    drop.extend(members.iter().flat_map(|line| line.ops.iter().copied()));
    // The underlines drawn under them go with them (Thai edition).
    drop.extend(crate::text::underline::indexes(&crate::text::underline::own_underlines(ops, lines, &members)));
    // And those of the copies drawn over it, which go with it.
    drop.extend(crate::text::coincident_underlines(ops, lines, &members));
    // And the box it was given (Thai edition), written again with it.
    drop.extend(crate::text::box_marks(ops, &members));
    let start = lead.ops.first().copied().unwrap_or(origin.bt_op);
    let split = ops
        .get(origin.bt_op..start)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .any(|(index, op)| matches!(op.op.as_slice(), b"Tj" | b"TJ" | b"'" | b"\"") && !drop.contains(&(origin.bt_op + index)));
    RewriteAnchor { lead, drop, start, split }
}

/// Open (`op` is `"BMC"`) or close (`"EMC"`) the `/P` marker that wraps the whole rewrite when
/// `marked` (every row is in this rewrite, see [`rewrite_styled_block`]), so the paragraph
/// cannot be mistaken for a neighbour by geometry alone (#2517).
fn push_whole_paragraph_marker(block_ops: &mut Vec<Op>, marked: bool, op: &str) {
    if !marked {
        return;
    }
    let operands = if op == "BMC" { vec![Object::name("P")] } else { Vec::new() };
    block_ops.push(Op::new(op, operands));
}

/// An empty marker between two rows of one rewrite. `/PCHard` is a newline that was already in
/// the text. `/PCSoft` is a wrap and rejoins when the box widens, with `/N` the exact number of
/// separator characters it consumed (0 for a Chinese/Japanese word split), so a rejoin restores
/// what was actually there instead of guessing a single space (#2529). Neither is a paragraph
/// region, so the lines stay in one scope.
fn push_row_break_marker(block_ops: &mut Vec<Op>, row_soft: &[bool], row_gap: &[usize], row_index: usize) {
    if row_soft.get(row_index).copied().unwrap_or(false) {
        let mut properties = Dict::new();
        let gap = row_gap.get(row_index).copied().unwrap_or(1);
        properties.set(b"N".to_vec(), Object::Int(i64::try_from(gap).unwrap_or(i64::MAX)));
        block_ops.push(Op::new("BDC", vec![Object::name("PCSoft"), Object::Dict(properties)]));
    } else {
        block_ops.push(Op::new("BMC", vec![Object::name("PCHard")]));
    }
    block_ops.push(Op::new("EMC", vec![]));
}

/// [`splice`] with the rewritten rows spliced in at `at`, and (when `marker` names one) a `/P`
/// marker opened at its start and closed at its `next` line or, when nothing follows, after the
/// paragraph's own last `ET` (appended past the stream's last operator when that close is at or
/// beyond `ops.len()`, since `splice`'s callback never visits that index). A dropped operator
/// `i` leaves `left_behind(i, keep)` in its place: its line move, spacing and advance; one in
/// `removed` (a group the edit emptied, see [`crate::text::emptied_groups`]) leaves nothing.
fn splice_with_marker(
    pieces: &Pieces,
    ops: &[Op],
    marker: Option<(usize, Option<usize>, usize)>,
    at: usize,
    mut block_ops: Vec<Op>,
    (drop, removed): (&std::collections::HashSet<usize>, &std::collections::HashSet<usize>),
    mut left_behind: impl FnMut(usize, bool) -> Vec<Op>,
) -> Vec<Vec<u8>> {
    let data = crate::text::splice_removing(pieces, ops, removed, |i| {
        let mut insert = Vec::new();
        if let Some((start_at, next, close)) = marker {
            if i == start_at {
                insert.push(Op::new("BMC", vec![Object::name("P")]));
            }
            if next.is_none() && i == close {
                insert.push(Op::new("EMC", vec![]));
            }
            if next == Some(i) {
                insert.push(Op::new("EMC", vec![]));
            }
        }
        if i == at {
            insert.append(&mut block_ops);
        }
        // A group this edit emptied goes whole, with nothing left in its place (Thai edition).
        if removed.contains(&i) {
            return (insert, false);
        }
        let keep = !drop.contains(&i);
        insert.extend(left_behind(i, keep));
        (insert, keep)
    });
    if !marker.is_some_and(|(_, next, close)| next.is_none() && close >= ops.len()) {
        return data;
    }
    let mut data = data;
    if let Some(last) = data.last_mut() {
        if last.last().is_some_and(|byte| !byte.is_ascii_whitespace()) {
            last.push(b'\n');
        }
        // `splice` never visits `ops.len()`, so a close after the final operator is appended.
        last.extend_from_slice(&pdfcraft_content::serialize_ops(&[Op::new("EMC", vec![])]));
    }
    data
}

/// The source run each part of the draft is styled from: the ones given, which must cover the draft
/// in order, on character boundaries, from the block's runs, or else the edit's own.
fn draft_sources(block: &TextBlock, draft: &str, style: &BlockStyle) -> Result<Vec<(std::ops::Range<usize>, usize)>, EditError> {
    if style.sources.is_empty() {
        return Ok(block.edited_spans(draft));
    }
    let mut at = 0;
    for (range, source) in &style.sources {
        if range.start != at || range.start >= range.end || draft.get(range.clone()).is_none() || !block.lines.contains(source) {
            return Err(EditError::Invalid("the text's style sources must cover it in order with the paragraph's own runs".into()));
        }
        at = range.end;
    }
    if at != draft.len() {
        return Err(EditError::Invalid("the text's style sources must cover it in order with the paragraph's own runs".into()));
    }
    Ok(style.sources.clone())
}

/// Moves a shaped run's pen from `pen` on to `end`, both in thousandths of its size (Thai
/// edition): the spacing after its last letter is part of the run. Left out, it was a gap before
/// the next run, read as a space ("ก ค น"). A pen past `end` (the run's `Tc` after a mark, which
/// its letter's spacing already took in) is brought back, or the run ran over the next.
fn trailing_spacing(shown_glyphs: &mut Vec<Object>, pen: f64, end: f64) {
    if !shown_glyphs.is_empty() && end.is_finite() && (end - pen).abs() > 1e-6 {
        shown_glyphs.push(pdfcraft_content::num(pen - end));
    }
}

/// Rewrite visual rows while keeping the source style on each surviving character. Resource
/// names may differ between Unicode subsets of the same face; encoding searches those subsets.
pub(crate) fn rewrite_styled_block(
    doc: &mut Document,
    page: usize,
    block: &TextBlock,
    lines: &[TextLine],
    text: Option<&str>,
    style: &BlockStyle,
    max_glyphs: usize,
) -> Result<LineEdit, EditError> {
    let first = block.lines.first().and_then(|i| lines.get(*i)).ok_or_else(|| EditError::Invalid("the paragraph has no source runs".into()))?;
    let _programs = ProgramCache::open();
    let draft = replacement_text(block, lines, text)?;
    if has_no_effective_style_change(block, draft, style) {
        return Ok(LineEdit { substituted: None });
    }
    let ranges = validated_ranges(draft, style)?;
    let source_count = lines.len();
    let sources = draft_sources(block, draft, style)?;
    let styled = apply_range_styles(first, lines, sources, &ranges, style);
    let lines = styled.lines.as_slice();
    let styled_spans = styled.spans;
    let underlines = styled.underlines;
    let overrides = styled.overrides;
    let own_faces = styled.own_faces;
    let fakes = styled.fakes;
    let p = page_dict(doc, page)?;
    let mut res = p.dict.get(b"Resources").and_then(|resource| doc.resolve(resource).as_dict().cloned()).unwrap_or_default();
    let (mut fonts, mut metrics) = page_font_metrics(doc, &res, block, lines, source_count);
    let (dx, dy, width) = paragraph_geometry(doc, &p, block, lines, style)?;
    // Justified as asked, or, with no alignment asked for, as a word processor set it: its rows
    // drawn word by word with wide gaps (Thai edition, as the plain path does).
    let auto_justify = set_justified(doc, &fonts, &metrics, block, lines, first, style);
    let prepared = CharacterPreparation {
        doc,
        first,
        lines,
        draft,
        spans: styled_spans,
        style,
        overrides: &overrides,
        own_faces: &own_faces,
        fonts: &mut fonts,
        metrics: &mut metrics,
        max_glyphs,
    }
    .prepare()?;
    let chars = prepared.values;
    let substituted = prepared.substituted;
    // An OCR phrase is redrawn in one size, its words' median: each word's own is a guess from
    // its box (#3313).
    let phrase_size = block.phrase_size();
    let size_of = |source: &TextLine, index: usize| {
        overrides.get(&index).and_then(|r| r.size).or(style.size).or(phrase_size).unwrap_or(source.size).max(0.1) / source.origin.k.max(1e-6)
    };
    // A source run may carry TJ kerning/justification that is absent from its text state.
    // Keep its measured advance when rebuilding the run instead of making it wrap on entry.
    // Each font's space width, worked out once: when a font can't show a space, finding one
    // reads every font on the page, and doing that for every character of a paragraph made each
    // keystroke in a long paragraph take half a second (#2616).
    // Only for the fonts the paragraph uses, when first asked: working out every page font's width
    // up front would scan the page once per font for a short edit on a page of many fonts.
    let spaces: std::cell::RefCell<HashMap<String, f64>> = std::cell::RefCell::new(HashMap::new());
    let space_of = |name: &str, m: &Metrics| {
        if let Some(w) = spaces.borrow().get(name) {
            return *w;
        }
        let w = source_space(doc, &fonts, m);
        spaces.borrow_mut().insert(name.to_owned(), w);
        w
    };
    // Only for the runs the new text is written from (Thai edition): `lines` is the whole page's,
    // and measuring every run of a long page, reading again each font the paragraph doesn't use,
    // took a fifth of a second of each edit. Both are looked up only by a character's run.
    let used: std::collections::HashSet<usize> = chars.iter().map(|c| c.1).collect();
    let mut calibration = calibration_factors(lines, &metrics, style, &overrides, space_of, |i| used.contains(&i));
    fit_to_phrase(&mut calibration, lines, phrase_size);
    let drawn_spacing = drawn_char_spacing(doc, &fonts, lines, &metrics, space_of, |i| used.contains(&i));
    // The spacing a run shaped in its own face is drawn with: the one chosen, else the source's as
    // drawn ([`drawn_char_spacing`]).
    let shaped_spacing = |source: &TextLine, index: usize| {
        overrides
            .get(&index)
            .and_then(|r| r.char_spacing)
            .or(style.char_spacing)
            .map_or_else(|| drawn_spacing.get(&index).copied().unwrap_or(source.origin.state.char_spacing), |s| s / source.origin.k.max(1e-6))
    };
    let advance = |item: &(char, usize, String)| -> f64 {
        let source = lines.get(item.1).unwrap_or(first);
        let Some(m) = metrics.get(&item.2) else { return 0.0 };
        source_width(
            m,
            &item.0.to_string(),
            size_of(source, item.1),
            space_of(&item.2, m),
            overrides
                .get(&item.1)
                .and_then(|r| r.char_spacing)
                .or(style.char_spacing)
                .map_or(source.origin.state.char_spacing, |c| c / source.origin.k.max(1e-6)),
            source.origin.state.word_spacing,
        ) * overrides.get(&item.1).and_then(|r| r.scale).or(style.scale).map_or(source.origin.state.scale, |s| (s / 100.0).clamp(0.1, 10.0))
            * across(source)
            * calibration.get(&item.1).copied().unwrap_or(1.0)
    };
    let measure = |items: &[(char, usize, String)]| -> Result<f64, EditError> {
        let mut width = 0.0;
        let mut at = 0;
        while let Some(item) = items.get(at) {
            let end = styled_run_end(items, at);
            let segment = items.get(at..end).unwrap_or_default();
            let string: String = segment.iter().map(|v| v.0).collect();
            if let Some((_, shaped, _)) = shape_source(doc, &fonts, &item.2, &string)? {
                let source = lines.get(item.1).unwrap_or(first);
                let scale =
                    overrides.get(&item.1).and_then(|r| r.scale).or(style.scale).map_or(source.origin.state.scale, |s| (s / 100.0).clamp(0.1, 10.0));
                let spacing = shaped_spacing(source, item.1);
                width += (shaped.advance * size_of(source, item.1)
                    + spacing * string.chars().count() as f64
                    + source.origin.state.word_spacing * string.matches(' ').count() as f64)
                    * scale
                    * source.origin.k;
            } else {
                width += segment.iter().map(&advance).sum::<f64>();
            }
            at = end;
        }
        Ok(width)
    };
    let (mut rows, row_ranges, row_lines, row_soft, row_gap) = wrap_styled_rows(&chars, width, measure)?;
    // Spaces a subset can't show ride with a neighbour, in one `/ActualText` span (#4229).
    let space_styles = space_styles(&mut rows, &metrics, |i| size_of(lines.get(i).unwrap_or(first), i));
    let streams = content_streams(doc, &p.dict)?;
    let pieces = crate::text::joined(&streams);
    let ops = pieces.parse().ops;
    // A row the edit doesn't reach keeps its source operators, so its kerning, TJ word gaps and
    // glyph widths stay exactly as they were instead of being rebuilt from the text state. A row
    // aligned on its own is reached; the rows around it are not.
    let plain = BlockStyle { ranges: Vec::new(), sources: Vec::new(), aligns: Vec::new(), ..style.clone() } == BlockStyle::default();
    let mut kept = if plain {
        untouched_rows(block, draft, &row_ranges)
            .into_iter()
            .zip(&rows)
            .zip(&row_lines)
            .map(|((same, row), line)| same && row.iter().all(|c| c.1 < source_count) && style.aligns.get(*line).copied().flatten().is_none())
            .collect()
    } else {
        vec![false; rows.len()]
    };
    let kept_lines: std::collections::HashSet<usize> =
        kept.iter().enumerate().filter(|(_, k)| **k).filter_map(|(r, _)| block.rows.get(r)).flatten().copied().collect();
    // The rewrite is placed after the last rewritten row unless a text-show operator there
    // would make a kept following row depend on that position.
    let anchor = rewrite_anchor(block, lines, first, &ops, &kept_lines, &mut kept);
    let RewriteAnchor { lead, drop, start, split } = anchor;
    let o = &lead.origin;
    // What is in force where the rewrite is drawn, and what the text after it expects.
    let after = if split { &o.state } else { &o.bt_state };
    let at = if split { start } else { o.bt_op };
    validate_contextual_rows(&rows, &kept)?;
    let measured: Vec<_> = rows.iter().map(|row| measure(row)).collect::<Result<_, _>>()?;
    // The spaces each row ends with, which a justified row doesn't stretch over.
    let trailing: Vec<f64> = rows.iter().map(|row| row.iter().rev().take_while(|c| c.0 == ' ').map(&advance).sum()).collect();
    let shaped = prepare_shaped_rows(doc, &fonts, &rows, &kept, advance)?;
    let ShapedRows { runs: shaped_runs, advances: segment_advances, char_advances } = shaped;
    let glyph_resources = embed_shaped_resources(doc, &mut fonts, &shaped_runs)?;
    let n = pdfcraft_content::num;
    let mut block_ops = vec![Op::new("q", vec![])];
    block_ops.extend(reveal_ops(block, lines, style, o.ctm)?);
    let back = Matrix([o.ctm[0], o.ctm[1], o.ctm[2], o.ctm[3], 0.0, 0.0])
        .invert()
        .ok_or_else(|| EditError::Invalid("the paragraph is drawn in a space it cannot be edited in".into()))?;
    let (tx, ty) = back.apply(dx, dy);
    block_ops.push(Op::new("cm", vec![n(1.0), n(0.0), n(0.0), n(1.0), n(tx), n(ty)]));
    let run_ctm = Matrix([1.0, 0.0, 0.0, 1.0, tx, ty]).then(&Matrix(o.ctm)).0;
    // A new row can land one leading above the next paragraph and look like the same
    // paragraph. When every row is in this rewrite, a paragraph marker keeps them in one
    // scope so the neighbour stays out (#2517). A row left in the source stream cannot share
    // that marker, so it is omitted and geometry groups those rows as before.
    let marked = kept.iter().all(|row| !*row);
    push_whole_paragraph_marker(&mut block_ops, marked, "BMC");
    let crop = p.crop(doc);
    // Only as it was (Thai edition), as the plain path guesses: a paragraph given a width (a box
    // of its own) is aligned as asked, left otherwise. A heading centred on the page was centred
    // in its widened box, so widening it to the right moved its text right by half as much.
    let centered = style.width.is_none() && style.frame.is_none() && is_centred(block, lines, (crop[0] + crop[2]) / 2.0, first.size);
    let source_leading = block
        .rows
        .windows(2)
        .filter_map(|rows| {
            let a = rows[0].first().and_then(|i| lines.get(*i))?;
            let b = rows[1].first().and_then(|i| lines.get(*i))?;
            Some((a.origin.baseline - b.origin.baseline).abs())
        })
        .rfind(|v| *v > 0.0)
        .unwrap_or(first.size * 1.5);
    // Revealed OCR text that something is painted over goes on top of the page, where it starts
    // from the initial state.
    let largest =
        block.lines.iter().filter_map(|i| lines.get(*i)).map(|l| l.size).chain(style.ranges.iter().filter_map(|r| r.size)).fold(first.size, f64::max);
    // At least one line of the largest glyphs, so a larger range reaches up as far as it draws.
    const LINE_EM: f64 = 1.2;
    let pitch = source_leading.max(row_step(style, largest, source_leading)).max(largest * LINE_EM);
    let widest = measured.iter().copied().fold(width, f64::max);
    // This path lays rows out along user-space baselines, so the paragraph is upright here.
    let reach = crate::Reach { rect: block.rect, offset: [dx, dy], width: widest, rows: rows.len(), pitch, upright: true };
    let over = crate::revealed_under_paint(doc, page, block.invisible, reach.bounds(), &ops, at);
    let initial = TextState::initial();
    let drawn_from = if over { &initial } else { after };
    // A line's own baseline (Thai edition): a raised or lowered line is read with its rise in its
    // baseline, and is drawn again from its text matrix with the rise of the state it is given, so
    // the rise comes off here. Taken with it, a superscript part fell back to the line on the
    // next rewrite, and one put back on the line went as far below it.
    // Only a rise apart from the paragraph's own counts: one every part shares is its line (a
    // paste may write one), and taken off it drew the underlines that far below the text.
    let base_rise = block.base_rise(lines);
    let own_baseline = |l: &TextLine| l.origin.baseline - (l.rise() - base_rise);
    let mut baseline = own_baseline(first);
    for (row_index, row) in rows.iter().enumerate() {
        let anchor = block.rows.get(row_index).and_then(|r| r.first()).and_then(|i| lines.get(*i));
        if style.line_spacing.is_none()
            && style.size.is_none()
            && let Some(anchor) = anchor
        {
            baseline = own_baseline(anchor);
        }
        let anchor = anchor.unwrap_or(first);
        if kept.get(row_index).copied().unwrap_or(false) {
            // Kept rows only occur without spacing or size changes, so this is the step below.
            baseline -= source_leading;
            continue;
        }
        if !row.is_empty() && row_index > 0 {
            push_row_break_marker(&mut block_ops, &row_soft, &row_gap, row_index);
        }
        let w = measured.get(row_index).copied().unwrap_or(0.0);
        // The row's own alignment, or the paragraph's.
        let asked = row_lines.get(row_index).and_then(|l| style.aligns.get(*l)).copied().flatten().or(style.align);
        let align = row_align(asked, auto_justify, centered);
        let original_rect = block.rows.get(row_index).and_then(|row| row_rect(row, lines)).unwrap_or(block.rect);
        let own = original_rect[2] - original_rect[0];
        // A width given only as room to lay the row out in (`fit_box`: a new face for selected
        // boxes, Clear formatting) is not a box to fill (Thai edition): a row that still fits its
        // own stays aligned in it, and one that no longer does isn't stretched over the room.
        // Stretched to the room, a Word-justified row ran on over the boxes beside it.
        let room = style.fit_box && asked.is_none();
        let fits = w - trailing.get(row_index).copied().unwrap_or(0.0) <= own + 0.5;
        let in_own = asked.is_none() && (style.width.is_none() || room && fits);
        let left = if in_own { original_rect[0] } else { block.rect[0] };
        let available = if in_own { own } else { width };
        let mut x = left
            + match align {
                crate::added::Align::Center => (available - w) / 2.0,
                crate::added::Align::Right => available - w,
                _ => 0.0,
            };
        // Justified, every row but the paragraph's last (the only one, when there is one) is
        // stretched to its width at the gaps between its words, as the plain path does.
        let last_row = rows.len() > 1 && row_index + 1 == rows.len();
        let justified = align == crate::added::Align::Justify && !last_row && !(room && !fits);
        let gaps = Gaps::of(justified, row, available - (w - trailing.get(row_index).copied().unwrap_or(0.0)));
        let mut pos = 0;
        while pos < row.len() {
            let Some(item) = row.get(pos) else { break };
            let source = lines.get(item.1).unwrap_or(first);
            let end = styled_run_end(row, pos);
            let segment = row.get(pos..end).unwrap_or_default();
            let string: String = segment.iter().map(|c| c.0).collect();
            let m = metrics.get(&item.2).ok_or_else(|| EditError::Invalid("the paragraph font is missing".into()))?;
            let mut state = source.origin.state.clone();
            state.font = Some((item.2.clone(), size_of(source, item.1)));
            asked_look(&mut state, overrides.get(&item.1).copied(), style, source.origin.k);
            if shaped_runs.contains_key(&(row_index, pos)) {
                state.char_spacing = shaped_spacing(source, item.1);
            } else {
                state.scale *= calibration.get(&item.1).copied().unwrap_or(1.0);
            }
            let inverse = Matrix(o.ctm).invert().ok_or_else(|| EditError::Invalid("the paragraph has a singular transform".into()))?;
            let mut tm = Matrix(source.origin.tm).then(&Matrix(source.origin.ctm)).then(&inverse).0;
            let (ax, ay) = back.apply(x - source.origin.x, baseline - own_baseline(source));
            tm[4] += ax;
            tm[5] += ay;
            // Thai edition: bold or italic the family has no face for, drawn by hand.
            if let Some(fake) = fakes.get(&item.1) {
                synthetic_style(&mut state, &mut tm, size_of(source, item.1), fake.drawn(metrics.get(&item.2)));
            }
            let mut segment_width = segment_advances.get(&(row_index, pos)).copied().unwrap_or(0.0);
            // Each run in its own graphics state, restating what its source set inside its text
            // object (`gs`, stroke, line width, `Tr`; #3508/#3509) from the state the rewrite is
            // drawn in: a `gs` has no inverse, so one run's ExtGState would stay for the next.
            block_ops.push(Op::new("q", vec![]));
            block_ops.extend(state.paint_ops(drawn_from, run_ctm));
            if let Some((_, shaped, _)) = shaped_runs.get(&(row_index, pos)) {
                let resource = glyph_resources.get(&(row_index, pos)).ok_or_else(|| EditError::Invalid("shaped font is missing".into()))?;
                let mut properties = Dict::new();
                properties.set(b"ActualText".to_vec(), Object::String(PdfString::text(&string)));
                block_ops.push(Op::new("BDC", vec![Object::name("Span"), Object::Dict(properties)]));
                state.font = Some((resource.clone(), size_of(source, item.1)));
                // One text object for the run: each glyph is placed where shaping put it by a TJ
                // adjustment from where the glyph before it ends (its advance in the embedded
                // font's widths), and raised by the text rise for a mark set above or below
                // (ISO 32000-1 §9.4.3, §9.3.7). Font-program codes are separate from Unicode;
                // ToUnicode and ActualText keep the logical text.
                let size = size_of(source, item.1);
                let per_unit = 1000.0 / size;
                if !per_unit.is_finite() {
                    return Err(EditError::Invalid("the shaped text has no size".into()));
                }
                let shown = fonts
                    .get(resource.as_bytes())
                    .and_then(|f| doc.resolve(f).as_dict().cloned())
                    .map(|d| Metrics::from_dict(doc, &d))
                    .ok_or_else(|| EditError::Invalid("shaped font is missing".into()))?;
                // Spacing is part of each glyph's position. The run still states its character
                // spacing (`Tc`), which every glyph's advance takes in and its adjustment gives
                // back (Thai edition): with none, the spacing was read back as none, and the next
                // edit of the paragraph drew its Thai close again.
                let (char_spacing, word_spacing, rise) = (state.char_spacing, state.word_spacing, state.rise);
                state.word_spacing = 0.0;
                block_ops.push(Op::new("BT", vec![]));
                block_ops.extend(state.ops());
                block_ops.push(Op::new("Tm", tm.iter().map(|v| n(*v)).collect()));
                // `pen`: where the next glyph would start, in thousandths of the font size.
                let (mut pen, mut extra, mut raised) = (0.0, 0.0, rise);
                let mut shown_glyphs: Vec<Object> = Vec::new();
                // The characters drawn so far, for the gaps a justified row is stretched at.
                let mut drawn = pos;
                let gap_extra = gaps.width / (state.scale * source.origin.k).max(1e-9);
                // The spacing after the letter drawn last, given when the next letter starts
                // (Thai edition): a letter's marks are glyphs after it with no text of their own,
                // and given at once, it moved them over the next letter ("ส ว ัส").
                let mut owed = 0.0;
                for (i, glyph) in shaped.glyphs.iter().enumerate() {
                    let count = glyph.text.chars().count();
                    if count > 0 {
                        extra += std::mem::take(&mut owed);
                    }
                    let (before, after) = gaps.around(drawn..drawn + count, pos);
                    extra += before * gap_extra;
                    drawn += count;
                    let target = (glyph.position[0] * size + extra) * per_unit;
                    let glyph_rise = rise + glyph.position[1] * size;
                    if (glyph_rise - raised).abs() > 1e-9 || shown_glyphs.len() >= 4096 {
                        if !shown_glyphs.is_empty() {
                            block_ops.push(Op::new("TJ", vec![Object::Array(std::mem::take(&mut shown_glyphs))]));
                        }
                        if (glyph_rise - raised).abs() > 1e-9 {
                            block_ops.push(Op::new("Ts", vec![n(glyph_rise)]));
                            raised = glyph_rise;
                        }
                    }
                    if (target - pen).abs() > 1e-6 {
                        shown_glyphs.push(n(pen - target));
                    }
                    let code = u16::try_from(i + 1).map_err(|_| EditError::Invalid("shaped glyph limit".into()))?;
                    shown_glyphs.push(Object::String(PdfString::literal(code.to_be_bytes().to_vec())));
                    pen = target + shown.width(u32::from(code)) * 1000.0 + char_spacing * per_unit;
                    owed += char_spacing * count as f64 + word_spacing * glyph.text.matches(' ').count() as f64 + after * gap_extra;
                }
                extra += owed;
                trailing_spacing(&mut shown_glyphs, pen, (shaped.advance * size + extra) * per_unit);
                if !shown_glyphs.is_empty() {
                    block_ops.push(Op::new("TJ", vec![Object::Array(shown_glyphs)]));
                }
                if (raised - rise).abs() > 1e-9 {
                    block_ops.push(Op::new("Ts", vec![n(rise)]));
                }
                block_ops.push(Op::new("ET", vec![]));
                (state.char_spacing, state.word_spacing) = (char_spacing, word_spacing);
                block_ops.push(Op::new("EMC", vec![]));
                segment_width = (shaped.advance * size + extra) * state.scale * source.origin.k;
            } else {
                block_ops.push(Op::new("BT", vec![]));
                block_ops.extend(state.ops());
                block_ops.push(Op::new("Tm", tm.iter().map(|v| n(*v)).collect()));
                let size = size_of(source, item.1);
                let space = spaces.borrow().get(&item.2).copied().unwrap_or_else(|| source_space(doc, &fonts, m));
                let (shown, stretched) = gaps.show(&string, pos, size * state.scale * source.origin.k, |piece| {
                    source_show(m, piece, size, space, state.char_spacing, state.word_spacing)
                })?;
                block_ops.extend(shown);
                segment_width += stretched;
                block_ops.push(Op::new("ET", vec![]));
            }
            // A space reassigned onto a neighbour keeps that neighbour's grouping key, and its
            // own style for the underline. Stroke each run of one underline style separately.
            // A justified row's gap widens the space it is drawn beside, so it is underlined too.
            let widths = gaps.widen(char_advances.get(&(row_index, pos)).cloned().unwrap_or_default(), pos);
            for (style_index, from, to) in
                segment_underline_runs(&widths, segment_width, x, item.1, space_styles.get(row_index).map(Vec::as_slice), pos)
            {
                let source = lines.get(style_index).unwrap_or(first);
                if underlines.get(&style_index).copied().or(style.underline) != Some(true) || to <= from {
                    continue;
                }
                let [r, g, b] = overrides.get(&style_index).and_then(|r| r.color).or(style.color).unwrap_or(source.color);
                let underline_size = size_of(source, style_index) * source.origin.k;
                let (x0, y0) = back.apply(from - o.ctm[4], baseline - o.ctm[5] - underline_size * 0.12);
                let (x1, y1) = back.apply(to - o.ctm[4], baseline - o.ctm[5] - underline_size * 0.12);
                // Tagged, so the next rewrite finds it (Thai edition).
                block_ops.extend(crate::text::underline::tagged(vec![
                    Op::new("RG", vec![n(r), n(g), n(b)]),
                    Op::new("w", vec![n(underline_size * 0.06 / o.ctm[2].hypot(o.ctm[3]).max(1e-6))]),
                    Op::new("m", vec![n(x0), n(y0)]),
                    Op::new("l", vec![n(x1), n(y1)]),
                    Op::new("S", vec![]),
                ]));
            }
            block_ops.push(Op::new("Q", vec![]));
            x += segment_width;
            pos = end;
        }
        baseline -= row_step(style, anchor.size, source_leading);
    }
    push_whole_paragraph_marker(&mut block_ops, marked, "EMC");
    block_ops.push(Op::new("Q", vec![]));
    crate::text::wrap_in_marks(&mut block_ops, block.group, style.frame);
    let on_top = crate::lift_on_top(over, &mut block_ops);
    // The groups this edit leaves drawing nothing go too, and the paragraph takes the place of the
    // one it was drawn in (Thai edition): before, every edit left its shell behind.
    let emptied = if split {
        crate::text::Emptied { removed: std::collections::HashSet::new(), at, space: None }
    } else {
        crate::text::emptied_groups(&ops, &drop, at)
    };
    // Put there, what the text after it expects is already in force: nothing was set between
    // there and where it was, and the group it leaves restored the rest. Written anyway, it
    // stayed behind after every edit.
    if emptied.at == at {
        block_ops.extend(after.ops());
    }
    if split {
        block_ops.insert(0, Op::new("ET", vec![]));
        block_ops.extend(crate::text::reopen_text_object(o.tlm, o.tm, after.font.as_ref().map(|(_, size)| *size), after.scale));
    }
    // A kept source row sits outside `block_ops`. Bound the whole paragraph when a marker is
    // safe. The close is not part of `block_ops`: that vector can end inside a text object
    // when the rewrite splits one, and a kept row's operators come later in the stream.
    let marker = if marked { None } else { paragraph_marker(block, lines, &ops) };
    // A dropped `'` or `"` leaves its line move and spacing, and a dropped show its advance.
    let mut advances = crate::text::dropped_advances(doc, &ops, &res, &drop);
    let split_at = split.then_some(start);
    let left_behind = |i: usize, keep: bool| {
        let mut out = crate::text::dropped_side_effects(&ops, i, keep, split_at);
        out.extend(advances.remove(&i));
        out
    };
    crate::text::in_space(&mut block_ops, emptied.space);
    let data = splice_with_marker(&pieces, &ops, marker, emptied.at, block_ops, (&drop, &emptied.removed), left_behind);
    let contents = rewritten_contents(doc, &streams, data)?;
    res.set(b"Font".to_vec(), Object::Dict(fonts));
    doc.update_dict(p.obj, |d| {
        d.set(b"Contents".to_vec(), contents);
        d.set(b"Resources".to_vec(), Object::Dict(res));
    })?;
    crate::draw_on_top(doc, &p, o.ctm, &on_top)?;
    Ok(LineEdit { substituted })
}

#[cfg(test)]
mod calibration_tests {
    use super::*;

    /// The calibration of each line of a page drawn with `content` (its fonts' own widths).
    fn calibrations(content: &str) -> Vec<(String, f64)> {
        let doc = crate::tests::text_page(content);
        let lines = crate::text::text_lines(&doc, 0).unwrap();
        let page = pdfcraft_model::pages(&doc).remove(0);
        let resources = page.dict.get(b"Resources").and_then(|r| doc.resolve(r).as_dict().cloned()).unwrap_or_default();
        let fonts = resources.get(b"Font").and_then(|f| doc.resolve(f).as_dict().cloned()).unwrap_or_default();
        let metrics: std::collections::BTreeMap<String, Metrics> = fonts
            .iter()
            .filter_map(|(name, f)| doc.dict(f).map(|d| (String::from_utf8_lossy(name).into_owned(), Metrics::from_dict(&doc, &d))))
            .collect();
        let factors = calibration_factors(&lines, &metrics, &BlockStyle::default(), &HashMap::new(), |_, m| source_space(&doc, &fonts, m), |_| true);
        lines.iter().enumerate().map(|(i, l)| (l.text.clone(), factors.get(&i).copied().unwrap_or(1.0))).collect()
    }

    /// Thai edition: a run that is mostly spaces (" , " left by an edit of the words around it) is
    /// not stretched to its drawn width: its spaces are measured at a guess, and stretched by the
    /// difference, it was drawn wider on every edit (×1.5 each time). A word stretched by its `TJ`
    /// gaps still is.
    #[test]
    fn a_run_of_spaces_is_not_stretched_to_its_drawn_width() {
        let spaces = calibrations("BT /F1 12 Tf 72 700 Td [( ) -209 (,) -208 ( )] TJ ET");
        assert_eq!(spaces.len(), 1, "{spaces:?}");
        assert!((spaces[0].1 - 1.0).abs() < 1e-9, "{spaces:?}");
        let word = calibrations("BT /F1 12 Tf 72 700 Td [(Wo) -100 (rd)] TJ ET");
        assert!(word[0].1 > 1.01, "a justified word keeps its stretch: {word:?}");
    }
}

#[cfg(test)]
mod program_cache_tests {
    use super::*;

    /// The faces read for a rewrite are kept for that rewrite only: another document's text,
    /// named alike, never shapes with them.
    #[test]
    fn the_programs_read_are_dropped_when_the_rewrite_ends() {
        let open = || SOURCE_PROGRAMS.with(|c| c.borrow().is_some());
        assert!(!open());
        {
            let _outer = ProgramCache::open();
            assert!(open());
            {
                let _inner = ProgramCache::open();
            }
            assert!(open(), "a rewrite inside another leaves the outer one's open");
        }
        assert!(!open(), "gone with the rewrite");
    }

    /// Thai edition: a font's program is read once a rewrite however many resources ask for it (a
    /// paragraph in several resources of one family read all of the family's programs on the page
    /// again for each), and not kept past the rewrite.
    #[test]
    fn a_fonts_program_is_read_once_a_rewrite() {
        let mut doc = crate::tests::text_page("BT /F1 12 Tf 72 700 Td (a) Tj ET");
        let program = doc.add(Object::Stream(pdfcraft_cos::Stream::flate(Dict::new(), include_bytes!("../../../../assets/fonts/Inter-Regular.ttf"))));
        let descriptor = Dict::from_iter([(b"Type".to_vec(), Object::name("FontDescriptor")), (b"FontFile2".to_vec(), Object::Ref(program))]);
        let font = doc.add(Object::Dict(Dict::from_iter([
            (b"Type".to_vec(), Object::name("Font")),
            (b"Subtype".to_vec(), Object::name("TrueType")),
            (b"BaseFont".to_vec(), Object::name("Inter")),
            (b"FontDescriptor".to_vec(), Object::Dict(descriptor)),
        ])));
        let read = || PROGRAMS_READ.with(std::cell::Cell::get);
        let before = read();
        {
            let _rewrite = ProgramCache::open();
            for _ in 0..3 {
                assert!(embedded_program(&doc, &Object::Ref(font)).is_some_and(|p| !p.is_empty()));
            }
            assert_eq!(read() - before, 1, "read once for the rewrite");
        }
        assert!(SOURCE_SFNTS.with(|c| c.borrow().is_none()), "not kept past it");
        let _next = ProgramCache::open();
        assert!(embedded_program(&doc, &Object::Ref(font)).is_some());
        assert_eq!(read() - before, 2, "the next rewrite reads it again");
    }
}
