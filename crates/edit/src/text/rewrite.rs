use super::blocks::{BlockStyle, TextBlock, paragraph_separator, row_break, wrap};
use super::fallback::{
    Encoder, MAX_TYPE3_GLYPHS, Type3Fallback, Type3Run, drop_unused_fallback_fonts, is_variation_selector, needs_type3, no_japanese_font,
    source_character_advance, source_encodes, source_fallback_runs, source_family, source_program_completes, source_show, source_space, source_width,
    type3_encode, type3_font,
};
use super::interp::{Carry, Origin, TextState, fake_style, interpret, set_fill, synthetic_style};
use super::lines::{
    content_streams, dropped_advances, dropped_side_effects, joined, page_dict, reopen_text_object, rewritten_contents, show_side_effects, splice,
    text_lines,
};
use super::{
    Dict, Document, EditError, HashMap, HashSet, Matrix, Metrics, Object, Op, PdfString, TextLine, TextSession, alignment_frame, group_blocks,
    is_centred, parse, rewrite_changed_words, rewrite_styled_block,
};

/// What replacing a line did.
#[derive(Clone, Debug, PartialEq)]
pub struct LineEdit {
    /// `Some(font)` when the line's font couldn't show the new text and Helvetica was used.
    pub substituted: Option<String>,
}

/// Replace the text of line `line` (an index into [`text_lines`]) on `page` with `text`.
pub fn replace_line(doc: &mut Document, page: usize, line: usize, text: &str) -> Result<LineEdit, EditError> {
    let edit = replace_line_with_limit(doc, page, line, text, MAX_TYPE3_GLYPHS)?;
    drop_unused_fallback_fonts(doc, page);
    Ok(edit)
}

/// Refuses a rewrite that would remove text drawn as a clipping path (`4 Tr` to `7 Tr`). Such
/// glyphs are not ink but a mask, and whatever is painted through them takes their shape.
/// Removing the glyphs removes the mask, and the fill or image behind floods its own rectangle
/// instead -- the artwork is destroyed, in a file that still opens without a warning (#3429).
/// `clear_block` already refuses these for the same reason.
///
/// Every line the rewrite drops is checked, not only the one being replaced: a line's runs need
/// not share a rendering mode (see [`TextLine::clips`]), and [`coincident_ops`] drops a whole
/// overlapping line without regard to its mode -- so a mask could go with text that is ink.
fn refuse_clipping_text(lines: &[TextLine], dropped: &std::collections::HashSet<usize>) -> Result<(), EditError> {
    if lines.iter().any(|l| l.clips && l.ops.iter().any(|op| dropped.contains(op))) {
        return Err(EditError::Invalid("text used as a clipping path cannot be edited: its glyphs mask the artwork behind them".into()));
    }
    Ok(())
}

/// [`replace_line`] with the most unique characters one generated font may hold (tests lower it).
pub(crate) fn replace_line_with_limit(doc: &mut Document, page: usize, line: usize, text: &str, max_glyphs: usize) -> Result<LineEdit, EditError> {
    let text = text.replace(row_break, " ");
    let lines = text_lines(doc, page)?;
    let target = lines.get(line).cloned().ok_or_else(|| EditError::Invalid(format!("page {} has no line {}", page + 1, line + 1)))?;
    target.ensure_editable()?;
    // Copies of the line drawn on the same baseline go with it, so the replacement is all that
    // shows. Which operators go is settled here, before any font is generated, so that a refusal
    // leaves the document untouched.
    let mut drops = coincident_ops(&lines, &[&target]);
    drops.extend(target.ops.iter().copied());
    refuse_clipping_text(&lines, &drops)?;
    let p = page_dict(doc, page)?;
    let mut res = p.dict.get(b"Resources").map(|r| doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
    let mut fonts_res = res.get(b"Font").map(|f| doc.resolve(f)).and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let streams = content_streams(doc, &p.dict)?;
    let pieces = joined(&streams);
    let ops = pieces.parse().ops;
    let first = target.ops.first().copied().filter(|i| *i < ops.len()).ok_or_else(|| EditError::Invalid("the page's content changed".into()))?;
    // A line deleted takes its underlines, and those of the copies going with it (Thai edition):
    // boxes selected together are deleted line by line, and their underlines stayed on the page.
    if text.trim().is_empty() {
        drops.extend(super::underline::indexes(&super::underline::own_underlines(&ops, &lines, &[&target])));
        drops.extend(coincident_underlines(&ops, &lines, &[&target]));
    }
    // The line's own font, when it can show every character.
    let font = fonts_res.get(target.font.as_bytes()).and_then(|f| doc.resolve(f).as_dict().cloned()).map(|d| Metrics::from_dict(doc, &d));
    let visual_indic = font.as_ref().is_some_and(|m| m.visual_order) || target.visual_order;
    let indic_text = if visual_indic { crate::indic::to_visual(&text) } else { text.clone() };
    // Typed in logical order; drawn left to right (right-to-left runs reversed).
    let shown = crate::bidi::to_visual(&indic_text);
    let reused = font.as_ref().filter(|m| source_encodes(m, &shown));
    let mut substituted = None;
    let mut replacement: Vec<Op> = Vec::new();
    // ' and " also move to the next line (and " sets the spacing); keep that.
    replacement.extend(ops.get(first).map(show_side_effects).unwrap_or_default());
    match reused {
        Some(metrics) => replacement.extend(source_show(
            metrics,
            &shown,
            target.origin.state.font.as_ref().map_or(target.size, |(_, size)| *size),
            source_space(doc, &fonts_res, metrics),
            target.origin.state.char_spacing,
            target.origin.state.word_spacing,
        )?),
        None => {
            let fallback_shown = crate::bidi::to_visual(&text);
            if needs_type3(&text) {
                let fallback = type3_font(
                    doc,
                    &mut fonts_res,
                    &text,
                    source_family(&target.base_font),
                    target.bold,
                    target.italic,
                    &target.base_font,
                    max_glyphs,
                )?;
                let runs = type3_encode(&fallback, &fallback_shown)
                    .ok_or_else(|| EditError::Invalid(format!("\"{text}\" can't be shown by the {} fallback", fallback.family)))?;
                let size = font_size_before(&ops, first).unwrap_or(target.size);
                let spacing = target.origin.state.char_spacing;
                for run in runs {
                    replacement.push(Op::new("Tf", vec![Object::name(&run.name), pdfcraft_content::num(size)]));
                    if let Some(tc) = run.spacing {
                        // A variation selector's empty glyph: shown at spacing zero, then the
                        // line's own spacing back, so it adds no advance.
                        replacement.push(Op::new("Tc", vec![pdfcraft_content::num(tc)]));
                        replacement.push(Op::new("Tj", vec![Object::String(PdfString::literal(run.bytes))]));
                        replacement.push(Op::new("Tc", vec![pdfcraft_content::num(spacing)]));
                    } else {
                        replacement.push(Op::new("Tj", vec![Object::String(PdfString::literal(run.bytes))]));
                    }
                }
                replacement.push(Op::new("Tf", vec![Object::name(&target.font), pdfcraft_content::num(size)]));
                substituted = Some(format!("{} Type3", fallback.family));
            } else {
                let win = pdfcraft_fonts::win_ansi(&fallback_shown);
                // WinAnsi turns what it can't show into '?'; refuse rather than print the wrong thing.
                let back: String = win.iter().map(|b| char::from_u32(u32::from(*b)).unwrap_or('?')).collect();
                if fallback_shown.chars().zip(back.chars()).any(|(a, b)| b == '?' && a != '?') {
                    return Err(EditError::Invalid(format!("\"{text}\" has characters neither {} nor Helvetica can show", target.base_font)));
                }
                // The size in text space: the current Tf's size.
                let size = font_size_before(&ops, first).unwrap_or(target.size);
                let family = source_family(&target.base_font);
                let base = family.base_font(target.bold, target.italic);
                let substitute_name = format!("PCEd{}", base.replace('-', ""));
                replacement.push(Op::new("Tf", vec![Object::name(&substitute_name), pdfcraft_content::num(size)]));
                replacement.push(Op::new("Tj", vec![Object::String(PdfString::literal(win))]));
                replacement.push(Op::new("Tf", vec![Object::name(&target.font), pdfcraft_content::num(size)]));
                substituted = Some(base.to_string());
                let mut f = Dict::new();
                f.set(b"Type".to_vec(), Object::name("Font"));
                f.set(b"Subtype".to_vec(), Object::name("Type1"));
                f.set(b"BaseFont".to_vec(), Object::name(base));
                f.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
                fonts_res.set(substitute_name.into_bytes(), Object::Dict(f));
            }
        }
    }
    // Rebuild: the line's first operator becomes the replacement, its others go. Each other
    // dropped `'` or `"` (a later run, or a copy on the same baseline) leaves its line move and
    // spacing behind, as the first one does inside the replacement, and a dropped copy its advance
    // where text after it is placed by that (the line's own runs give way to the replacement's).
    let mut advances = dropped_advances(doc, &ops, &res, &drops);
    for i in &target.ops {
        advances.remove(i);
    }
    let new_data = splice(&pieces, &ops, |i| {
        if i == first {
            return (std::mem::take(&mut replacement), false);
        }
        let keep = !drops.contains(&i);
        let mut insert = dropped_side_effects(&ops, i, keep, None);
        insert.extend(advances.remove(&i));
        (insert, keep)
    });
    let contents = rewritten_contents(doc, &streams, new_data)?;
    let page_ref = p.obj;
    if substituted.is_some() {
        res.set(b"Font".to_vec(), Object::Dict(fonts_res));
    }
    doc.update_dict(page_ref, |d| {
        d.set(b"Contents".to_vec(), contents);
        if substituted.is_some() {
            d.set(b"Resources".to_vec(), Object::Dict(res));
        }
    })?;
    Ok(LineEdit { substituted })
}

/// The size of the last `Tf` before operator `at`.
fn font_size_before(ops: &[Op], at: usize) -> Option<f64> {
    ops[..at].iter().rev().find(|o| o.is("Tf")).and_then(|o| o.num(1))
}

/// Operators of every line that is another drawing of one of `targets` (fake bold, an invisible
/// text layer). A surviving copy would show the old text under the replacement.
///
/// A copy overlaps a target by more than half the smaller box and sits on the same baseline
/// (within the tolerance that joins showing operators onto one line). A neighbouring line can
/// share box area when the leading is tighter than the font's ascent plus descent; its baseline
/// is farther away, so it stays.
pub(crate) fn coincident_ops(lines: &[TextLine], targets: &[&TextLine]) -> std::collections::HashSet<usize> {
    coincident_lines(lines, targets).into_iter().flat_map(|line| line.ops.iter().copied()).collect()
}

/// The lines of `lines` that [`coincident_ops`] drops with `targets`.
pub(crate) fn coincident_lines<'a>(lines: &'a [TextLine], targets: &[&TextLine]) -> Vec<&'a TextLine> {
    let area = |r: [f64; 4]| ((r[2] - r[0]) * (r[3] - r[1])).max(0.0);
    lines
        .iter()
        .filter(|line| {
            targets.iter().any(|target| {
                let same_text =
                    line.text.trim() == target.text.trim() || (line.origin.state.render_mode == 3) != (target.origin.state.render_mode == 3);
                same_text && overlaps_half(line.rect, target.rect, area) && on_same_baseline(line, target)
            })
        })
        .collect()
}

/// The underlines (Thai edition) of the copies drawn over `targets` that go with them
/// ([`coincident_lines`]): a copy's text went, its underlines stayed behind on the page, where
/// nothing owned them any more and they couldn't be selected or deleted.
pub(crate) fn coincident_underlines(ops: &[pdfcraft_content::Op], lines: &[TextLine], targets: &[&TextLine]) -> Vec<usize> {
    let copies = coincident_lines(lines, targets);
    super::underline::indexes(&super::underline::own_underlines(ops, lines, &copies)).collect()
}

fn overlaps_half(a: [f64; 4], b: [f64; 4], area: impl Fn([f64; 4]) -> f64) -> bool {
    let ix = (b[2].min(a[2]) - b[0].max(a[0])).max(0.0);
    let iy = (b[3].min(a[3]) - b[1].max(a[1])).max(0.0);
    let small = area(b).min(area(a));
    small > 0.0 && ix * iy / small > 0.5
}

/// Perpendicular distance between baselines, in user space. Horizontal text compares height;
/// turned text compares the distance across the writing direction.
fn on_same_baseline(line: &TextLine, target: &TextLine) -> bool {
    let (dir, target_dir) = (line.direction(), target.direction());
    let same_dir = (dir.0 - target_dir.0).abs() < 1e-3 && (dir.1 - target_dir.1).abs() < 1e-3;
    let same_size = line.size.min(target.size) >= line.size.max(target.size) * 0.8;
    let angle = target.rotation().to_radians();
    let (sin, cos) = if angle.is_finite() { angle.sin_cos() } else { (0.0, 1.0) };
    let dx = line.origin.x - target.origin.x;
    let dy = line.origin.baseline - target.origin.baseline;
    let offset = dx.mul_add(-sin, dy * cos).abs();
    let size = line.size.min(target.size).max(1.0);
    same_dir && same_size && offset.is_finite() && offset < size * 0.3
}

/// Rewrite paragraph `block` with new text (or its own) and formatting, rewrapped to its width.
pub fn rewrite_block(doc: &mut Document, page: usize, block: usize, text: Option<&str>, style: &BlockStyle) -> Result<LineEdit, EditError> {
    let edit = rewrite_block_with_limit(doc, page, block, text, style, MAX_TYPE3_GLYPHS)?;
    drop_unused_fallback_fonts(doc, page);
    Ok(edit)
}

/// [`rewrite_block`] with the page's lines as just read from `doc` ([`text_lines`]), for a caller
/// that has read them already (Thai edition; see [`TextSession::open_with_lines`]).
pub fn rewrite_block_with_lines(
    doc: &mut Document,
    page: usize,
    block: usize,
    lines: Vec<TextLine>,
    text: Option<&str>,
    style: &BlockStyle,
) -> Result<LineEdit, EditError> {
    let edit = TextSession::open_with_lines(doc, page, block, lines)?.commit_with_limit(doc, text, style, MAX_TYPE3_GLYPHS)?;
    drop_unused_fallback_fonts(doc, page);
    Ok(edit)
}

/// [`rewrite_block`] with the most unique characters one generated font may hold (tests lower it).
pub(crate) fn rewrite_block_with_limit(
    doc: &mut Document,
    page: usize,
    block: usize,
    text: Option<&str>,
    style: &BlockStyle,
    max_glyphs: usize,
) -> Result<LineEdit, EditError> {
    TextSession::open(doc, page, block)?.commit_with_limit(doc, text, style, max_glyphs)
}

/// Thai edition: `style` with the box the paragraph keeps (`BlockStyle::frame`). A width or a
/// height asked for gives it a box of its own; one it had stays, and its text wraps at its width.
/// A paragraph with neither keeps the box its text makes.
pub(crate) fn boxed_style(b: &TextBlock, lines: &[TextLine], style: &BlockStyle) -> BlockStyle {
    let mut style = style.clone();
    if style.fit_box {
        style.frame = None;
        return style;
    }
    let had = b.frame.map(|f| [f[2] - f[0], f[3] - f[1]]);
    // The room left of the text it had (Thai edition): its box's left edge out past the text.
    let room = b.frame.map_or(0.0, |f| (b.rect[0] - f[0]).max(0.0));
    // Where its text sits in the box: as asked, else as it was written (0 left, 1 centred, 2 right,
    // 3 justified: at its left, as left-aligned text is laid out).
    let was = b.lines.iter().filter_map(|i| lines.get(*i)).find_map(|l| l.boxed).map_or(0.0, |f| f[2]);
    let justify = Some(crate::added::Align::Justify);
    let justified = style.align == justify || (style.align.is_none() && was >= 2.5);
    let was = if was >= 2.5 { 0.0 } else { was };
    // Justified text keeps a box even when it had none, so the next edit remembers it.
    if style.width.is_none() && style.height.is_none() && style.left_room.is_none() && had.is_none() && style.align != justify {
        return style;
    }
    let w = style.width.or(had.map(|h| h[0])).unwrap_or(b.rect[2] - b.rect[0]);
    // The height its box was given, not the box as read (never smaller than its text, Thai
    // edition): kept as the height, a box its text had grown stayed that tall when the text got
    // shorter again, and the content below it could never come back up.
    let given = b.lines.iter().filter_map(|i| lines.get(*i)).find_map(|l| l.boxed).map(|f| f[1]);
    let h = style.height.or(given).unwrap_or(0.0).max(0.0);
    let a = match style.align {
        Some(crate::added::Align::Center) => 1.0,
        Some(crate::added::Align::Right) => 2.0,
        Some(_) => 0.0,
        None => was,
    };
    // Left-aligned text keeps the room left of it; the rest of the box is where it wraps. Aligned
    // left when asked, it goes to the box's left edge.
    let asked_left = matches!(style.align, Some(crate::added::Align::Left | crate::added::Align::Justify));
    let x = match () {
        _ if a >= 0.5 => 0.0,
        _ if asked_left && style.left_room.is_none() => 0.0,
        _ => style.left_room.unwrap_or(room).clamp(0.0, (w - 1.0).max(0.0)),
    };
    style.width = Some(w - x);
    // Its alignment in the box stays when nothing else is asked.
    if style.align.is_none() && a >= 0.5 {
        style.align = Some(if a >= 1.5 { crate::added::Align::Right } else { crate::added::Align::Center });
    }
    // Justified stays justified when nothing else is asked, a colour or a font changed say.
    if justified {
        style.align = justify;
    }
    // Centred or right-aligned text is laid out across the whole box: from its left edge, not the
    // text's (which is the room further right).
    // The box's left edge just dragged counts as its room (Thai edition): centred text in a box
    // widened to the left was laid out from the text's own left and jumped right.
    let room_now = if a >= 0.5 { style.left_room.unwrap_or(room) } else { room };
    if (a >= 0.5 || (asked_left && style.left_room.is_none())) && room_now > 0.0 {
        let [dx, dy] = style.offset.unwrap_or([0.0, 0.0]);
        style.offset = Some([dx - room_now, dy]);
    }
    style.frame = (w.is_finite() && w > 0.0 && h.is_finite()).then_some([w, h, if justified { 3.0 } else { a }, x]);
    style
}

struct RewriteDispatch {
    upright: bool,
    use_styled_path: bool,
}

fn choose_rewrite_path(
    doc: &Document,
    fonts: &Dict,
    block: &TextBlock,
    members: &[&TextLine],
    first: &TextLine,
    text: Option<&str>,
    style: &BlockStyle,
) -> Result<RewriteDispatch, EditError> {
    let registered_face = fonts.iter().any(|(name, _)| name.starts_with(b"PCFull"));
    // Hebrew is written back in drawing order by the single-style path. Styled regions do not
    // reorder right-to-left runs.
    let hebrew = text.unwrap_or(&block.text).chars().any(crate::bidi::is_hebrew);
    if hebrew && (!style.ranges.is_empty() || style.resource.is_some()) {
        return Err(EditError::Invalid(
            "formatting part of right-to-left (Hebrew) text, or choosing a document font for it, isn't supported yet".into(),
        ));
    }
    // Turned text is rewritten in its own text space by the single-style path. Styled layout uses
    // page x-coordinates and cannot safely apply those operations to rotated runs.
    let upright = members.iter().all(|line| line.upright());
    if !upright && (!style.ranges.is_empty() || style.resource.is_some()) {
        return Err(EditError::Invalid("formatting part of turned text, or choosing a document font for it, isn't supported yet".into()));
    }
    let visual_indic = members.iter().any(|line| line.visual_order);
    // Thai that none of the paragraph's fonts can show is drawn shaped by the single-style path
    // below, each letter with its marks; the styled path places one character at a time. So is
    // Thai the paragraph's fonts can encode but not shape (an embedded subset without a usable
    // character map): the styled path would refuse it ("complex text needs the complete source
    // TrueType/OpenType face") (Thai edition).
    let thai_fallback = style.ranges.is_empty() && style.resource.is_none() && {
        let draft = text.unwrap_or(&block.text);
        draft.chars().any(super::fallback::is_thai) && {
            let own: Vec<Metrics> = members
                .iter()
                .filter_map(|line| fonts.get(line.font.as_bytes()).and_then(|f| doc.resolve(f).as_dict().cloned()))
                .map(|d| Metrics::from_dict(doc, &d))
                .collect();
            let unencodable = draft.chars().filter(|c| !c.is_whitespace()).any(|c| !own.iter().any(|m| m.encode(&c.to_string()).is_some()));
            let flat = draft.replace(['\n', '\r'], " ");
            unencodable || !members.iter().any(|line| super::regions::source_shapes(doc, fonts, &line.font, &flat))
        }
    };
    let has_special_text = text.is_some_and(|draft| {
        draft.contains(row_break)
            || pdfcraft_fonts::source_shaping::required(draft)
            || !pdfcraft_fonts::embedding::matching_faces(&block.base_font).is_empty()
    });
    let has_multiple_runs = block.rows.iter().any(|row| row.len() > 1)
        || members.iter().any(|line| line.font != first.font || line.size != first.size || line.color != first.color);
    let source_requires_styled_path =
        has_special_text || registered_face || text.is_some_and(|draft| source_program_completes(doc, fonts, first, draft)) || has_multiple_runs;
    let explicit_styled_text = !style.ranges.is_empty() || style.resource.is_some();
    // Thai edition: parts in their own colours or sizes keep them when the face changes. The
    // single-style path draws the whole paragraph in its first part's (a font chosen for a
    // paragraph with an orange word turned all of it orange). Not an OCR phrase, whose words' sizes
    // are guesses it is redrawn in one size of (#3313).
    let parts_keep_their_look = !block.invisible
        && ((style.color.is_none() && members.iter().any(|line| line.color != first.color))
            || (style.size.is_none() && members.iter().any(|line| line.size != first.size))
            // So do parts in bold or italic, or in another font, when the paragraph's face isn't
            // being changed (Thai edition): a letter typed into Thai with a bold word in it
            // redrew all of it in one face, the bold gone.
            || (!face_changes_asked(style)
                && members.iter().any(|line| {
                    line.bold != first.bold
                        || line.italic != first.italic
                        || super::fallback::strip_subset_tag(&line.base_font) != super::fallback::strip_subset_tag(&first.base_font)
                })));
    let face_changes = face_changes_asked(style);
    Ok(RewriteDispatch {
        upright,
        use_styled_path: upright
            && !hebrew
            && !visual_indic
            && ((!thai_fallback && (explicit_styled_text || (source_requires_styled_path && !face_changes)))
                || ((face_changes || thai_fallback) && parts_keep_their_look)),
    })
}

/// Whether `style` sets the whole paragraph's face: a family, or bold for all of it.
fn face_changes_asked(style: &BlockStyle) -> bool {
    style.family.is_some() || style.bold.is_some()
}

/// How far right of the paragraph's other rows its first row starts, in points (Thai edition): a
/// first-line indent, kept for the first row alone. Zero for one row, turned text, a paragraph
/// moved or aligned, or rows that start alike.
fn first_row_indent(b: &TextBlock, lines: &[TextLine], upright: bool, style: &BlockStyle) -> f64 {
    if !upright || b.rows.len() < 2 || style.align.is_some() || style.offset.is_some() || style.width.is_some() {
        return 0.0;
    }
    let left = |row: &Vec<usize>| row.iter().filter_map(|&i| lines.get(i)).map(|l| l.rect[0].min(l.rect[2])).fold(f64::INFINITY, f64::min);
    let Some(first) = b.rows.first().map(left) else { return 0.0 };
    let rest = b.rows.iter().skip(1).map(left).fold(f64::INFINITY, f64::min);
    let indent = first - rest;
    if indent.is_finite() && indent > 1.0 { indent } else { 0.0 }
}

/// The paragraph's text for writing back: explicit line breaks stay (#1443), and so does each typed
/// U+0020 space: a run of them is not folded into one (#4199, #3797). Every [`row_break`] is a break
/// too; other white space is written as one space.
fn paragraph_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| match c {
            c if row_break(c) => '\n',
            c if paragraph_separator(c) => ' ',
            c => c,
        })
        .collect()
}

/// Where a paragraph sits on its page, for choosing the width it is laid out in.
struct ParaGeometry {
    rect: [f64; 4],
    frame: [f64; 4],
    crop: [f64; 4],
    upright: bool,
    /// The text-to-user scale.
    k: f64,
    /// The size in text space.
    size: f64,
    /// The requested horizontal move, in points.
    dx: f64,
    single_line: bool,
    anchored_right: bool,
    centred: bool,
}

impl ParaGeometry {
    /// A paragraph keeps its width (or takes the one asked for); a single line grows to the right
    /// (to the left when right-to-left), up to the page's margin.
    fn width(&self, requested: Option<f64>) -> Result<f64, EditError> {
        let [left, _, right, _] = self.rect;
        let own = (right - left).max(self.size * self.k);
        let width = match requested {
            // Capped at the largest page PDF allows (14 400 pt), even for text set larger than that
            // (`clamp` panics when its minimum is the larger, or NaN).
            Some(w) if w.is_finite() => w.clamp((self.size * self.k).min(14_400.0), 14_400.0),
            Some(_) => return Err(EditError::Invalid("the paragraph's width must be a number".into())),
            // Turned text: the page's margins are along another axis. A single line grows (below).
            None if !self.upright => (self.frame[2] - self.frame[0]).max(self.size * self.k),
            None if self.anchored_right => own.max(right + self.dx - (self.crop[0] + 36.0)),
            // A centred line is not stretched to the margin: its own box is the frame it is centred in.
            None if self.single_line && !self.centred => own.max(self.crop[2] - 36.0 - (left + self.dx)),
            None => own,
        };
        if width.is_finite() { Ok(width) } else { Err(EditError::Invalid("the paragraph's width must be a number".into())) }
    }
}

/// How far a baseline starting at `origin` and running along `direction` goes before it is 36 pt
/// from the page edge `low` or `high`.
fn margin_reach(origin: f64, direction: f64, low: f64, high: f64) -> f64 {
    if direction > 1e-6 {
        (high - 36.0 - origin) / direction
    } else if direction < -1e-6 {
        (low + 36.0 - origin) / direction
    } else {
        f64::INFINITY
    }
}

/// A turned single line grows to fit, up to where its baseline reaches the page's margin.
fn turned_line_width(first: &TextLine, crop: [f64; 4], offset: [f64; 2], width: f64, text: &str, advance: &Advance<'_>) -> f64 {
    let (x0, y0) = (first.origin.x + offset[0], first.origin.baseline + offset[1]);
    let (ux, uy) = first.direction();
    let tx = margin_reach(x0, ux, crop[0], crop[2]);
    let ty = margin_reach(y0, uy, crop[1], crop[3]);
    let cap = width.max(tx.min(ty)).min(14_400.0);
    text.split('\n').map(|line| advance.of(line)).fold(width, f64::max).min(cap)
}

/// The widths of the paragraph's text in the font it will be written in, in user space.
struct Advance<'a> {
    partial_advances: &'a HashMap<char, Option<f64>>,
    /// The source font, when its glyphs are reused.
    source: Option<&'a Metrics>,
    type3: Option<&'a Type3Fallback>,
    family: crate::added::Family,
    bold: bool,
    italic: bool,
    size: f64,
    space: f64,
    char_spacing: f64,
    word_spacing: f64,
    scale: f64,
    k: f64,
}

impl Advance<'_> {
    fn of(&self, s: &str) -> f64 {
        // A variation selector draws nothing and adds no spacing: it takes no room.
        let extra = s.chars().filter(|ch| !is_variation_selector(*ch)).count() as f64 * self.char_spacing;
        let t = match (self.source, self.type3) {
            (Some(m), _) => {
                let visual_s = if m.visual_order { crate::indic::to_visual(s) } else { s.to_owned() };
                source_width(m, &visual_s, self.size, self.space, self.char_spacing, self.word_spacing)
            }
            (None, Some(fallback)) if let Some(shaped) = &fallback.shaped => shaped.width(s, self.size, self.char_spacing),
            (None, Some(fallback)) => {
                // Each character's count in `s`, from one pass over `s`.
                let mut counts: HashMap<char, usize> = HashMap::new();
                let mut source_advance = 0.0;
                let mut fallback_count = 0usize;
                for c in s.chars() {
                    // The selector is emitted with zero spacing, so it cannot widen the line.
                    if is_variation_selector(c) {
                        continue;
                    }
                    if let Some(width) = self.partial_advances.get(&c).copied().flatten() {
                        source_advance += width;
                    } else {
                        let count = counts.entry(c).or_insert(0);
                        *count = count.saturating_add(1);
                        fallback_count = fallback_count.saturating_add(1);
                    }
                }
                source_advance
                    + fallback.widths.iter().map(|(ch, width)| counts.get(ch).copied().unwrap_or(0) as f64 * width * self.size).sum::<f64>()
                    + fallback_count as f64 * self.char_spacing
            }
            (None, None) => self.family.std14(self.bold, self.italic).text_width(s, self.size) + extra,
        };
        t * self.scale * self.k
    }
}

/// The font a rewritten paragraph is shown in, and how its text is encoded.
struct FontChoice {
    show_font: String,
    encode: Encoder,
    /// The stand-in face to tell the caller about.
    substituted: Option<String>,
}

/// What [`choose_font`] needs to know about the paragraph.
struct FontInputs<'a> {
    /// The source font, when its glyphs are reused.
    source: Option<&'a Metrics>,
    type3: Option<&'a Type3Fallback>,
    font_name: &'a str,
    flat: &'a str,
    source_base_font: &'a str,
    family: crate::added::Family,
    bold: bool,
    italic: bool,
    family_requested: bool,
}

fn choose_font(inputs: &FontInputs<'_>, fonts_res: &mut Dict) -> Result<FontChoice, EditError> {
    if let Some(m) = inputs.source.cloned() {
        let name = inputs.font_name.to_owned();
        return Ok(FontChoice {
            show_font: name.clone(),
            encode: Box::new(move |s: &str| m.encode(s).map(|bytes| vec![Type3Run { name: name.clone(), bytes, spacing: None }])),
            substituted: None,
        });
    }
    if let Some(fallback) = inputs.type3.cloned() {
        let substituted = Some(format!("{} Type3", fallback.family));
        let first = fallback.names.first().cloned().ok_or_else(no_japanese_font)?;
        return Ok(FontChoice { show_font: first, encode: Box::new(move |s: &str| type3_encode(&fallback, s)), substituted });
    }
    let flat = inputs.flat;
    let win = pdfcraft_fonts::win_ansi(flat);
    let back: String = win.iter().map(|c| char::from_u32(u32::from(*c)).unwrap_or('?')).collect();
    let base = inputs.family.base_font(inputs.bold, inputs.italic);
    if flat.chars().zip(back.chars()).any(|(a, c)| c == '?' && a != '?') {
        return Err(EditError::Invalid(format!("\"{flat}\" has characters neither {} nor {base} can show", inputs.source_base_font)));
    }
    let mut f = Dict::new();
    f.set(b"Type".to_vec(), Object::name("Font"));
    f.set(b"Subtype".to_vec(), Object::name("Type1"));
    f.set(b"BaseFont".to_vec(), Object::name(base));
    f.set(b"Encoding".to_vec(), Object::name("WinAnsiEncoding"));
    // Named after its face, as the line and region rewrites name theirs: one name for every
    // stand-in would repoint the paragraphs set in an earlier one at this face (#4280).
    let name = format!("PCEd{}", base.replace('-', ""));
    fonts_res.set(name.clone().into_bytes(), Object::Dict(f));
    let substituted = (!inputs.family_requested).then(|| base.to_string());
    let shown = name.clone();
    Ok(FontChoice {
        show_font: name,
        encode: Box::new(move |s: &str| Some(vec![Type3Run { name: shown.clone(), bytes: pdfcraft_fonts::win_ansi(s), spacing: None }])),
        substituted,
    })
}

/// The paragraph's move in the space it is drawn in: the move is in page space, so it is taken
/// back through the CTM's linear part. Checked before the fallback fonts are written: a refused
/// paragraph leaves the document as it was.
fn drawn_movement(ctm: [f64; 6], dx: f64, dy: f64) -> Result<Option<(f64, f64)>, EditError> {
    if dx == 0.0 && dy == 0.0 {
        return Ok(None);
    }
    let back = Matrix([ctm[0], ctm[1], ctm[2], ctm[3], 0.0, 0.0])
        .invert()
        .ok_or_else(|| EditError::Invalid("the paragraph is drawn in a space it can't be moved in".into()))?;
    Ok(Some(back.apply(dx, dy)))
}

/// The paragraph's first text matrix, taken from where its text starts to where it is written.
fn emit_text_matrix(first: &Origin, emit: &Origin) -> Result<[f64; 6], EditError> {
    if first.ctm == emit.ctm {
        return Ok(first.tm);
    }
    let emit_inv = Matrix(emit.ctm).invert().ok_or_else(|| EditError::Invalid("the paragraph has a singular transform".into()))?;
    Ok(Matrix(first.tm).then(&Matrix(first.ctm)).then(&emit_inv).0)
}

/// Whether an OCR phrase (`phrase`, its size) is drawn in a face chosen for it (Thai edition: an
/// OCR row made visible, which is then sized to the scan's width).
fn chosen_face(phrase: Option<f64>, style: &BlockStyle) -> bool {
    phrase.is_some() && (style.family.is_some() || style.resource.is_some())
}

/// Where text kept from `old` is in `new` (Thai edition): what they start and end with alike, and
/// the change between. A single edit, as typing makes, is told exactly; anything else keeps the
/// letters on either side of all the changes in place.
struct Moved {
    /// How many bytes they start with alike, and end with alike.
    same_start: usize,
    same_end: usize,
    old_len: usize,
    new_len: usize,
}

impl Moved {
    fn between(old: &str, new: &str) -> Self {
        let same_start = old.char_indices().zip(new.chars()).take_while(|((_, a), b)| a == b).map(|((_, a), _)| a.len_utf8()).sum::<usize>();
        let room = old.len().min(new.len()) - same_start;
        let mut same_end = 0;
        for (a, b) in old.chars().rev().zip(new.chars().rev()) {
            if a != b || same_end + a.len_utf8() > room {
                break;
            }
            same_end += a.len_utf8();
        }
        Moved { same_start, same_end, old_len: old.len(), new_len: new.len() }
    }

    /// Where the old text's changed part ends, and the new text's.
    fn tails(&self) -> (usize, usize) {
        (self.old_len - self.same_end, self.new_len - self.same_end)
    }

    /// Where a part starting at byte `at` of the old text starts in the new one. Letters typed
    /// right before it are not its own; when its first letters went, it starts at the next kept.
    fn start(&self, at: usize) -> usize {
        let (old_tail, new_tail) = self.tails();
        if at < self.same_start {
            at
        } else if at >= old_tail {
            at - old_tail + new_tail
        } else {
            new_tail
        }
    }

    /// Where a part ending at byte `at` of the old text ends in the new one. Letters typed right
    /// after it are its own, as a letter typed takes the look of the one before it; when its last
    /// letters went, it ends at the last kept.
    fn end(&self, at: usize) -> usize {
        let (old_tail, new_tail) = self.tails();
        if at < self.same_start {
            at
        } else if at >= old_tail {
            at - old_tail + new_tail
        } else {
            self.same_start
        }
    }
}

/// Keeps the underline of `part` (letters that had one) among the `ranges` asked for (Thai
/// edition). A range over it is split at its edges: only its letters inside `part` keep the
/// underline. The letters of `part` that no range covers get a range of their own. Before, a range
/// reaching past the part underlined all of it, and the part's letters outside the range lost
/// theirs: making "hij" bigger, with only "ij" underlined, underlined "h" too.
fn keep_underline(ranges: &mut Vec<crate::RangeStyle>, part: std::ops::Range<usize>) {
    let mut out: Vec<crate::RangeStyle> = Vec::with_capacity(ranges.len() + 2);
    for r in ranges.drain(..) {
        let (from, to) = (r.range.start.max(part.start), r.range.end.min(part.end));
        if from >= to || r.underline.is_some() {
            out.push(r);
            continue;
        }
        for (range, underline) in [(r.range.start..from, None), (from..to, Some(true)), (to..r.range.end, None)] {
            if range.start < range.end {
                out.push(crate::RangeStyle { range, underline, ..r.clone() });
            }
        }
    }
    let mut covered: Vec<std::ops::Range<usize>> = out.iter().map(|r| r.range.clone()).filter(|r| r.start < part.end && part.start < r.end).collect();
    covered.sort_by_key(|r| r.start);
    let mut at = part.start;
    let mut gaps = Vec::new();
    for c in covered {
        if c.start > at {
            gaps.push(at..c.start.min(part.end));
        }
        at = at.max(c.end);
    }
    if at < part.end {
        gaps.push(at..part.end);
    }
    out.extend(gaps.into_iter().map(|range| crate::RangeStyle {
        range,
        family: None,
        resource: None,
        size: None,
        color: None,
        underline: Some(true),
        char_spacing: None,
        scale: None,
        rise: None,
    }));
    *ranges = out;
}

/// `tm` with its x axis as long as its y axis, its direction and origin kept (Thai edition): an
/// OCR phrase's first word is stretched across to its box (English words of the Thai layer), and
/// letters drawn in that matrix came out squeezed or stretched with it, and a width asked for in
/// Format text started from that stretch, not from the letters' own 100%.
fn upright_matrix(tm: [f64; 6]) -> [f64; 6] {
    let (across, up) = (tm[0].hypot(tm[1]), super::interp::upright_height(&tm));
    if !(across > 1e-9 && up.is_finite() && up > 1e-9) {
        return tm;
    }
    let k = up / across;
    [tm[0] * k, tm[1] * k, tm[2], tm[3], tm[4], tm[5]]
}

/// Line spacing in text space: the paragraph's own (scaled with the size), or 1.2 × the size.
struct LeadScale {
    k: f64,
    size: f64,
    old_size: f64,
    leading: f64,
}

fn line_lead(block: &TextBlock, lines: &[TextLine], style: &BlockStyle, scale: &LeadScale) -> f64 {
    if let Some(m) = style.line_spacing {
        return scale.size * m.clamp(0.5, 5.0);
    }
    // From the first two rows (a row may hold several runs).
    let rows = block.rows.first().zip(block.rows.get(1)).and_then(|(upper, lower)| upper.first().zip(lower.first()));
    if let Some((upper, lower)) = rows.and_then(|(upper, lower)| lines.get(*upper).zip(lines.get(*lower))) {
        return (upper.frame_origin().1 - lower.frame_origin().1) / scale.k * scale.size / scale.old_size;
    }
    if scale.leading > 0.0 { scale.leading } else { scale.size * 1.2 }
}

/// How far below the one before it each of `wrapped` goes, in text space (Thai edition; the first
/// goes nowhere). A letter's paragraphs grouped into one block stand further apart than the rows
/// of one of them, and `lead` is only the distance between the first two rows: written with it, a
/// change of one letter moved every row after them. Each line of `draft` keeps the distance it had
/// to the row before it, a line typed in takes that of the line it follows, and a row wrapped off
/// a line goes as close as the block's closest rows. Evenly spaced rows, a line spacing asked for
/// and a rewrite without a draft keep `lead`.
fn row_leads(
    block: &TextBlock,
    lines: &[TextLine],
    style: &BlockStyle,
    scale: &LeadScale,
    draft: Option<&str>,
    wrapped: &[(String, bool, usize)],
    lead: f64,
) -> Vec<f64> {
    let even = || wrapped.iter().enumerate().map(|(i, _)| if i == 0 { 0.0 } else { lead }).collect::<Vec<_>>();
    let Some(draft) = draft.filter(|_| style.line_spacing.is_none()) else { return even() };
    let across: Vec<f64> = block.rows.iter().filter_map(|row| row.first().and_then(|i| lines.get(*i))).map(|l| l.frame_origin().1).collect();
    let gaps: Vec<f64> = across.windows(2).map(|w| (w[0] - w[1]) / scale.k * scale.size / scale.old_size).collect();
    let (least, most) = gaps.iter().fold((f64::INFINITY, 0.0_f64), |(a, b), g| (a.min(*g), b.max(*g)));
    let sound = across.len() == block.rows.len() && gaps.iter().all(|g| g.is_finite() && *g > 0.0);
    if !sound || gaps.len() < 2 || most - least <= most * 0.02 {
        return even();
    }
    // Which line of the text each row is on, and so the distance above each line's first row.
    let mut above: HashMap<usize, f64> = HashMap::new();
    let mut seen = HashSet::new();
    for (r, row) in block.rows.iter().enumerate() {
        let start = block.spans.iter().filter(|(_, i)| row.contains(i)).map(|(range, _)| range.start).min();
        let Some(before) = start.and_then(|at| block.editor_text.get(..at)) else { return even() };
        let line = before.matches('\n').count();
        if seen.insert(line)
            && let Some(gap) = r.checked_sub(1).and_then(|g| gaps.get(g))
        {
            above.insert(line, *gap);
        }
    }
    let close = gaps.iter().copied().filter(|g| *g >= scale.size * 0.9).fold(f64::INFINITY, f64::min);
    let close = if close.is_finite() { close } else { lead };
    // The draft's lines beside the ones they were: the same at both ends, in order between them.
    let draft = paragraph_text(draft);
    let (old, new): (Vec<&str>, Vec<&str>) = (block.editor_text.split('\n').collect(), draft.split('\n').collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old.iter().rev().zip(new.iter().rev()).take(old.len().min(new.len()) - head).take_while(|(a, b)| a == b).count();
    let mut leads = Vec::with_capacity(wrapped.len());
    let (mut line, mut hard) = (0usize, lead);
    for (i, (_, soft, _)) in wrapped.iter().enumerate() {
        if i == 0 {
            leads.push(0.0);
        } else if *soft {
            leads.push(close);
        } else {
            line = line.saturating_add(1);
            let was = if line >= new.len().saturating_sub(tail) {
                (line + old.len()).checked_sub(new.len())
            } else {
                Some(line).filter(|l| *l < old.len() - tail)
            };
            hard = was.and_then(|l| above.get(&l)).copied().unwrap_or(hard);
            leads.push(hard);
        }
    }
    leads
}

/// The stroking twin of a fill colour operator.
fn stroke_twin(fill: &Op) -> Op {
    let name = match fill.op.as_slice() {
        b"g" => "G",
        b"rg" => "RG",
        b"k" => "K",
        b"cs" => "CS",
        b"sc" => "SC",
        _ => "SCN",
    };
    Op::new(name, fill.operands.clone())
}

/// Underlines in text space (the paragraph's text matrix), in its fill colour.
fn underline_ops(fill: &[Op], tm: &[f64; 6], size: f64, underlines: &[(f64, f64, f64)]) -> Vec<Op> {
    let n = pdfcraft_content::num;
    let mut ops = vec![Op::new("q", vec![]), Op::new("cm", tm.iter().map(|v| n(*v)).collect())];
    ops.extend(fill.iter().map(stroke_twin));
    ops.push(Op::new("w", vec![n(size * 0.06)]));
    for (x0, x1, y) in underlines {
        ops.push(Op::new("m", vec![n(*x0), n(*y)]));
        ops.push(Op::new("l", vec![n(*x1), n(*y)]));
    }
    ops.push(Op::new("S", vec![]));
    ops.push(Op::new("Q", vec![]));
    ops
}

/// Alignment: each line's offset from the left edge.
struct Alignment {
    width: f64,
    k: f64,
    anchored_right: bool,
    right_edge: f64,
    rtl: bool,
}

impl Alignment {
    /// `visible` is the width the line is aligned on, in user space, and `align` its row's
    /// alignment; the offset is in text space.
    fn offset(&self, visible: f64, align: Option<crate::added::Align>) -> f64 {
        let free = (self.width - visible).max(0.0) / self.k;
        match align {
            Some(crate::added::Align::Center) => free / 2.0,
            // A right-to-left line anchored at its right edge may start left of the old box.
            Some(crate::added::Align::Right) if self.anchored_right => (self.right_edge - visible) / self.k,
            Some(crate::added::Align::Right) => free,
            // A justified right-to-left paragraph ends its last line at the right edge.
            Some(crate::added::Align::Justify) if self.rtl => free,
            _ => 0.0,
        }
    }
}

/// Everything the wrapped lines of one paragraph are written with.
struct LineWriter<'a> {
    source_name: &'a str,
    partial_chars: Option<&'a HashSet<char>>,
    advance: &'a Advance<'a>,
    alignment: Alignment,
    encode: &'a Encoder,
    source: Option<&'a Metrics>,
    /// The paragraph's alignment, and the rows aligned on their own ([`BlockStyle::aligns`]).
    align: Option<crate::added::Align>,
    aligns: &'a [Option<crate::added::Align>],
    /// Whether `Tw` reaches every shown space.
    word_spacing_reaches_spaces: bool,
    width: f64,
    scale: f64,
    k: f64,
    size: f64,
    space: f64,
    char_spacing: f64,
    /// How far below the one before it each row goes ([`row_leads`]).
    leads: Vec<f64>,
    /// How far right of the rows after it the paragraph's first row starts, in text space (Thai
    /// edition): a first-line indent, which the rows after it don't take.
    indent: f64,
    /// How far the text matrix leans (Thai edition: a fake italic, [`synthetic_style`]): a
    /// move down a row would carry the next row left by as much, so it is moved back.
    slant: f64,
}

/// What carries over from one line to the next.
struct LineCursor {
    x: f64,
    tw_set: f64,
    shown_font: String,
}

/// `s` cut into its letters (Thai edition), each with the Thai vowel and tone marks written above
/// or below it: what a letter-by-letter spread moves apart.
fn thai_letters(s: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut start = 0;
    for (at, c) in s.char_indices() {
        let mark = matches!(c, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}');
        if at > 0 && !mark {
            if let Some(letter) = s.get(start..at) {
                out.push(letter);
            }
            start = at;
        }
    }
    if let Some(letter) = s.get(start..).filter(|l| !l.is_empty()) {
        out.push(letter);
    }
    out
}

impl LineWriter<'_> {
    /// Row `row`'s alignment: its own, or the paragraph's.
    fn align_of(&self, row: usize) -> Option<crate::added::Align> {
        self.aligns.get(row).copied().flatten().or(self.align)
    }

    /// Justify: each line but the last fills the width. A stretched line shows only its words, as
    /// before #4199: word spacing would reach the spaces before its first word and after its
    /// last, so they are left out. Nothing to stretch over, or a paragraph drawn at `0 Tz`, isn't
    /// justified.
    fn stretch(&self, body: &str, last: bool, justify: bool) -> f64 {
        let interior = body.matches(' ').count();
        if justify && !last && interior > 0 && self.scale.abs() > 1e-6 {
            Some((self.width - self.advance.of(body)).max(0.0) / self.k / self.scale / interior as f64).filter(|tw| tw.is_finite()).unwrap_or(0.0)
        } else {
            0.0
        }
    }

    /// Justify a Thai row without spaces (Thai edition): Thai is written without spaces between
    /// its words, so a justified row with none to stretch is spread letter by letter, as a word
    /// processor justifies Thai: the room left, in text space, after each letter (with the marks
    /// above and below it) but the last. Nothing for any other row ([`Self::stretch`]).
    fn spread(&self, body: &str, last: bool, justify: bool) -> f64 {
        let letters = thai_letters(body).len();
        if justify && !last && !body.contains(' ') && body.chars().any(super::fallback::is_thai) && letters >= 2 && self.scale.abs() > 1e-6 {
            Some((self.width - self.advance.of(body)).max(0.0) / self.k / self.scale / (letters - 1) as f64).filter(|v| v.is_finite()).unwrap_or(0.0)
        } else {
            0.0
        }
    }

    /// The text to show for a line and the width it is aligned on. Other lines show every space
    /// typed. A left-to-right one is aligned on its width up to its last word; a right-to-left
    /// one on its whole width, since the spaces typed after its last word are drawn on its left
    /// and the ones before its first on its right.
    fn shown<'t>(&self, line: &'t str, body: &'t str, tw: f64) -> (&'t str, f64) {
        if tw > 0.0 {
            (body, self.advance.of(body))
        } else if crate::bidi::rtl_base(line) {
            (line, self.advance.of(line))
        } else {
            (line, self.advance.of(line.trim_end_matches(' ')))
        }
    }

    /// Writes one wrapped line of its logical draft row, returning its underline (x0, x1, y) in text space. `wrap`: whether
    /// this line continues the previous one because a word did not fit, and, when it does, how
    /// many separator characters the wrap consumed (0 for a Chinese/Japanese word split).
    fn write_line(
        &self,
        index: usize,
        line: &str,
        wrap: (usize, bool, usize),
        last: bool,
        cursor: &mut LineCursor,
        ops: &mut Vec<Op>,
    ) -> Result<(f64, f64, f64), EditError> {
        let n = pdfcraft_content::num;
        let (row, soft, gap) = wrap;
        let line_align = self.align_of(row);
        let body = line.trim_matches(' ');
        let interior = body.matches(' ').count();
        let tw = self.stretch(body, last, line_align == Some(crate::added::Align::Justify));
        let spread = if tw > 0.0 { 0.0 } else { self.spread(body, last, line_align == Some(crate::added::Align::Justify)) };
        let (shown, visible) = if spread > 0.0 { (body, self.advance.of(body)) } else { self.shown(line, body, tw) };
        let dx = if tw > 0.0 || spread > 0.0 { 0.0 } else { self.alignment.offset(visible, line_align) };
        // The rows after an indented first row start at the paragraph's left edge (Thai edition):
        // a rewrite gave every row the first row's indent.
        let dx =
            if index > 0 && !matches!(line_align, Some(crate::added::Align::Center | crate::added::Align::Right)) { dx - self.indent } else { dx };
        if index > 0 {
            // Inside this text object, so the marker starts and ends here. `/PCHard` is a newline
            // that was already in the text. `/PCSoft` rejoins when the box widens, with `/N` the
            // exact number of separator characters the wrap consumed (0 for a Chinese/Japanese
            // word split), so a rejoin restores what was actually there instead of guessing a
            // single space and silently dropping the rest of a typed run (#2529).
            if soft {
                let mut properties = Dict::new();
                properties.set(b"N".to_vec(), Object::Int(i64::try_from(gap).unwrap_or(i64::MAX)));
                ops.push(Op::new("BDC", vec![Object::name("PCSoft"), Object::Dict(properties)]));
            } else {
                ops.push(Op::new("BMC", vec![Object::name("PCHard")]));
            }
            ops.push(Op::new("EMC", vec![]));
        }
        if index > 0 || dx != 0.0 {
            let down = self.leads.get(index).copied().unwrap_or(0.0);
            ops.push(Op::new("Td", vec![n(dx - cursor.x + self.slant * down), n(-down)]));
        }
        cursor.x = dx;
        // Word spacing reaches only single-byte code 32 (ISO 32000-1 §9.3.3), so where a space is
        // shown with another code (a composite font, a generated Type 3 font, a subset without a
        // space) the extra space follows each space as a TJ adjustment instead.
        let stretch = if self.word_spacing_reaches_spaces { 0.0 } else { tw };
        let tw = tw - stretch;
        if tw != cursor.tw_set {
            ops.push(Op::new("Tw", vec![n(tw)]));
            cursor.tw_set = tw;
        }
        // Each wrapped line in typing order; drawn left to right (right-to-left runs reversed).
        let visual = crate::bidi::to_visual(shown);
        // Spread letter by letter (Thai edition): each letter shown with its marks, then moved on,
        // so no mark leaves the letter it sits on (character spacing would move each mark too).
        if spread > 0.0 {
            let letters = thai_letters(&visual);
            for (i, letter) in letters.iter().enumerate() {
                self.show_piece(letter, line, 0.0, cursor, ops)?;
                if i + 1 < letters.len() {
                    ops.push(Op::new("TJ", vec![Object::Array(vec![n(-1000.0 * spread / self.size)])]));
                }
            }
        // Partial reuse must reach show_piece: its missing spaces and glyphs belong to the fallback.
        } else if let Some(metrics) = self.source.filter(|m| self.partial_chars.is_none() && m.encode(" ").is_none()) {
            let indic_line = if metrics.visual_order { crate::indic::to_visual(&visual) } else { visual };
            ops.extend(source_show(metrics, &indic_line, self.size, self.space, self.char_spacing, tw + stretch)?);
        } else {
            // Stretched without word spacing: shown up to and including each space, then moved on.
            let pieces: Vec<&str> = if stretch > 0.0 { visual.split_inclusive(' ').collect() } else { vec![visual.as_str()] };
            for piece in pieces {
                self.show_piece(piece, line, tw, cursor, ops)?;
                if stretch > 0.0 && piece.ends_with(' ') {
                    ops.push(Op::new("TJ", vec![Object::Array(vec![n(-1000.0 * stretch / self.size)])]));
                }
            }
        }
        let tw = tw + stretch;
        // Underlined to the line's last word, over its stretched gaps.
        let gaps = tw * interior as f64 + spread * thai_letters(body).len().saturating_sub(1) as f64;
        let w = (visible + gaps * self.scale * self.k) / self.k;
        Ok((dx, dx + w, -self.leads.iter().take(index.saturating_add(1)).sum::<f64>() - self.size * 0.12))
    }

    fn show_piece(&self, piece: &str, line: &str, tw: f64, cursor: &mut LineCursor, ops: &mut Vec<Op>) -> Result<(), EditError> {
        let n = pdfcraft_content::num;
        for (source, run) in source_fallback_runs(piece, self.partial_chars) {
            if let Some(metrics) = self.source.filter(|_| self.partial_chars.is_none() || source) {
                if cursor.shown_font != self.source_name {
                    ops.push(Op::new("Tf", vec![Object::name(self.source_name), n(self.size)]));
                    cursor.shown_font = self.source_name.to_owned();
                }
                let indic_piece = if metrics.visual_order { crate::indic::to_visual(run) } else { run.to_owned() };
                ops.extend(source_show(metrics, &indic_piece, self.size, self.space, self.char_spacing, tw)?);
            } else {
                for run in (self.encode)(run).ok_or_else(|| EditError::Invalid(format!("\"{line}\" can't be shown")))? {
                    if run.name != cursor.shown_font {
                        ops.push(Op::new("Tf", vec![Object::name(&run.name), n(self.size)]));
                        cursor.shown_font = run.name;
                    }
                    if let Some(tc) = run.spacing {
                        // A variation selector's empty glyph: shown at spacing zero, then the paragraph's
                        // own spacing back, so it adds no advance.
                        ops.push(Op::new("Tc", vec![n(tc)]));
                        ops.push(Op::new("Tj", vec![Object::String(PdfString::literal(run.bytes))]));
                        ops.push(Op::new("Tc", vec![n(self.char_spacing)]));
                    } else {
                        ops.push(Op::new("Tj", vec![Object::String(PdfString::literal(run.bytes))]));
                    }
                }
            }
        }
        Ok(())
    }

    /// Writes every wrapped line, returning their underlines. A paragraph of one line has no last
    /// line to leave short (Thai edition): a PDF line is often a paragraph of its own whose
    /// paragraph goes on in the next one, so justified it fills the width.
    fn write_all(&self, wrapped: &[(String, bool, usize)], cursor: &mut LineCursor, ops: &mut Vec<Op>) -> Result<Vec<(f64, f64, f64)>, EditError> {
        let single = wrapped.len() == 1;
        let mut row = 0usize;
        wrapped
            .iter()
            .enumerate()
            .map(|(i, (line, soft, gap))| {
                if i > 0 && !soft {
                    row = row.saturating_add(1);
                }
                self.write_line(i, line, (row, *soft, *gap), !single && i + 1 == wrapped.len(), cursor, ops)
            })
            .collect()
    }
}

/// The operators that write a paragraph in its own graphics state, so a new colour (or anything
/// else) stops at the paragraph.
struct BlockPlan<'a> {
    block: &'a TextBlock,
    lines: &'a [TextLine],
    style: &'a BlockStyle,
    emit: &'a Origin,
    after: &'a TextState,
    movement: Option<(f64, f64)>,
    state: TextState,
    tm: [f64; 6],
    size: f64,
    underline: bool,
}

fn block_ops(plan: &BlockPlan<'_>, writer: &LineWriter<'_>, wrapped: &[(String, bool, usize)], show_font: String) -> Result<Vec<Op>, EditError> {
    let n = pdfcraft_content::num;
    let mut ops = vec![Op::new("q", vec![])];
    ops.extend(reveal_ops(plan.block, plan.lines, plan.style, plan.emit.ctm)?);
    // Moved: a translation inside that state.
    let mut ctm = Matrix(plan.emit.ctm);
    if let Some((ax, ay)) = plan.movement {
        ops.push(Op::new("cm", vec![n(1.0), n(0.0), n(0.0), n(1.0), n(ax), n(ay)]));
        ctm = Matrix([1.0, 0.0, 0.0, 1.0, ax, ay]).then(&ctm);
    }
    let mut state = plan.state.clone();
    if let Some([r, g, bl]) = plan.style.color {
        set_fill(&mut state, vec![Op::new("rg", vec![n(r), n(g), n(bl)])]);
    }
    // Thai edition: bold or italic a chosen family has no face for, drawn by hand.
    let mut tm = plan.tm;
    if plan.style.family.is_some() {
        synthetic_style(&mut state, &mut tm, plan.size, fake_style(plan.style.family));
    }
    // Painted as the paragraph was, including what its text object set before the first show.
    ops.extend(state.paint_ops(plan.after, ctm.0));
    ops.push(Op::new("BT", vec![]));
    state.word_spacing = 0.0;
    // The font the next run is shown in: the one the BT sets, until a run of another fallback subset.
    let mut cursor = LineCursor { x: 0.0, tw_set: 0.0, shown_font: show_font.clone() };
    state.font = Some((show_font, plan.size));
    ops.extend(state.ops());
    ops.push(Op::new("Tm", tm.iter().map(|v| n(*v)).collect()));
    let underlines = writer.write_all(wrapped, &mut cursor, &mut ops)?;
    ops.push(Op::new("ET", vec![]));
    if plan.underline {
        ops.extend(super::underline::tagged(underline_ops(&state.fill, &plan.tm, plan.size, &underlines)));
    }
    ops.push(Op::new("Q", vec![]));
    Ok(ops)
}

/// Whether text shown earlier in the same text object stays first: the paragraph then goes where
/// its last row was, after any backgrounds between the rows, or between two halves of the text
/// object. The paragraph's own operators (and another drawing on the same baseline: a fake-bold
/// second copy, an invisible text layer) go, so the new text is all that may show.
fn shows_before_paragraph(ops: &[Op], from: usize, to: usize, dropped: &std::collections::HashSet<usize>) -> bool {
    ops.get(from..to)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .any(|(i, op)| matches!(op.op.as_slice(), b"Tj" | b"TJ" | b"'" | b"\"") && !dropped.contains(&(from + i)))
}

/// Whether the paragraph was set justified (Thai edition): a word processor such as Word draws a
/// justified row word by word, with the gaps between its words wider than its spaces, and a
/// rewrite that showed plain spaces again would pull the row in from its margin. Every row but the
/// last (the only one, when there is one) has its gaps, on average, at least twice its font's
/// space and at least `MIN_EM` of an em. `em` is the type size in user space and `space` the
/// font's space in ems.
pub(crate) fn source_justified(block: &TextBlock, lines: &[TextLine], em: f64, space: f64) -> bool {
    const MIN_EM: f64 = 0.45;
    if !(em.is_finite() && em > 0.0) {
        return false;
    }
    let natural = if space.is_finite() && space > 0.0 { space } else { 0.25 };
    let least = (natural * 2.0).max(MIN_EM) * em;
    let checked = if block.rows.len() > 1 { block.rows.len() - 1 } else { block.rows.len() };
    let mut seen = 0usize;
    for row in block.rows.iter().take(checked) {
        let row_lines: Vec<&TextLine> = row.iter().filter_map(|i| lines.get(*i)).collect();
        let text: String = row_lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        // Every space typed between the words: a run of them is as wide as they are, not stretched.
        let spaces = text.trim_matches(' ').matches(' ').count();
        if spaces == 0 {
            continue;
        }
        let mut inks: Vec<[f64; 4]> = row_lines.iter().flat_map(|l| l.ink.iter().copied()).collect();
        inks.sort_by(|a, b| a[0].total_cmp(&b[0]));
        // Gaps that draw nothing between words; touching runs of one word are not gaps.
        let gaps: f64 = inks.windows(2).map(|w| w[1][0] - w[0][2]).filter(|g| g.is_finite() && *g > 0.05 * em).sum();
        if gaps / (spaces as f64) < least {
            return false;
        }
        seen = seen.saturating_add(1);
    }
    seen > 0
}

/// A paragraph's single style, with the text-space values read from where it starts.
struct ParaStyle {
    state: TextState,
    size: f64,
    old_size: f64,
    k: f64,
}

/// Spacing and scaling (text state), with the chosen values. `phrase` is the size an OCR phrase
/// is drawn at when none is chosen, in place of its first word's own (#3313).
fn paragraph_style(o: &Origin, style: &BlockStyle, phrase: Option<f64>) -> Result<(String, ParaStyle), EditError> {
    let (font_name, old_size) = o.state.font.clone().ok_or_else(|| EditError::Invalid("the paragraph has no font".into()))?;
    let k = o.k.max(1e-6);
    // The size in text space: points ÷ the text-to-user scale.
    let size = style.size.or(phrase).map_or(old_size, |pt| (pt / k).max(0.1));
    let mut state = o.state.clone();
    if let Some(c) = style.char_spacing {
        state.char_spacing = c / k;
    }
    if let Some(sc) = style.scale {
        state.scale = (sc / 100.0).clamp(0.1, 10.0);
    }
    // At the phrase's size, the first word's text matrix still carries its own width: scale it
    // back, so the line is as wide as the scan whatever size OCR guessed for that word. Not for a
    // phrase drawn in a face chosen for it (Thai edition), whose letters keep their own proportions
    // ([`upright_matrix`]).
    if phrase.is_some() && style.size.is_none() && style.scale.is_none() && !chosen_face(phrase, style) {
        state.scale = (state.scale * old_size / size).clamp(0.1, 10.0);
    }
    Ok((font_name, ParaStyle { state, size, old_size, k }))
}

/// The font the paragraph's existing runs use, for reusing its glyphs.
struct SourceFont {
    metrics: Option<Metrics>,
    reuse: bool,
    space: f64,
}

fn source_font(doc: &Document, fonts_res: &Dict, font_name: &str, first: &TextLine, flat: &str, style: &BlockStyle) -> SourceFont {
    let metrics = fonts_res.get(font_name.as_bytes()).and_then(|f| doc.resolve(f).as_dict().cloned()).map(|d| Metrics::from_dict(doc, &d));
    let visual_indic = metrics.as_ref().is_some_and(|m| m.visual_order) || first.visual_order;
    let indic_text = if visual_indic { crate::indic::to_visual(flat) } else { flat.to_owned() };
    // Thai written in the paragraph's own font must be shaped by it (its marks placed with the
    // letters); a subset that can encode the letters but not shape them would stack tone marks on
    // vowels, so the shaped fallback (the matching installed face, else TH Sarabun) draws it
    // (Thai edition).
    let unshaped_thai = flat.chars().any(super::fallback::is_thai) && !super::regions::source_shapes(doc, fonts_res, font_name, flat);
    let reuse = style.family.is_none() && style.bold.is_none() && !unshaped_thai && metrics.as_ref().is_some_and(|m| source_encodes(m, &indic_text));
    let space = metrics.as_ref().map_or(0.33, |m| source_space(doc, fonts_res, m));
    SourceFont { metrics, reuse, space }
}

/// [`rewrite_block_with_limit`] with the page's [`text_lines`], read from `doc` as it is now.
pub(crate) fn rewrite_block_from(
    doc: &mut Document,
    page: usize,
    lines: Vec<TextLine>,
    block: usize,
    text: Option<&str>,
    style: &BlockStyle,
    max_glyphs: usize,
) -> Result<LineEdit, EditError> {
    let blocks = group_blocks(&lines);
    let b = blocks.get(block).cloned().ok_or_else(|| EditError::Invalid(format!("page {} has no paragraph {}", page + 1, block + 1)))?;
    // Existing PDF paragraphs do not yet persist selected-row alignment intent. Refuse
    // that operation before writing anything; whole-paragraph `align` remains supported.
    if style.aligns.iter().any(Option::is_some) {
        return Err(EditError::Invalid(
            "selected-row alignment of existing paragraphs is not supported until it can be preserved across editing sessions".into(),
        ));
    }
    // An alignment for a one-row paragraph is laid out across the column it sits in, as a
    // paragraph of that width moved to its left edge.
    let framed;
    let style = match alignment_frame(&lines, &blocks, &b, style, text.unwrap_or(&b.editor_text)) {
        Some([left, right]) => {
            framed = BlockStyle { width: Some(right - left), offset: Some([left - b.rect[0], 0.0]), ..style.clone() };
            &framed
        }
        None => style,
    };
    let members: Vec<&TextLine> = b.lines.iter().map(|i| &lines[*i]).collect();
    // One clipping run is enough: rewriting the paragraph would drop its mask with the rest.
    let mut dropped = coincident_ops(&lines, &members);
    dropped.extend(members.iter().flat_map(|l| l.ops.iter().copied()));
    refuse_clipping_text(&lines, &dropped)?;
    let first = members.first().copied().ok_or_else(|| EditError::Invalid("the paragraph has no source runs".into()))?;
    members.iter().try_for_each(|line| line.ensure_editable())?;
    let p = page_dict(doc, page)?;
    // Revealed OCR text may go on top of the page (see `revealed_under_paint`): a page that can't
    // take that is refused here, before either rewrite path changes anything.
    if b.invisible {
        crate::check_on_top(doc, &p)?;
    }
    if let Some(edit) = text.and_then(|draft| rewrite_changed_words(doc, page, &b, &lines, draft, style, max_glyphs)) {
        return Ok(edit);
    }
    let mut res = p.dict.get(b"Resources").map(|r| doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
    let mut fonts_res = res.get(b"Font").map(|f| doc.resolve(f)).and_then(|f| f.as_dict().cloned()).unwrap_or_default();
    let streams = content_streams(doc, &p.dict)?;
    let pieces = joined(&streams);
    let ops = pieces.parse().ops;
    // The underline drawn under it goes with it, and it stays underlined unless asked otherwise
    // (Thai edition).
    let drawn = super::underline::drawn_rules(&ops, &lines);
    let underlines = super::underline::underlines_with(&ops, &drawn, &members);
    dropped.extend(super::underline::indexes(&underlines));
    // And those of the copies drawn over it, which go with it.
    dropped.extend(coincident_underlines(&ops, &lines, &members));
    // And the box it was given goes (Thai edition): the rewrite writes it again, as it is now.
    dropped.extend(box_marks(&ops, &members));
    let kept_underline;
    // Thai edition: only what had an underline keeps it, a part underlined on its own included;
    // the whole paragraph is underlined again only when all of it was.
    let parts: std::collections::HashMap<usize, Vec<std::ops::Range<usize>>> =
        b.lines.iter().filter_map(|&i| lines.get(i).map(|l| (i, super::underline::underlined_parts_with(&ops, &drawn, l)))).collect();
    let whole = b.lines.iter().all(|i| {
        lines.get(*i).is_some_and(|l| {
            let p = parts.get(i).map(Vec::as_slice).unwrap_or_default();
            let mut covered = vec![false; l.text.len()];
            for r in p {
                covered.iter_mut().take(r.end).skip(r.start).for_each(|c| *c = true);
            }
            l.text.char_indices().all(|(k, c)| c.is_whitespace() || covered.get(k).copied().unwrap_or(false))
        })
    });
    let style = if style.underline.is_none() && !underlines.is_empty() {
        let mut kept = style.clone();
        if whole {
            kept.underline = Some(true);
        } else {
            let draft = text.unwrap_or(&b.editor_text);
            // Each part where it was in the paragraph as read, then where those letters are in
            // the text as typed (Thai edition): placed at the same offset, a letter typed or
            // deleted before it moved the underline onto the letters beside it.
            let moved = Moved::between(&b.editor_text, draft);
            for (span, line) in &b.spans {
                let Some(line_parts) = parts.get(line) else { continue };
                // The line's text the span leaves out at its start: blank space the paragraph
                // dropped. A span that shows its line's space (Thai edition: " S", a part after a
                // space underlined) has none, and taken for one, the underline of "S" went to the
                // space before it and "S" lost its own.
                let shown = b.editor_text.get(span.clone()).unwrap_or_default();
                let lead = lines.get(*line).map_or(0, |l| {
                    if l.text.starts_with(shown) {
                        0
                    } else if l.text.ends_with(shown) {
                        l.text.len() - shown.len()
                    } else {
                        l.text.len() - l.text.trim_start().len()
                    }
                });
                for part in line_parts {
                    let start = (span.start + part.start.saturating_sub(lead)).min(span.end);
                    let end = (span.start + part.end.saturating_sub(lead)).min(span.end);
                    let (start, end) = (moved.start(start), moved.end(end));
                    let (Some(start), Some(end)) = (floor_boundary(draft, start), floor_boundary(draft, end)) else { continue };
                    if start >= end {
                        continue;
                    }
                    keep_underline(&mut kept.ranges, start..end);
                }
            }
            kept.ranges.sort_by_key(|r| r.range.start);
        }
        kept_underline = kept;
        &kept_underline
    } else {
        style
    };
    let dispatch = choose_rewrite_path(doc, &fonts_res, &b, &members, first, text, style)?;
    if dispatch.use_styled_path {
        return rewrite_styled_block(doc, page, &b, &lines, text, style, max_glyphs);
    }
    let upright = dispatch.upright;
    let draft = text;
    let text = paragraph_text(text.unwrap_or(&b.text));
    // The characters to show, for choosing fonts: the breaks are moves, not glyphs.
    let flat = text.replace('\n', " ");
    let o = &first.origin;
    let last = members.last().copied().unwrap_or(first);
    let emit = &last.origin;
    let (font_name, ParaStyle { state: mut o_state, size, old_size, k }) = paragraph_style(o, style, b.phrase_size())?;
    let source = source_font(doc, &fonts_res, &font_name, first, &flat, style);
    let reuse = source.reuse;
    // Preserve every drawable source glyph; cache missing-glyph lookups as well.
    let visual_indic = source.metrics.as_ref().is_some_and(|m| m.visual_order) || first.visual_order;
    let hebrew = flat.chars().any(crate::bidi::is_hebrew);
    let source_advances: HashMap<char, Option<f64>> = source
        .metrics
        .as_ref()
        .filter(|_| !reuse && upright && !hebrew && !visual_indic && style.family.is_none() && style.bold.is_none() && needs_type3(&flat))
        .map(|m| {
            let mut advances = HashMap::new();
            for ch in flat.chars() {
                advances.entry(ch).or_insert_with(|| source_character_advance(m, ch, size, o_state.char_spacing));
            }
            advances
        })
        .unwrap_or_default();
    let source_chars: HashSet<char> = source_advances.iter().filter_map(|(&ch, width)| width.map(|_| ch)).collect();
    // Thai edition: shaped text (Thai) is drawn whole from one face, in clusters. Split between
    // the source subset and the generated font letter by letter, a cluster of a consonant the
    // subset lacks and a mark it has could be drawn by neither ("can't be shown").
    let shaped_text = pdfcraft_fonts::source_shaping::required(&flat) || flat.chars().any(super::fallback::is_thai);
    let partial_reuse = !source_chars.is_empty() && !shaped_text;
    // The chosen style also determines the real Japanese fallback outlines and advances.
    let (family, bold, italic) = style.family.unwrap_or((source_family(&b.base_font), b.bold, b.italic));
    let bold = style.bold.unwrap_or(bold);
    let [dx, dy] = style.offset.unwrap_or([0.0, 0.0]);
    if !(dx.is_finite() && dy.is_finite()) {
        return Err(EditError::Invalid("the paragraph can't be moved that far".into()));
    }
    // Right-to-left text (more Hebrew or Arabic letters than Latin) is right-aligned unless an
    // alignment is asked for, and a single right-to-left line keeps its right edge as it grows.
    let rtl = crate::bidi::rtl_base(&flat);
    let anchored_right = rtl && upright && style.width.is_none() && members.len() == 1;
    // The paragraph's width along its lines: in user space unless it is turned.
    let frame = if upright {
        b.rect
    } else {
        members.iter().map(|l| l.frame_rect()).reduce(|a, f| [a[0].min(f[0]), a[1].min(f[1]), a[2].max(f[2]), a[3].max(f[3])]).unwrap_or(b.rect)
    };
    // A centred title is laid out in the box it already sits in, so it keeps its centre as it
    // grows or wraps, rather than being grown to the right up to the page's margin (#2581).
    // Turned text is left alone: its centre lives along its own baseline, not in page space.
    let crop = p.crop(doc);
    let centred = upright && !rtl && style.width.is_none() && style.align.is_none() && is_centred(&b, &lines, (crop[0] + crop[2]) / 2.0, first.size);
    // One row of several runs is one line too (Thai edition: Thai a Word subset can't draw comes
    // here, not to the styled path, which grows such a row the same way).
    let single_line = members.len() == 1 || b.rows.len() == 1 || b.one_wrapped_line(&lines);
    let geometry = ParaGeometry { rect: b.rect, frame, crop, upright, k, size, dx, single_line, anchored_right, centred };
    let width = geometry.width(style.width)?;
    // A paragraph set justified stays justified when no alignment is asked for (Thai edition).
    let justified = upright && !rtl && !centred && style.align.is_none() && source_justified(&b, &lines, old_size * k, source.space);
    // Where a right-aligned line ends, from the paragraph's left edge (user space).
    let right_edge = if anchored_right { (b.rect[2] - b.rect[0]).max(0.0) } else { width };
    let movement = drawn_movement(emit.ctm, dx, dy)?;
    let tm = emit_text_matrix(o, emit)?;
    let tm = if chosen_face(b.phrase_size(), style) { upright_matrix(tm) } else { tm };
    // A craft-fonts or installed family draws all of its text from its own face, Latin too
    // (Thai edition).
    let own_face = family.craft(bold, italic).is_some();
    let type3 = if !reuse && (needs_type3(&flat) || own_face) {
        // A chosen family replaces the text's font; otherwise the fallback may match it.
        let source = if style.family.is_some() { "" } else { b.base_font.as_str() };
        // Text the source font draws stays in it: the Type 3 font holds only what it can't, unless
        // the family draws all of it or the text isn't split between the two (shaped text).
        let missing: String = flat.chars().filter(|ch| !source_chars.contains(ch)).collect();
        let glyphs = if own_face || style.family.is_some() || !partial_reuse || missing.is_empty() { flat.as_str() } else { missing.as_str() };
        Some(type3_font(doc, &mut fonts_res, glyphs, family, bold, italic, source, max_glyphs)?)
    } else {
        None
    };
    // Thai edition: text drawn whole from a generated face doesn't take the tightening a word
    // processor gave its own subset's glyphs (Word's Tc of -0.11 em squeezed the new letters of a
    // Thai row into one another). Spacing chosen, or spacing that widens, stays.
    if type3.is_some() && !reuse && !partial_reuse && style.char_spacing.is_none() {
        o_state.char_spacing = o_state.char_spacing.max(0.0);
    }
    let source_metrics = source.metrics.as_ref().filter(|_| reuse);
    let advance = Advance {
        partial_advances: &source_advances,
        source: source_metrics,
        type3: type3.as_ref(),
        family,
        bold,
        italic,
        size,
        space: source.space,
        char_spacing: o_state.char_spacing,
        word_spacing: o_state.word_spacing,
        scale: o_state.scale,
        k,
    };
    let width = if !upright && style.width.is_none() && members.len() == 1 {
        turned_line_width(first, crop, [dx, dy], width, &text, &advance)
    } else {
        width
    };
    // A single line set justified keeps its own box, which it fills, while its text still fits
    // there; longer, it grows as any single line does, left-aligned (Thai edition). A width given
    // only as room to lay the row out in (`fit_box`, a new face or colour for selected boxes) is
    // not a box to fill: stretched to it, a Word-justified row ran on over the boxes beside it.
    let (width, justified) = if justified && single_line && (style.width.is_none() || style.fit_box) {
        let own = (b.rect[2] - b.rect[0]).max(size * k);
        if !text.contains('\n') && advance.of(&text) <= own + 0.5 { (own, true) } else { (width, false) }
    } else {
        (width, justified)
    };
    let align = if centred {
        Some(crate::added::Align::Center)
    } else {
        style.align.or(rtl.then_some(crate::added::Align::Right)).or(justified.then_some(crate::added::Align::Justify))
    };
    let right_edge = if anchored_right { right_edge } else { width };
    let wrapped = wrap(&text, width + 0.5, |s| advance.of(s));
    let font = choose_font(
        &FontInputs {
            source: source_metrics,
            type3: type3.as_ref(),
            font_name: &font_name,
            flat: &flat,
            source_base_font: &b.base_font,
            family,
            bold,
            italic,
            family_requested: style.family.is_some(),
        },
        &mut fonts_res,
    )?;
    let lead_scale = LeadScale { k, size, old_size, leading: o_state.leading };
    let lead = line_lead(&b, &lines, style, &lead_scale);
    let leads = row_leads(&b, &lines, style, &lead_scale, draft, &wrapped, lead);
    let pitch = leads.iter().copied().fold(lead, f64::max) * k;
    let start = last.ops.first().copied().unwrap_or(emit.bt_op);
    let split = shows_before_paragraph(&ops, emit.bt_op, start, &dropped);
    // What the text after the paragraph expects, and what is in force where the paragraph is
    // drawn: the state at its BT (or where it was split).
    let after = if split { &emit.state } else { &emit.bt_state };
    // Word spacing reaches only single-byte code 32 (ISO 32000-1 §9.3.3); see `write_line`.
    let word_spacing_reaches_spaces = match source_metrics {
        Some(m) => m.encode(" ").is_some_and(|b| m.codes(&b).iter().all(|(c, len)| m.is_space(*c, *len))),
        None => type3.is_none(),
    };
    let writer = LineWriter {
        source_name: &font_name,
        partial_chars: partial_reuse.then_some(&source_chars),
        advance: &advance,
        alignment: Alignment { width, k, anchored_right, right_edge, rtl },
        encode: &font.encode,
        source: source.metrics.as_ref().filter(|_| reuse || partial_reuse),
        align,
        aligns: &style.aligns,
        word_spacing_reaches_spaces,
        width,
        scale: o_state.scale,
        k,
        size,
        space: source.space,
        char_spacing: o_state.char_spacing,
        leads,
        indent: first_row_indent(&b, &lines, upright, style) / k,
        // The lean the rows are drawn in: the chosen style's, else the paragraph's own.
        slant: super::interp::row_lean(&if style.family.is_some() { super::interp::styled_tm(tm, fake_style(style.family).1) } else { tm }),
    };
    let at = if split { start } else { emit.bt_op };
    // Revealed OCR text that something is painted over goes on top of the page, where it starts
    // from the initial state.
    let widest = wrapped.iter().map(|(l, _, _)| advance.of(l)).fold(width, f64::max);
    let reach = crate::Reach { rect: b.rect, offset: [dx, dy], width: widest, rows: wrapped.len(), pitch, upright };
    let over = crate::revealed_under_paint(doc, page, b.invisible, reach.bounds(), &ops, at);
    let initial = TextState::initial();
    let drawn_from = if over { &initial } else { after };
    let plan = BlockPlan {
        block: &b,
        lines: &lines,
        style,
        emit,
        after: drawn_from,
        movement,
        state: o_state,
        tm,
        size,
        underline: style.underline == Some(true),
    };
    let mut block_ops = block_ops(&plan, &writer, &wrapped, font.show_font.clone())?;
    wrap_in_marks(&mut block_ops, b.group, style.frame);
    let on_top = crate::lift_on_top(over, &mut block_ops);
    // The groups this edit leaves drawing nothing go too, and the paragraph takes the place of the
    // one it was drawn in (Thai edition): before, every edit left its shell behind.
    let emptied = if split { super::Emptied { removed: HashSet::new(), at, space: None } } else { super::emptied_groups(&ops, &dropped, at) };
    // Put there, what the text after it expects is already in force: nothing was set between
    // there and where it was, and the group it leaves restored the rest. Written anyway, it
    // stayed behind after every edit.
    if emptied.at == at {
        block_ops.extend(after.ops().into_iter().filter(|op| !op.is("Tf") || after.font.is_some()));
    }
    if split {
        block_ops.insert(0, Op::new("ET", vec![]));
        block_ops.extend(reopen_text_object(emit.tlm, emit.tm, after.font.as_ref().map(|(_, size)| *size), after.scale));
    }
    super::in_space(&mut block_ops, emptied.space);
    let mut advances = dropped_advances(doc, &ops, &res, &dropped);
    let new_data = super::splice_removing(&pieces, &ops, &emptied.removed, |i| {
        let mut insert = if i == emptied.at { std::mem::take(&mut block_ops) } else { Vec::new() };
        if emptied.removed.contains(&i) {
            return (insert, false);
        }
        let keep = !dropped.contains(&i);
        insert.extend(dropped_side_effects(&ops, i, keep, split.then_some(start)));
        insert.extend(advances.remove(&i));
        (insert, keep)
    });
    let contents = rewritten_contents(doc, &streams, new_data)?;
    let new_font = !reuse;
    if new_font {
        res.set(b"Font".to_vec(), Object::Dict(fonts_res));
    }
    let page_ref = p.obj;
    doc.update_dict(page_ref, |d| {
        d.set(b"Contents".to_vec(), contents);
        if new_font {
            d.set(b"Resources".to_vec(), Object::Dict(res));
        }
    })?;
    crate::draw_on_top(doc, &p, emit.ctm, &on_top)?;
    Ok(LineEdit { substituted: font.substituted })
}

/// The cover (when [`BlockStyle::cover`] asks for one) and visible rendering that start a
/// rewritten invisible paragraph, drawn in the space whose CTM is `ctm`. Nothing for visible text.
/// The paragraph's `q`/`Q` restores the rendering mode for the invisible text after it; one
/// painted over where it was is drawn on top of the page instead ([`crate::draw_on_top`]).
/// What covering the word in `rect` paints: scanned ink reaches a little past the recognised box,
/// but not past `between`, the words on either side that stay. It always covers the word itself.
pub(crate) fn cover_box(rect: [f64; 4], between: Option<[f64; 2]>) -> [f64; 4] {
    let pad = ((rect[3] - rect[1]).abs() * 0.1).clamp(0.5, 2.0);
    let [left, right] = between.unwrap_or([f64::NEG_INFINITY, f64::INFINITY]);
    [(rect[0] - pad).max(left.min(rect[0])), rect[1] - pad, (rect[2] + pad).min(right.max(rect[2])), rect[3] + pad]
}

pub(crate) fn reveal_ops(block: &TextBlock, lines: &[TextLine], style: &BlockStyle, ctm: [f64; 6]) -> Result<Vec<Op>, EditError> {
    if !block.invisible {
        return Ok(Vec::new());
    }
    let n = pdfcraft_content::num;
    let mut ops = Vec::new();
    if let Some(colour) = style.cover {
        if colour.iter().any(|c| !c.is_finite() || !(0.0..=1.0).contains(c)) {
            return Err(EditError::Invalid("the cover colour must be RGB values from 0 to 1".into()));
        }
        let back = Matrix(ctm).invert().ok_or_else(|| EditError::Invalid("the paragraph is drawn in a space it can't be covered in".into()))?;
        ops.push(Op::new("q", vec![]));
        ops.push(Op::new("rg", colour.map(n).to_vec()));
        // The scanned word's own ink past those boxes, each piece alone (Thai edition), not past
        // the words on either side that stay.
        let [left, right] = style.cover_between.unwrap_or([f64::NEG_INFINITY, f64::INFINITY]);
        let extra = style
            .cover_extra
            .iter()
            .filter(|r| r.iter().all(|v| v.is_finite()))
            .map(|r| [r[0].max(left), r[1], r[2].min(right), r[3]])
            .filter(|r| r[2] > r[0] && r[3] > r[1]);
        // Each row is covered from its first word to its last (Thai edition): covered word by
        // word, the scan's ink between two words of the row (a letter its box missed) showed
        // through. A turned paragraph's lines are covered one by one, as their boxes lie.
        let rects = if block.rotation == 0.0 {
            row_rects(&block.lines, &block.rows, |i| lines.get(i).map(|l| l.rect))
        } else {
            block.lines.iter().filter_map(|i| lines.get(*i)).map(|l| l.rect).collect()
        };
        let boxes = rects.into_iter().map(|r| cover_box(r, style.cover_between));
        // Other words' ink inside the cover is left showing (Thai edition): each hole is cut out of
        // every box, leaving only rectangles to fill.
        let holes: Vec<[f64; 4]> =
            style.cover_keep.iter().filter(|r| r.iter().all(|v| v.is_finite()) && r[2] > r[0] && r[3] > r[1]).copied().collect();
        let mut shapes: Vec<[f64; 4]> = boxes.chain(extra).collect();
        for hole in &holes {
            shapes = shapes.into_iter().flat_map(|r| cut_out(r, *hole)).collect();
        }
        for rect in shapes {
            let corners = [[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]];
            for (i, [x, y]) in corners.into_iter().enumerate() {
                let (x, y) = back.apply(x, y);
                if !(x.is_finite() && y.is_finite()) {
                    return Err(EditError::Invalid("the paragraph's area can't be covered".into()));
                }
                ops.push(Op::new(if i == 0 { "m" } else { "l" }, vec![n(x), n(y)]));
            }
            ops.push(Op::new("h", vec![]));
        }
        ops.push(Op::new("f", vec![]));
        ops.push(Op::new("Q", vec![]));
    }
    ops.push(Op::new("Tr", vec![Object::Int(0)]));
    Ok(ops)
}

/// The boxes of `lines` (indexes into the page's lines, `rect` giving each one's box) joined row
/// by row (Thai edition): one box from the left of each row's first line to the right of its
/// last. A line in no row keeps its own box.
fn row_rects(lines: &[usize], rows: &[Vec<usize>], rect: impl Fn(usize) -> Option<[f64; 4]>) -> Vec<[f64; 4]> {
    let join = |a: [f64; 4], b: [f64; 4]| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
    let mut out: Vec<[f64; 4]> =
        rows.iter().filter_map(|row| row.iter().filter(|i| lines.contains(i)).filter_map(|i| rect(*i)).reduce(join)).collect();
    out.extend(lines.iter().filter(|i| !rows.iter().any(|row| row.contains(i))).filter_map(|i| rect(*i)));
    out
}

/// What is left of `rect` with `hole` cut out of it (`[left, bottom, right, top]`), as up to four
/// rectangles: the bands below and above the hole, and the pieces left and right of it between them.
fn cut_out(rect: [f64; 4], hole: [f64; 4]) -> Vec<[f64; 4]> {
    let [l, b, r, t] = rect;
    let [hl, hb, hr, ht] = hole;
    if hl >= r || hr <= l || hb >= t || ht <= b {
        return vec![rect];
    }
    let (mb, mt) = (hb.max(b), ht.min(t));
    [[l, b, r, mb], [l, mt, r, t], [l, mb, hl.max(l), mt], [hr.min(r), mb, r, mt]].into_iter().filter(|p| p[2] > p[0] && p[3] > p[1]).collect()
}

/// Thai edition: the paragraphs of `page` drawn by streams `owned` (added items' own streams).
pub(crate) fn blocks_in_streams(
    doc: &Document,
    page: usize,
    owned: &std::collections::BTreeSet<pdfcraft_cos::ObjRef>,
) -> Result<Vec<usize>, EditError> {
    let p = page_dict(doc, page)?;
    let streams = content_streams(doc, &p.dict)?;
    let lines = text_lines(doc, page)?;
    Ok(group_blocks(&lines)
        .into_iter()
        .enumerate()
        .filter(|(_, b)| {
            b.lines
                .iter()
                .filter_map(|i| lines.get(*i))
                .any(|l| streams.get(l.stream).and_then(|s| s.entry.as_ref()).is_some_and(|r| owned.contains(&r)))
        })
        .map(|(i, _)| i)
        .collect())
}

/// Existing paragraph indexes, excluding streams owned by an added-content item.
pub(crate) fn selectable_blocks(
    doc: &Document,
    page: usize,
    excluded: &std::collections::BTreeSet<pdfcraft_cos::ObjRef>,
) -> Result<Vec<(usize, TextBlock)>, EditError> {
    let p = page_dict(doc, page)?;
    let streams = content_streams(doc, &p.dict)?;
    let lines = text_lines(doc, page)?;
    Ok(group_blocks(&lines)
        .into_iter()
        .enumerate()
        .filter(|(_, b)| {
            !b.lines
                .iter()
                .filter_map(|i| lines.get(*i))
                .any(|l| streams.get(l.stream).and_then(|s| s.entry.as_ref()).is_some_and(|r| excluded.contains(&r)))
        })
        .collect())
}

/// The vertical advance per unit of font size of a font that writes vertically: `/DW2`'s w1
/// (default −1000, §9.7.4.3), or `None` for horizontal text. Per-glyph `/W2` entries are not
/// read. An encoding whose writing mode can't be read is an error, as in [`vertical_encoding`];
/// listing text treats it as horizontal and records the error (see [`Ts::unreadable`]).
pub(super) fn vertical_advance(doc: &Document, font: &Dict) -> Result<Option<f64>, EditError> {
    if !vertical_encoding(doc, font)? {
        return Ok(None);
    }
    let descendant = font.get(b"DescendantFonts").and_then(|d| doc.resolve(d).as_array().and_then(|a| a.first().cloned()));
    let w1 = descendant
        .and_then(|d| doc.resolve(&d).as_dict().and_then(|d| d.get(b"DW2").cloned()))
        .and_then(|a| doc.resolve(&a).as_array().and_then(|a| a.get(1).cloned()))
        .and_then(|w| doc.resolve(&w).as_f64())
        .filter(|w| w.is_finite())
        .unwrap_or(-1000.0);
    Ok(Some(w1 / 1000.0))
}

/// Detect vertical CMaps before moving horizontal text. A broken/cyclic embedded CMap is
/// refused rather than guessing which direction TJ advances its text matrix.
fn vertical_encoding(doc: &Document, font: &Dict) -> Result<bool, EditError> {
    if font.name(b"Subtype") != Some(b"Type0") {
        return Ok(false);
    }
    let mut next = font.get(b"Encoding").cloned();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..8 {
        let Some(o) = next.take() else { return Ok(false) };
        if let Some(r) = o.as_ref()
            && !seen.insert(r)
        {
            return Err(EditError::Invalid("the text encoding is cyclic".into()));
        }
        match &*doc.resolve(&o) {
            Object::Name(n) => return Ok(n.ends_with(b"-V")),
            Object::Stream(stream) => {
                if let Some(mode) = stream.dict.get(b"WMode") {
                    match mode.as_int() {
                        Some(1) => return Ok(true),
                        Some(0) => {}
                        _ => return Err(EditError::Invalid("the text writing mode is invalid".into())),
                    }
                }
                let bytes = stream
                    .decoded_within(8 * 1024 * 1024)
                    .map_err(|_| EditError::Invalid("the text encoding cannot be decoded within its size limit".into()))?;
                let ops = parse(&bytes).ops;
                if let Some(mode) = ops.iter().rev().find(|op| op.is("def") && op.name(0) == Some(b"WMode")) {
                    return match mode.num(1) {
                        Some(0.0) => Ok(false),
                        Some(1.0) => Ok(true),
                        _ => Err(EditError::Invalid("the text writing mode is invalid".into())),
                    };
                }
                next = stream
                    .dict
                    .get(b"UseCMap")
                    .cloned()
                    .or_else(|| ops.iter().rev().find(|op| op.is("usecmap")).and_then(|op| op.operands.first().cloned()));
            }
            _ => return Err(EditError::Invalid("the text encoding is invalid".into())),
        }
    }
    Err(EditError::Invalid("the text encoding is nested too deeply".into()))
}

/// The text-showing operators of paragraphs `indexes` (from [`group_blocks`] of the page's
/// lines), as indexes among the page's joined operators. `editable`: refuse a line that can't be
/// edited (moving rewrites its operators; copying takes them as they are).
pub(crate) fn paragraph_ops(doc: &Document, page: usize, indexes: &[usize], editable: bool) -> Result<std::collections::BTreeSet<usize>, EditError> {
    let mut selected = std::collections::BTreeSet::new();
    if indexes.is_empty() {
        return Ok(selected);
    }
    let lines = text_lines(doc, page)?;
    let blocks = group_blocks(&lines);
    for index in indexes {
        let b = blocks.get(*index).ok_or_else(|| EditError::Invalid("a selected paragraph no longer exists".into()))?;
        for line in &b.lines {
            let l = lines.get(*line).ok_or_else(|| EditError::Invalid("a selected text line no longer exists".into()))?;
            if editable {
                l.ensure_editable()?;
            }
            selected.extend(l.ops.iter().copied());
        }
    }
    Ok(selected)
}

/// Where each text-showing operator of `ops` (a page's joined operators, drawn with `resources`)
/// starts its glyphs: the text matrix there, and its rendering mode (`Tr`).
pub(crate) fn show_starts(doc: &Document, ops: &[Op], resources: &Dict) -> Result<HashMap<usize, (Matrix, i64)>, EditError> {
    let shown = interpret(doc, ops, resources, &mut HashMap::new(), &mut Carry::new(), None, None)?;
    Ok(shown.into_iter().map(|s| (s.op, (s.tm, s.state.render_mode))).collect())
}

/// Translate paragraphs together without re-encoding glyphs, changing fonts or reflowing.
/// Numeric TJ offsets and text rise temporarily move each selected show operation, then
/// restore both advances and rise. The PDF reader advances the original glyph bytes itself:
/// no approximate font metrics are used to position following, unselected text (§9.4.4).
pub(crate) fn translate_blocks(doc: &mut Document, page: usize, indexes: &[usize], offset: [f64; 2]) -> Result<(), EditError> {
    if indexes.is_empty() {
        return Ok(());
    }
    let p = page_dict(doc, page)?;
    let streams = content_streams(doc, &p.dict)?;
    let mut selected = paragraph_ops(doc, page, indexes, true)?;
    let lines = text_lines(doc, page)?;
    let blocks = group_blocks(&lines);
    let res = p.dict.get(b"Resources").map(|r| doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
    let fonts = res.get(b"Font").map(|r| doc.resolve(r)).and_then(|r| r.as_dict().cloned()).unwrap_or_default();
    let pieces = joined(&streams);
    let ops = pieces.parse().ops;
    // A line also lists the marked-content operators around its text (the `/Span` with the
    // ActualText PdfCraft writes around rewritten Thai, Thai edition): only its text operators move.
    selected.retain(|i| ops.get(*i).is_some_and(|o| o.is("Tj") || o.is("TJ") || o.is("'") || o.is("\"")));
    // Nor a `TJ` of offsets alone (the shift and the shift back an earlier move set around a part,
    // Thai edition): it draws nothing, and the glyphs between them move with the part they belong
    // to. Counted, a second move of a two-colour paragraph was refused.
    selected.retain(|i| {
        ops.get(*i)
            .is_none_or(|o| !(o.is("TJ") && o.operands.first().and_then(Object::as_array).is_some_and(|a| a.iter().all(|e| e.as_f64().is_some()))))
    });
    if selected.is_empty() {
        return Err(EditError::Invalid("a selected paragraph has no text to move".into()));
    }
    let shown = interpret(doc, &ops, &res, &mut HashMap::new(), &mut Carry::new(), None, None)?;
    let mut patches = HashMap::new();
    // Rises left by an earlier move that the new one sets again at once.
    let mut dead = Vec::new();
    // Keep full precision: a tiny rounded text-space change can be magnified by a CTM,
    // and restoring rise/spacing must not alter following unselected text.
    let n = Object::Real;
    for s in shown.into_iter().filter(|s| selected.contains(&s.op)) {
        if !(0..=3).contains(&s.state.render_mode) {
            return Err(EditError::Invalid("text used as a clipping path cannot be moved in a group".into()));
        }
        let font = fonts
            .get(&s.font)
            .map(|f| doc.resolve(f))
            .and_then(|f| f.as_dict().cloned())
            .ok_or_else(|| EditError::Invalid("a selected paragraph has no font".into()))?;
        if vertical_encoding(doc, &font)? {
            return Err(EditError::Invalid("vertical text cannot be moved in a group".into()));
        }
        let inverse = s.tm.then(&s.state.ctm).invert().ok_or_else(|| EditError::Invalid("a selected paragraph has no area".into()))?;
        let [a, b, c, d, _, _] = inverse.0;
        let (dx, dy) = (a * offset[0] + c * offset[1], b * offset[0] + d * offset[1]);
        let denominator = s.state.size * s.state.scale;
        let shift = if dx == 0.0 {
            0.0
        } else if denominator.abs() > 1e-12 {
            -1000.0 * dx / denominator
        } else {
            return Err(EditError::Invalid("a selected paragraph has no horizontal advance".into()));
        };
        let rise = s.state.rise + dy;
        if ![shift, rise, dx, dy].iter().all(|v| v.is_finite() && v.abs() <= 1e12) {
            return Err(EditError::Invalid("the paragraph move is too large".into()));
        }
        let original = ops.get(s.op).ok_or_else(|| EditError::Invalid("a selected text operation is missing".into()))?;
        let mut replacement = Vec::new();
        let show = if original.is("'") || original.is("\"") {
            if original.is("\"") {
                let spacing = original
                    .operands
                    .get(..2)
                    .filter(|a| a.iter().all(|o| o.as_f64().is_some()))
                    .ok_or_else(|| EditError::Invalid("a text operation has invalid spacing".into()))?;
                for (operator, operand) in ["Tw", "Tc"].into_iter().zip(spacing) {
                    replacement.push(Op::new(operator, vec![operand.clone()]));
                }
            }
            replacement.push(Op::new("T*", vec![]));
            Op::new("Tj", vec![original.operands.last().cloned().ok_or_else(|| EditError::Invalid("a text operation has no string".into()))?])
        } else {
            original.clone()
        };
        // A rise set right before it (an earlier move's) is set again here at once, so it goes,
        // and so does the rise put back after it when another follows at once: moved again and
        // again (Thai edition: a paragraph above growing and shrinking), the text kept gaining a
        // pair of them each time.
        if dy != 0.0 && s.op > 0 && ops.get(s.op - 1).is_some_and(|o| o.is("Ts")) && !selected.contains(&(s.op - 1)) {
            dead.push(s.op - 1);
        }
        let rise_follows = ops.get(s.op + 1).is_some_and(|o| o.is("Ts")) || (dy != 0.0 && selected.contains(&(s.op + 1)));
        if dy != 0.0 {
            replacement.push(Op::new("Ts", vec![n(rise)]));
        }
        if shift != 0.0 {
            replacement.push(Op::new("TJ", vec![Object::Array(vec![n(shift)])]));
        }
        replacement.push(show);
        if shift != 0.0 {
            replacement.push(Op::new("TJ", vec![Object::Array(vec![n(-shift)])]));
        }
        if dy != 0.0 && !rise_follows {
            replacement.push(Op::new("Ts", vec![n(s.state.rise)]));
        }
        patches.insert(s.op, replacement);
    }
    if patches.len() != selected.len() {
        return Err(EditError::Invalid("a selected text operation cannot be moved".into()));
    }
    for i in dead {
        patches.entry(i).or_insert_with(Vec::new);
    }
    // Their underlines move with them (Thai edition), in the space the text they follow is drawn in.
    for index in indexes {
        let Some(b) = blocks.get(*index) else { continue };
        let members: Vec<&TextLine> = b.lines.iter().filter_map(|i| lines.get(*i)).collect();
        for range in super::underline::own_underlines(&ops, &lines, &members) {
            let (open, close) = (*range.start(), *range.end());
            let Some(ctm) = members.iter().find(|l| l.ops.iter().any(|i| *i < open)).map(|l| l.origin.ctm) else { continue };
            let inverse = Matrix(ctm).invert().ok_or_else(|| EditError::Invalid("a selected paragraph has no area".into()))?;
            let [a, b, c, d, _, _] = inverse.0;
            let (dx, dy) = (a * offset[0] + c * offset[1], b * offset[0] + d * offset[1]);
            if !(dx.is_finite() && dy.is_finite()) {
                return Err(EditError::Invalid("the paragraph move is too large".into()));
            }
            let (Some(start), Some(end)) = (ops.get(open), ops.get(close)) else { continue };
            let shift = Op::new("cm", vec![n(1.0), n(0.0), n(0.0), n(1.0), n(dx), n(dy)]);
            // Inside a tagged underline's `BMC … EMC`; round a rule another program drew, whose
            // path must be built in the moved space and painted right after (Thai edition).
            if start.is("BMC") {
                patches.insert(open, vec![start.clone(), Op::new("q", vec![]), shift]);
                patches.insert(close, vec![Op::new("Q", vec![]), end.clone()]);
            } else {
                patches.insert(open, vec![Op::new("q", vec![]), shift, start.clone()]);
                patches.insert(close, vec![end.clone(), Op::new("Q", vec![])]);
            }
        }
    }
    let data = splice(&pieces, &ops, |i| patches.remove(&i).map_or((Vec::new(), true), |v| (v, false)));
    let contents = rewritten_contents(doc, &streams, data)?;
    doc.update_dict(p.obj, |d| d.set(b"Contents".to_vec(), contents))?;
    Ok(())
}

/// Thai edition: the rewritten paragraph's operators (`q … Q`, before any split of the text
/// object round them) kept in the group the paragraph was in ([`group_text`]): rewritten outside
/// it, a recoloured part left its merged group.
/// Thai edition: the `/PCBox` wrappers ([`super::interp::TEXT_BOX_TAG`]) round the runs of
/// `members`, their `BDC` and `EMC`, which a rewrite of them drops: left in place, the old box
/// held the text written inside it, and a box could never be fitted to its text again.
pub(crate) fn box_marks(ops: &[Op], members: &[&TextLine]) -> Vec<usize> {
    let runs: std::collections::BTreeSet<usize> = members.iter().flat_map(|l| l.ops.iter().copied()).collect();
    let mut open: Vec<(usize, bool)> = Vec::new();
    let mut found = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if op.is("BDC") || op.is("BMC") {
            open.push((i, op.is("BDC") && op.name(0) == Some(super::interp::TEXT_BOX_TAG)));
        } else if op.is("EMC")
            && let Some((start, boxed)) = open.pop()
            && boxed
            && runs.range(start..i).next().is_some()
        {
            found.extend([start, i]);
        }
    }
    found
}

pub(crate) fn wrap_in_marks(ops: &mut Vec<Op>, group: Option<u32>, frame: Option<[f64; 4]>) {
    if ops.is_empty() {
        return;
    }
    // Its box of its own (Thai edition), inside the group's wrapper: Ungroup takes that away alone.
    if let Some([w, h, a, x]) = frame.filter(|[w, h, _, _]| w.is_finite() && *w > 0.0 && h.is_finite() && *h >= 0.0) {
        let mut props = Dict::new();
        props.set(b"W".to_vec(), Object::Real((w * 1000.0).round() / 1000.0));
        if h > 0.0 {
            props.set(b"H".to_vec(), Object::Real((h * 1000.0).round() / 1000.0));
        }
        if a >= 2.5 {
            // Justified (Thai edition): at the box's left, so the room left of it stays too.
            props.set(b"A".to_vec(), Object::Int(3));
            if x.is_finite() && x > 0.0 {
                props.set(b"X".to_vec(), Object::Real((x * 1000.0).round() / 1000.0));
            }
        } else if a >= 0.5 {
            props.set(b"A".to_vec(), Object::Int(if a >= 1.5 { 2 } else { 1 }));
        } else if x.is_finite() && x > 0.0 {
            props.set(b"X".to_vec(), Object::Real((x * 1000.0).round() / 1000.0));
        }
        let tag = std::str::from_utf8(super::interp::TEXT_BOX_TAG).unwrap_or("PCBox");
        ops.insert(0, Op::new("BDC", vec![Object::name(tag), Object::Dict(props)]));
        ops.push(Op::new("EMC", vec![]));
    }
    let Some(g) = group else { return };
    let mut props = Dict::new();
    props.set(b"G".to_vec(), Object::Int(i64::from(g)));
    let tag = std::str::from_utf8(super::interp::TEXT_GROUP_TAG).unwrap_or("PCGroup");
    ops.insert(0, Op::new("BDC", vec![Object::name(tag), Object::Dict(props)]));
    ops.push(Op::new("EMC", vec![]));
}

/// Thai edition: Merge text boxes. Paragraphs `indexes` of `page` become one group (`group`), or
/// leave theirs (`!group`), without a glyph moving: each of their text-showing operators is
/// wrapped in `/PCGroup <</G n>> BDC … EMC` ([`super::interp::TEXT_GROUP_TAG`]), a number the page
/// doesn't use yet, or the wrappers of their groups are taken away. The groups they were in are
/// taken apart either way, so a paragraph is in one group at most. Rewriting the text into one box
/// laid it out again: rows wrapped, lost their indent and reached over the next paragraph.
pub(crate) fn group_text(doc: &mut Document, page: usize, indexes: &[usize], group: bool) -> Result<(), EditError> {
    if indexes.is_empty() {
        return Ok(());
    }
    let p = page_dict(doc, page)?;
    let streams = content_streams(doc, &p.dict)?;
    let lines = text_lines(doc, page)?;
    let blocks = group_blocks(&lines);
    let old: std::collections::BTreeSet<u32> = indexes.iter().filter_map(|i| blocks.get(*i)).filter_map(|b| b.group).collect();
    let mut selected = paragraph_ops(doc, page, indexes, true)?;
    let pieces = joined(&streams);
    let ops = pieces.parse().ops;
    // Their text operators: offset-only `TJ`s an earlier move set round a part are shown text too,
    // and stay in the group with the glyphs they move (a line of two groups would come apart).
    selected.retain(|i| ops.get(*i).is_some_and(|o| o.is("Tj") || o.is("TJ") || o.is("'") || o.is("\"")));
    if group && selected.is_empty() {
        return Err(EditError::Invalid("the selected paragraphs have no text to merge".into()));
    }
    let tagged = |op: &Op| -> Option<u32> {
        (op.is("BDC") && op.name(0) == Some(super::interp::TEXT_GROUP_TAG))
            .then(|| op.operands.get(1).and_then(Object::as_dict).and_then(|d| d.get(b"G")).and_then(Object::as_int))
            .flatten()
            .and_then(|g| u32::try_from(g).ok())
    };
    let mut patches: HashMap<usize, Vec<Op>> = HashMap::new();
    // The wrappers of the groups taken apart, paired by nesting.
    let mut open: Vec<(usize, Option<u32>)> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if op.is("BDC") || op.is("BMC") {
            open.push((i, tagged(op)));
        } else if op.is("EMC")
            && let Some((start, g)) = open.pop()
            && g.is_some_and(|g| old.contains(&g))
        {
            patches.insert(start, Vec::new());
            patches.insert(i, Vec::new());
        }
    }
    if group {
        let next = ops.iter().filter_map(tagged).max().map_or(1, |g| g.saturating_add(1));
        let mut props = Dict::new();
        props.set(b"G".to_vec(), Object::Int(i64::from(next)));
        for i in selected {
            let Some(op) = ops.get(i) else { continue };
            let begin = Op::new(
                "BDC",
                vec![Object::name(std::str::from_utf8(super::interp::TEXT_GROUP_TAG).unwrap_or("PCGroup")), Object::Dict(props.clone())],
            );
            patches.insert(i, vec![begin, op.clone(), Op::new("EMC", vec![])]);
        }
    }
    if patches.is_empty() {
        return Ok(());
    }
    let data = splice(&pieces, &ops, |i| patches.remove(&i).map_or((Vec::new(), true), |v| (v, false)));
    let contents = rewritten_contents(doc, &streams, data)?;
    doc.update_dict(p.obj, |d| d.set(b"Contents".to_vec(), contents))?;
    Ok(())
}

/// The char boundary of `text` at or before byte `at` (Thai edition).
fn floor_boundary(text: &str, at: usize) -> Option<usize> {
    (0..=at.min(text.len())).rev().find(|&k| text.is_char_boundary(k))
}

#[cfg(test)]
mod cut_out_tests {
    use super::{cut_out, row_rects};

    /// Thai edition: a row's word boxes are joined into one cover, gap and all; another row, and
    /// a line in no row, keep their own; lines of other paragraphs are left out.
    #[test]
    fn a_rows_word_boxes_are_covered_as_one() {
        let boxes = [[100.0, 10.0, 130.0, 20.0], [140.0, 9.0, 170.0, 21.0], [100.0, 30.0, 150.0, 40.0], [10.0, 50.0, 20.0, 60.0], [0.0; 4]];
        let rect = |i: usize| boxes.get(i).copied();
        let rows = vec![vec![0, 1, 4], vec![2]];
        assert_eq!(row_rects(&[0, 1, 2, 3], &rows, rect), vec![[100.0, 9.0, 170.0, 21.0], [100.0, 30.0, 150.0, 40.0], [10.0, 50.0, 20.0, 60.0]]);
    }

    /// A hole inside a box leaves four bands around it; one off the box leaves the box whole; one
    /// over the box's edge leaves the rest; one over all of it leaves nothing (Thai edition).
    #[test]
    fn a_hole_is_cut_out_of_a_cover_box() {
        let area = |rs: &[[f64; 4]]| rs.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum::<f64>();
        let rect = [0.0, 0.0, 10.0, 10.0];
        let inside = cut_out(rect, [2.0, 3.0, 4.0, 6.0]);
        assert_eq!(inside.len(), 4);
        assert!((area(&inside) - 94.0).abs() < 1e-9);
        assert!(inside.iter().all(|r| r[2] <= 2.0 || r[0] >= 4.0 || r[3] <= 3.0 || r[1] >= 6.0), "no piece overlaps the hole: {inside:?}");
        assert_eq!(cut_out(rect, [20.0, 0.0, 30.0, 10.0]), vec![rect]);
        let edge = cut_out(rect, [8.0, -5.0, 15.0, 5.0]);
        assert!((area(&edge) - 90.0).abs() < 1e-9, "{edge:?}");
        assert!(cut_out(rect, [-1.0, -1.0, 11.0, 11.0]).is_empty());
    }
}
