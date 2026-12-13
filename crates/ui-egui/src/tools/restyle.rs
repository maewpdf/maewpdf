//! Thai edition: Format text for several selected text boxes at once, and the format painter.
//!
//! Both change only what was asked for in each box: a font chosen for three paragraphs leaves
//! each one's size and colour as they were. Paragraphs of the page are rewritten as their own
//! editor would rewrite them ([`crate::edit_text_ui::LineEditor::style`]), added text boxes are
//! restyled in place, and the whole change is one undo step.

use pdfcraft_engine::{AddedContent, AddedText, BlockStyle, Document, Edit, ObjectKind, ObjectTarget, TextAlign};

use crate::canvas::DocView;
use crate::content_ui::LookPreview;

/// The text boxes among the selected page objects, with their page: paragraphs of the page and
/// added text (pictures are left out). `None` when none is selected.
pub(crate) fn text_targets(view: &DocView, doc: &Document) -> Option<(usize, Vec<ObjectTarget>)> {
    let (page, objects) = view.objects.selection()?;
    let added: Vec<&pdfcraft_engine::Added> = doc.added().iter().filter(|a| a.page == page).collect();
    let targets: Vec<ObjectTarget> = objects
        .iter()
        .map(|o| o.target)
        .filter(|t| match t.kind {
            ObjectKind::Text => true,
            ObjectKind::Added => added.get(t.index).is_some_and(|a| matches!(a.content, AddedContent::Text(_))),
            ObjectKind::Image => false,
        })
        .collect();
    (!targets.is_empty()).then_some((page, targets))
}

/// What a text box looks like: its font, size, colour and weight (as Format text shows them), and
/// for a paragraph of the page its font as the PDF names it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    pub text: AddedText,
    pub source_font: Option<String>,
}

/// The look of `target` on `page`.
pub(crate) fn look_of(doc: &Document, page: usize, target: ObjectTarget) -> Option<Look> {
    match target.kind {
        ObjectKind::Text => {
            let b = doc.text_blocks(page).into_iter().nth(target.index)?;
            let align = rows_align(&b, &doc.text_lines(page));
            // An OCR row's font is nobody's choice (Thai edition): it shows as what draws it, not
            // the font it was read in (Helvetica for a row of English words).
            let source_font = (!b.invisible).then(|| b.base_font.clone());
            Some(Look { text: AddedText { align, ..crate::edit_text_ui::look_of(&b) }, source_font })
        }
        ObjectKind::Added => match &doc.added().iter().filter(|a| a.page == page).nth(target.index)?.content {
            AddedContent::Text(t) => Some(Look { text: t.clone(), source_font: None }),
            AddedContent::Image(_) => None,
        },
        ObjectKind::Image => None,
    }
}

/// A paragraph's horizontal scale (percent) and character spacing (points) where it starts, to
/// the hundredth (Thai edition): Format text shows them, and its arrows step from them. They
/// showed 100 % and 0 pt whatever the paragraph had, so a second click repeated the first.
pub(crate) fn spacing_of(doc: &Document, page: usize, target: ObjectTarget) -> Option<(f64, f64)> {
    (target.kind == ObjectKind::Text).then_some(())?;
    let b = doc.text_blocks(page).into_iter().nth(target.index)?;
    spacing_of_block(&b, &doc.text_lines(page))
}

/// [`spacing_of`] for a paragraph and its page's lines.
pub(crate) fn spacing_of_block(b: &pdfcraft_engine::TextBlock, lines: &[pdfcraft_engine::TextLine]) -> Option<(f64, f64)> {
    let line = lines.get(*b.lines.first()?)?;
    let hundredths = |v: f64| (v * 100.0).round() / 100.0;
    let (scale, spacing) = (hundredths(line.horizontal_scale()), hundredths(line.char_spacing()));
    (scale.is_finite() && spacing.is_finite()).then_some((scale, spacing))
}

/// How a paragraph's rows sit in its box (Thai edition), so the alignment buttons show it and a
/// centred paragraph can be set back to the left: centred when the rows share a centre but not a
/// left edge, right when they share a right edge only, else left. One row: left (it fills its box,
/// so every alignment looks the same).
fn rows_align(b: &pdfcraft_engine::TextBlock, lines: &[pdfcraft_engine::TextLine]) -> TextAlign {
    // Justified as its box remembers it (Thai edition): its rows fill the box, which reads as left.
    if b.justified {
        return TextAlign::Justify;
    }
    if b.rotation != 0.0 {
        return TextAlign::Left;
    }
    let spans: Vec<(f64, f64)> = b
        .rows
        .iter()
        .filter_map(|row| {
            let rects: Vec<[f64; 4]> = row.iter().filter_map(|i| lines.get(*i).map(|l| l.rect)).collect();
            let x0 = rects.iter().map(|r| r[0].min(r[2])).fold(f64::INFINITY, f64::min);
            let x1 = rects.iter().map(|r| r[0].max(r[2])).fold(f64::NEG_INFINITY, f64::max);
            (x0.is_finite() && x1.is_finite()).then_some((x0, x1))
        })
        .collect();
    let tol = (b.size * 0.3).max(1.0);
    // One row in a box of its own sits in that box: centred when the room either side matches,
    // right when it reaches the box's right edge from further in (Thai edition). It used to show
    // as left wherever it sat, and Align left on a row right-aligned in its box changed nothing.
    if let ([(x0, x1)], Some(f)) = (spans.as_slice(), b.frame) {
        let (left, right) = (x0 - f[0].min(f[2]), f[0].max(f[2]) - x1);
        return match () {
            _ if left <= tol => TextAlign::Left,
            _ if (left - right).abs() <= tol => TextAlign::Center,
            _ if right <= tol => TextAlign::Right,
            _ => TextAlign::Left,
        };
    }
    if spans.len() < 2 {
        return TextAlign::Left;
    }
    let same = |f: &dyn Fn(&(f64, f64)) -> f64| {
        let v: Vec<f64> = spans.iter().map(f).collect();
        let (lo, hi) = v.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        hi - lo <= tol
    };
    let (left, right, centre) = (same(&|s| s.0), same(&|s| s.1), same(&|s| (s.0 + s.1) / 2.0));
    match (left, right, centre) {
        (false, _, true) => TextAlign::Center,
        (false, true, false) => TextAlign::Right,
        _ => TextAlign::Left,
    }
}

/// What Format text changed between `before` and `after`: only those properties.
pub(crate) fn change_between(before: &AddedText, after: &AddedText, underline: Option<bool>) -> LookPreview {
    LookPreview {
        family: (after.family != before.family).then_some(after.family),
        size: (after.size != before.size).then_some(after.size),
        color: (after.color != before.color).then_some(after.color),
        bold: (after.bold != before.bold).then_some(after.bold),
        italic: (after.italic != before.italic).then_some(after.italic),
        // An added box's own underline (Thai edition), when the extras didn't say.
        underline: underline.or((after.underline != before.underline).then_some(after.underline)),
        direction: (after.direction != before.direction).then_some(after.direction),
        align: (after.align != before.align || after.aligns != before.aligns).then_some(after.align),
        clear: false,
        line_spacing: (after.line_spacing != before.line_spacing).then_some(after.line_spacing),
        char_spacing: (after.char_spacing != before.char_spacing).then_some(after.char_spacing),
        scale: None,
    }
}

/// The change that gives a box the whole of `look`: its font, size, colour, weight and slant.
pub(crate) fn all_of(look: &AddedText, underline: Option<bool>) -> LookPreview {
    LookPreview {
        family: Some(look.family),
        size: Some(look.size),
        color: Some(look.color),
        bold: Some(look.bold),
        italic: Some(look.italic),
        // Its underline, or none (Thai edition): a look without one takes it off, as Word's
        // painter does; only an underlined one was passed on, and painted words stayed underlined.
        underline: underline.or(Some(look.underline)),
        direction: None,
        align: None,
        clear: false,
        line_spacing: None,
        char_spacing: None,
        scale: None,
    }
}

/// The edit that makes `change` to every one of `targets` on `page`, as one undo step; `None`
/// when it changes nothing. Paragraphs go from the last to the first, so rewriting one never
/// renumbers one still to come; added text keeps its numbering whatever its style. A paragraph
/// turned vertical (Thai edition) becomes an added text box in its place, made over `xf`.
pub(crate) fn restyle_edit(
    doc: &Document,
    page: usize,
    targets: &[ObjectTarget],
    change: &LookPreview,
    xf: Option<&crate::canvas::PageXform>,
) -> Option<Edit> {
    let mut targets = targets.to_vec();
    targets.sort_by_key(|t| (t.kind == ObjectKind::Added, std::cmp::Reverse(t.index)));
    targets.dedup();
    let blocks = doc.text_blocks(page);
    let added: Vec<&pdfcraft_engine::Added> = doc.added().iter().filter(|a| a.page == page).collect();
    let page_width = doc.info.pages.get(page).map(|p| f64::from(p.width));
    // Added after everything else, so no index named here moves.
    let mut turned = Vec::new();
    let mut edits: Vec<Edit> = targets
        .iter()
        .filter_map(|t| match t.kind {
            ObjectKind::Text if change.direction.is_some_and(|d| d != pdfcraft_engine::TextDirection::Horizontal) => {
                let b = blocks.get(t.index)?;
                let mut flat = crate::edit_text_ui::paragraph_as_added(xf?, &doc.info, page, b)?;
                // Its parts keep their looks (Thai edition): a heading of several colours, sizes or
                // weights came out in its first part's look throughout once turned.
                flat.runs = turned_runs(&flat.text, &crate::edit_text_ui::paragraph_runs(b, &doc.text_lines(page)));
                if let Some(largest) = flat.runs.iter().map(|r| r.size).filter(|s| s.is_finite() && *s > 0.0).reduce(f64::max) {
                    // Its lines are as tall as its largest part.
                    flat.size = largest;
                }
                let mut text = flat.clone();
                change.apply(&mut text);
                turned.push(Edit::AddText { page, text: crate::content_ui::restyled(&flat, text, page_width) });
                Some(Edit::EditTextBlock { page, block: t.index, text: String::new(), style: BlockStyle::default() })
            }
            ObjectKind::Text => {
                let b = blocks.get(t.index)?;
                let look0 = crate::edit_text_ui::look_of(b);
                let mut style = paragraph_style(&look0, change);
                // Thai edition: text in a font installed on this machine is drawn again from that
                // font whatever changes: its embedded subsets can't be drawn from again, and their
                // letters came out in another face.
                if style.family.is_none()
                    && style.resource.is_none()
                    && style != BlockStyle::default()
                    && matches!(look0.family, pdfcraft_engine::FontFamily::Installed(_))
                {
                    style.family = Some((look0.family, look0.bold, look0.italic));
                }
                // A paragraph of several colours or sizes (Thai edition) shows its first part's;
                // picking that again still gives all of it that colour or size, and a change of
                // anything else (bold, italic, font) keeps each part's own.
                let runs = crate::edit_text_ui::paragraph_runs(b, &doc.text_lines(page));
                // A weight, slant or underline asked for all of a paragraph whose parts differ in
                // them reaches every part (Thai edition): judged by its first part alone, the
                // format painter's regular left a bold part of the paragraph bold.
                let differs =
                    |asked: Option<bool>, part: fn(&pdfcraft_engine::TextRun) -> bool| asked.is_some_and(|a| runs.iter().any(|r| part(r) != a));
                if style.family.is_none() && style.resource.is_none() && (differs(change.bold, |r| r.bold) || differs(change.italic, |r| r.italic)) {
                    style.family =
                        Some((change.family.unwrap_or(look0.family), change.bold.unwrap_or(look0.bold), change.italic.unwrap_or(look0.italic)));
                }
                if style.underline.is_none() && differs(change.underline, |r| r.underline) {
                    style.underline = change.underline;
                }
                // An OCR row (Thai edition) is drawn in the colour picked, even the black its
                // invisible text reads as: it has no parts to carry it (`paragraph_runs`), and
                // black picked for it was dropped as no change.
                if b.invisible {
                    style.color = style.color.or(change.color);
                }
                if !runs.is_empty() {
                    style.color = style.color.or(change.color);
                    style.size = style.size.or(change.size);
                    // Only a new face loses the parts' colours (a rewrite in another face draws
                    // every part alike); restating them for anything else redrew each letter
                    // apart and mixed up the subsets they are drawn from.
                    if style.family.is_some() || style.resource.is_some() {
                        let text = &b.editor_text;
                        let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
                        for run in &runs {
                            let range = byte(run.chars.start)..byte(run.chars.end);
                            let (color, size) = (change.color.is_none().then_some(run.color), change.size.is_none().then_some(run.size));
                            // A weight or slant not asked for stays each part's own (Thai edition):
                            // italic for all of "Dell Latitude" with "Latitude" bold kept it bold.
                            // Nor a font not asked for (Thai edition): a part in a font of its own
                            // keeps it. Aligned, "(WI-…)" set in Curlz MT came back in the font of
                            // the paragraph's first part, which it is drawn from again.
                            let family = style
                                .family
                                .map(|(f, _, _)| {
                                    let f = if change.family.is_none() { run.family.unwrap_or(f) } else { f };
                                    (f, change.bold.unwrap_or(run.bold), change.italic.unwrap_or(run.italic))
                                })
                                .filter(|own| Some(*own) != style.family);
                            if range.start < range.end && (color.is_some() || size.is_some() || family.is_some()) {
                                style.ranges.push(pdfcraft_engine::RangeStyle {
                                    range,
                                    family,
                                    resource: None,
                                    size,
                                    color,
                                    underline: None,
                                    char_spacing: None,
                                    scale: None,
                                    rise: None,
                                });
                            }
                        }
                    }
                }
                // Clear formatting (Thai edition): a paragraph with raised or lowered parts comes back
                // on the line, all of it at the paragraph's own size (that of its lines on the line).
                if change.clear {
                    let lines = doc.text_lines(page);
                    let members: Vec<&pdfcraft_engine::TextLine> = b.lines.iter().filter_map(|i| lines.get(*i)).collect();
                    // Measured from the paragraph's own rise: one all of it shares is its line.
                    let base = b.base_rise(&lines);
                    if members.iter().any(|l| (l.rise() - base).abs() > 0.05) {
                        let own = members.iter().filter(|l| (l.rise() - base).abs() <= 0.05).map(|l| l.size).reduce(f64::max).unwrap_or(b.size);
                        style.ranges = vec![pdfcraft_engine::RangeStyle {
                            range: 0..b.editor_text.len(),
                            family: style.family.take(),
                            resource: style.resource.take(),
                            size: Some(own),
                            color: style.color.take(),
                            underline: style.underline.take(),
                            char_spacing: None,
                            scale: None,
                            rise: Some(0.0),
                        }];
                    }
                }
                // Aligned inside its own box (Thai edition): a single line would otherwise grow
                // to the page's margin and be aligned there.
                // A paragraph with a box of its own is aligned in that box, which it keeps.
                if style.align.is_some() && b.rotation == 0.0 && b.frame.is_none() {
                    let own = b.rect[2] - b.rect[0];
                    // A point to spare, so measuring the text again never wraps its last word.
                    style.width = (own.is_finite() && own > 0.0).then_some(own + 1.0);
                }
                // Not a paragraph in a box of its own (Thai edition): it keeps its place in its box,
                // as it keeps its alignment there; grown about its centre, it jumped left.
                if let Some(size) = style.size.filter(|_| style.offset.is_none() && style.width.is_none() && b.frame.is_none()) {
                    // Kept on the page: a box near the left or bottom edge grows away from it.
                    style.offset = centred_resize(b, size).map(|[dx, dy]| [dx.max(-b.rect[0].max(0.0)), dy.max(-b.rect[1].max(0.0))]);
                }
                // A paragraph of one line stays one line when a face or size makes it wider
                // (Thai edition): rewrapped at its old width, its last words fell to a new line.
                if style.width.is_none()
                    && b.frame.is_none()
                    && b.rotation == 0.0
                    && b.rows.len() <= 1
                    && (style.family.is_some() || style.size.is_some())
                {
                    let own = b.rect[2] - b.rect[0];
                    let grow = style.size.map_or(1.0, |s| s / b.size.max(0.1)).max(1.0);
                    style.width = (own.is_finite() && own > 0.0).then_some(own * grow * 1.5 + 2.0);
                    // That width is room to lay the row out in, not a box for it to keep (Thai
                    // edition): kept, the box ran on past its text, over the next box on the row.
                    style.fit_box = true;
                }
                (style != BlockStyle::default()).then(|| Edit::EditTextBlock { page, block: t.index, text: b.editor_text.clone(), style })
            }
            ObjectKind::Added => {
                let AddedContent::Text(text) = &added.get(t.index)?.content else { return None };
                let mut style = text.clone();
                change.apply(&mut style);
                // A box that hugged its text is refitted to the new font or size, as Format text does.
                let fitted = crate::content_ui::restyled(text, style, page_width);
                (fitted != *text).then_some(Edit::UpdateContent { page, index: t.index, content: AddedContent::Text(fitted) })
            }
            ObjectKind::Image => None,
        })
        .collect();
    edits.extend(turned);
    match edits.len() {
        0 => None,
        1 => edits.pop(),
        // "Edit text" is an edit label already, so the history reads the same in every language.
        _ => Some(Edit::Batch { label: "Edit text".into(), edits }),
    }
}

/// Thai edition: how far (user space) a one-line paragraph `b` moves when rewritten at `size`, so
/// it grows or shrinks about its centre instead of its left end and baseline, where a rewrite
/// anchors it (the box is 0.25 em below the baseline and 0.9 em above it). `None` for a turned or
/// wrapped paragraph, whose new lines can't be told from here, or when nothing would move.
fn centred_resize(b: &pdfcraft_engine::TextBlock, size: f64) -> Option<[f64; 2]> {
    let k = size / b.size;
    if b.rotation != 0.0 || b.rows.len() > 1 || !k.is_finite() || k <= 0.0 {
        return None;
    }
    let [x0, y0, x1, y1] = b.rect;
    let baseline = y0 + (y1 - y0) * (0.25 / 1.15);
    let (dx, dy) = (-(x1 - x0) / 2.0 * (k - 1.0), -((y0 + y1) / 2.0 - baseline) * (k - 1.0));
    (dx.is_finite() && dy.is_finite() && (dx != 0.0 || dy != 0.0)).then_some([dx, dy])
}

/// The style a paragraph shown as `look0` is rewritten with for `change`, as its open editor
/// would ask for it: the family, weight and slant together when any of them changes.
fn paragraph_style(look0: &AddedText, change: &LookPreview) -> BlockStyle {
    let mut look = look0.clone();
    change.apply(&mut look);
    let face_changed = look.family != look0.family || look.bold != look0.bold || look.italic != look0.italic;
    BlockStyle {
        family: face_changed.then_some((look.family, look.bold, look.italic)),
        size: (look.size != look0.size).then_some(look.size),
        color: (look.color != look0.color).then_some(look.color),
        // Only when it differs from the paragraph's (Thai edition): its parts' own are
        // checked in `restyle_edit`.
        underline: change.underline.filter(|u| *u != look0.underline),
        align: change.align,
        // Spacing picked for selected paragraphs (Thai edition); "Auto" keeps the paragraph's own.
        line_spacing: change.line_spacing.filter(|v| *v > 0.0),
        char_spacing: change.char_spacing,
        scale: change.scale,
        ..Default::default()
    }
}

/// Thai edition: what the pointer rests on in Format text, as the engine will draw it: the page
/// rendered from a copy of the document with the change made ([`Document::edit_preview`]), so the
/// preview is the change itself, letter for letter, not the interface's drawing of it.
#[derive(Default)]
pub(crate) struct LookRender {
    /// The document's generation, the page, and what it was made for.
    key: Option<(u64, usize, LookWanted)>,
    renderer: Option<pdfcraft_render::RenderPool>,
    texture: Option<egui::TextureHandle>,
    tag: Option<u64>,
    received: Option<u64>,
    /// The change could not be made on the copy: the interface's drawing stands in.
    failed: bool,
    /// The copy being made on another thread, and what it is made for (Thai edition): made here,
    /// each choice the pointer rested on held the window still for a quarter of a second on a
    /// long page. One at a time: a change asked for meanwhile is made when it is done.
    job: Option<(LookKey, std::sync::mpsc::Receiver<Option<pdfcraft_engine::TextEditPreview>>)>,
}

/// The document's generation, the page, and what a [`LookRender`] is made for.
type LookKey = (u64, usize, LookWanted);

/// What a [`LookRender`] shows: the look on the selected boxes, or the open paragraph's edit with
/// it (the editor's own text and selection included).
#[derive(Clone, Debug, PartialEq)]
enum LookWanted {
    Boxes(Vec<ObjectTarget>, LookPreview),
    Editor(Box<Edit>),
}

impl LookRender {
    /// Each frame: start rendering the change the pointer rests on, or take the rendered page.
    pub(crate) fn prepare(&mut self, ctx: &egui::Context, doc: &Document, view: &DocView, scale: f32) {
        let wanted = crate::content_ui::previewed_look(ctx).filter(|_| view.content.draft.is_none()).and_then(|preview| match &view.line_editor {
            Some(ed) => crate::edit_text_ui::previewed_edit(ed, &preview).map(|edit| (ed.page, LookWanted::Editor(Box::new(edit)))),
            None => text_targets(view, doc).map(|(page, targets)| (page, LookWanted::Boxes(targets, preview))),
        });
        let Some((page, wanted)) = wanted else {
            if self.key.is_some() || self.job.is_some() {
                *self = Self::default();
            }
            return;
        };
        let key = (doc.edit_generation(), page, wanted);
        if self.key.as_ref() != Some(&key) {
            // What is being made goes on, to be dropped when done unless it is asked for again.
            *self = Self { key: Some(key.clone()), job: self.job.take(), ..Default::default() };
        }
        if self.renderer.is_none() && !self.failed {
            self.take_finished(&key);
            if self.renderer.is_none() && !self.failed && self.job.is_none() {
                self.start(ctx, doc, view, key);
            }
        }
        let (Some(renderer), Some(p)) = (self.renderer.as_ref(), doc.info.pages.get(page)) else { return };
        // At the scale the page is shown at, as the textless page under an editor is.
        let max_side = ctx.input(|i| i.max_texture_side) as f32;
        let scale = scale.min(crate::canvas::TILE_THRESHOLD.min(max_side) / p.width.max(p.height).max(1.0));
        let tag = (scale * 1000.0) as u64;
        if self.tag != Some(tag) {
            renderer.set_queue(vec![pdfcraft_render::RenderRequest { page, scale, tag, ..Default::default() }]);
            self.tag = Some(tag);
        }
        if let Some(out) = renderer.try_recv() {
            if out.error.is_some() {
                self.renderer = None;
                self.texture = None;
                self.failed = true;
                return;
            }
            if out.request.tag == tag {
                self.texture = Some(ctx.load_texture(
                    "format-text-preview",
                    crate::canvas::texture_image([out.width as usize, out.height as usize], out.rgba),
                    egui::TextureOptions::LINEAR,
                ));
                self.received = Some(tag);
            }
        }
        if self.received != Some(tag) {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// Make the copy with `key`'s change on another thread (on this one where there are none).
    fn start(&mut self, ctx: &egui::Context, doc: &Document, view: &DocView, key: LookKey) {
        let page = key.1;
        let edit = match &key.2 {
            LookWanted::Boxes(targets, preview) => restyle_edit(doc, page, targets, preview, view.page_xform(page).as_ref()),
            LookWanted::Editor(edit) => Some(edit.as_ref().clone()),
        };
        let Some(work) = edit.and_then(|edit| doc.edit_preview_job(page, &edit)) else {
            self.failed = true;
            return;
        };
        let (send, answer) = std::sync::mpsc::channel();
        let repaint = ctx.clone();
        let run = move || {
            let _ = send.send(work().ok());
            repaint.request_repaint();
        };
        self.job = Some((key, answer));
        #[cfg(target_arch = "wasm32")]
        run();
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = std::thread::Builder::new().name("format-preview".into()).spawn(run) {
            log::warn!("format preview thread: {e}");
            self.job = None;
            self.failed = true;
        }
    }

    /// Take the copy made on another thread when it is done: for `key`, it is rendered; made for
    /// another change, it is dropped.
    fn take_finished(&mut self, key: &LookKey) {
        use std::sync::mpsc::TryRecvError;
        let Some((made_for, answer)) = &self.job else { return };
        let done = match answer.try_recv() {
            Ok(preview) => preview,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        let wanted = made_for == key;
        self.job = None;
        if wanted {
            self.renderer = done.map(|p| p.renderer());
            self.failed = self.renderer.is_none();
        }
    }

    /// Whether the change is still being rendered (nothing is shown meanwhile).
    pub(crate) fn pending(&self, page: usize) -> bool {
        !self.failed && self.key.as_ref().is_some_and(|k| k.1 == page) && self.texture.is_none()
    }

    /// Whether the open paragraph's change is rendered for `page`, to be drawn in its editor's
    /// place (Thai edition).
    pub(crate) fn shown(&self, page: usize) -> bool {
        self.texture.is_some() && self.key.as_ref().is_some_and(|k| k.1 == page && matches!(k.2, LookWanted::Editor(_)))
    }

    /// The rendered change, drawn over `region` of `page`; `false` when there is none to draw.
    fn paint(&self, painter: &egui::Painter, xf: &crate::canvas::PageXform, page: usize, region: egui::Rect) -> bool {
        let Some(tex) = self.texture.as_ref().filter(|_| self.key.as_ref().is_some_and(|k| k.1 == page)) else { return false };
        let painter = painter.with_clip_rect(painter.clip_rect().intersect(xf.rect).intersect(region));
        xf.paint_image(&painter, tex.id(), 0.0, 0.0, 1.0, 1.0);
        true
    }
}

/// Where a rendered preview of `boxes` (on screen) is drawn over the page (Thai edition): the
/// page's width, from well above the boxes to well below them, so text the change makes larger or
/// rewraps shows too, and the rest of the page (comments, fields) stays as the viewer draws it.
fn preview_band(page: egui::Rect, boxes: &[egui::Rect]) -> Option<egui::Rect> {
    let all = boxes.iter().copied().reduce(|a, b| a.union(b))?;
    let tallest = boxes.iter().map(|b| b.height()).fold(0.0, f32::max);
    let pad = (tallest * 2.0).max(24.0);
    Some(egui::Rect::from_x_y_ranges(page.x_range(), (all.top() - pad)..=(all.bottom() + pad)))
}

/// The selected text boxes of `page` as they would look with what the pointer rests on in
/// Format text, drawn over the page until it moves on; nothing changes in the document. Not
/// while a box is open for typing, whose editor shows the preview itself.
pub(crate) fn paint_preview(ui: &egui::Ui, painter: &egui::Painter, xf: &crate::canvas::PageXform, page: usize, doc: &Document, view: &DocView) {
    if view.content.draft.is_some() || crate::content_ui::previewed_look(ui.ctx()).is_none() {
        return;
    }
    // The open paragraph (Thai edition): its change rendered, drawn where it is; its editor then
    // shows only its frame and caret, and draws the preview itself only when this can't.
    if let Some(ed) = &view.line_editor {
        if ed.page == page && view.look_render.shown(page) {
            let here = xf.user_rect(&doc.info, page, ed.source_rect());
            if let Some(band) = preview_band(xf.rect, &[here]) {
                view.look_render.paint(painter, xf, page, band);
            }
        }
        return;
    }
    let Some((selected_page, targets)) = text_targets(view, doc).filter(|(p, _)| *p == page) else { return };
    let info = &doc.info;
    let blocks = doc.text_blocks(selected_page);
    // Rendered by the engine (Thai edition): drawn as the change will be. While it renders, the
    // page stays as it is; only when the change can't be rendered does the interface draw it.
    if view.look_render.pending(page) {
        return;
    }
    let added_boxes: Vec<Option<[f64; 4]>> = doc
        .added()
        .iter()
        .filter(|a| a.page == page)
        .map(|a| match &a.content {
            AddedContent::Text(t) => Some(t.rect),
            _ => None,
        })
        .collect();
    let boxes: Vec<egui::Rect> = targets
        .iter()
        .filter_map(|t| match t.kind {
            ObjectKind::Text => blocks.get(t.index).map(|b| xf.user_rect(info, page, b.rect.map(|v| v as f32))),
            ObjectKind::Added => added_boxes
                .get(t.index)
                .copied()
                .flatten()
                .filter(|_| info.pages.get(page).is_some())
                .map(|r| crate::content_ui::screen_rect(xf, info, page, r)),
            ObjectKind::Image => None,
        })
        .collect();
    if preview_band(xf.rect, &boxes).is_some_and(|band| view.look_render.paint(painter, xf, page, band)) {
        return;
    }
    let added: Vec<&pdfcraft_engine::Added> = doc.added().iter().filter(|a| a.page == page).collect();
    for target in targets {
        // Each box as an added text box: a paragraph in its own look over where it is.
        let shown = match target.kind {
            ObjectKind::Text => blocks.get(target.index).and_then(|b| crate::edit_text_ui::paragraph_as_added(xf, info, page, b)),
            ObjectKind::Added => match added.get(target.index).map(|a| &a.content) {
                Some(AddedContent::Text(t)) => Some(t.clone()),
                _ => None,
            },
            ObjectKind::Image => None,
        };
        // A paragraph of several colours or sizes keeps them in the preview (Thai edition).
        let runs = match target.kind {
            ObjectKind::Text => {
                blocks.get(target.index).map_or(Vec::new(), |b| crate::edit_text_ui::paragraph_runs(b, &doc.text_lines(selected_page)))
            }
            _ => Vec::new(),
        };
        // The paragraph's own box and its neighbours' (Thai edition): the preview hides all of its
        // old text, and none of theirs.
        let place = match target.kind {
            ObjectKind::Text => crate::content_ui::PreviewPlace {
                runs,
                source: blocks.get(target.index).map(|b| xf.user_rect(info, page, b.rect.map(|v| v as f32))),
                others: blocks
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != target.index)
                    .map(|(_, b)| xf.user_rect(info, page, b.rect.map(|v| v as f32)))
                    .collect(),
            },
            _ => crate::content_ui::PreviewPlace::default(),
        };
        if let Some(t) = shown {
            crate::content_ui::paint_look_preview(ui, painter, xf, page, info, &t, &place);
        }
    }
}

/// Whether this computer, or every PDF viewer, has the font a PDF names `base_font`: a standard
/// font (or an alias of one, such as Arial), TH Sarabun PSK, or an installed font.
pub(crate) fn font_available(base_font: &str) -> bool {
    pdfcraft_engine::FontFamily::like_font(base_font).is_some()
        || pdfcraft_fonts::Std14::names_standard(base_font)
        || base_font == pdfcraft_fonts::thai_text::INVISIBLE_NAME
}

/// A PDF font name as people read it: without the `ABCDEF+` subset tag.
pub(crate) fn plain_name(base_font: &str) -> &str {
    match base_font.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => base_font,
    }
}

/// The notice for paragraph fonts this computer doesn't have, drawn in `used` instead: which font
/// to install. `missing` holds (font, used) pairs; repeats are said once.
pub(crate) fn missing_font_message(missing: &[(String, String)]) -> Option<String> {
    let mut fonts: Vec<&str> = Vec::new();
    let mut used: Vec<&str> = Vec::new();
    for (font, instead) in missing {
        if !fonts.contains(&font.as_str()) {
            fonts.push(font);
        }
        if !used.contains(&instead.as_str()) {
            used.push(instead);
        }
    }
    let first = fonts.first()?;
    let fonts = fonts.iter().map(|f| format!("\u{201c}{f}\u{201d}")).collect::<Vec<_>>().join(", ");
    let used = used.iter().map(|f| format!("\u{201c}{f}\u{201d}")).collect::<Vec<_>>().join(", ");
    Some(crate::i18n::fmt(
        tl!("{fonts} isn't on this computer, so {used} was used instead. Install {font} and open PdfCraft again for text that matches the original."),
        &[("fonts", &fonts), ("used", &used), ("font", first)],
    ))
}

/// The format painter: the look a click gives the next text box (or, `keep`, every box clicked
/// until Esc).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Painter {
    pub look: AddedText,
    pub keep: bool,
    /// Thai edition: the copied paragraph's parts by colour and size (empty for one look),
    /// given to a paragraph it paints, part by part, from its start.
    pub runs: Vec<pdfcraft_engine::TextRun>,
}

/// Thai edition: `painter`'s look and parts on added text box `index` of `page`: the box in the
/// painter's look, made text of the page with each part in its colour and size. `None` for a
/// picture.
pub(crate) fn paint_runs_on_added(doc: &Document, page: usize, index: usize, painter: &Painter) -> Option<Edit> {
    let added = doc.added().iter().filter(|a| a.page == page).nth(index)?;
    let AddedContent::Text(old) = &added.content else { return None };
    let mut text = old.clone();
    all_of(&painter.look, None).apply(&mut text);
    let page_width = doc.info.pages.get(page).map(|p| f64::from(p.width));
    let text = crate::content_ui::restyled(old, text, page_width);
    let add = Edit::AddStyledText { page, text, runs: painter.runs.clone() };
    Some(Edit::Batch { label: "Edit text".into(), edits: vec![Edit::DeleteContent { page, index }, add] })
}

/// Thai edition: `edit` (the painter's look over one paragraph) with `runs` laid over it from
/// the paragraph's start, each its colour, size, weight, slant and underline, in `family`; parts
/// past the paragraph's end are dropped.
pub(crate) fn with_runs(mut edit: Edit, runs: &[pdfcraft_engine::TextRun], family: pdfcraft_engine::FontFamily) -> Edit {
    if let Edit::EditTextBlock { text, style, .. } = &mut edit {
        let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
        let base = style.size;
        // The parts' faces when they differ from each other or from the paragraph's.
        let face = |r: &pdfcraft_engine::TextRun| (r.bold, r.italic);
        let faces_vary = runs.windows(2).any(|w| face(&w[0]) != face(&w[1]))
            || style.family.is_some_and(|(_, b, i)| runs.iter().any(|r| face(r) != (b, i)))
            // Thai edition: a part in a font of its own.
            || runs.iter().any(|r| r.family.is_some());
        let underlines_vary = runs.windows(2).any(|w| w[0].underline != w[1].underline);
        for run in runs {
            let range = byte(run.chars.start)..byte(run.chars.end);
            if range.start >= range.end {
                continue;
            }
            style.ranges.push(pdfcraft_engine::RangeStyle {
                range,
                family: faces_vary.then_some((run.family.unwrap_or_else(|| style.family.map_or(family, |(f, _, _)| f)), run.bold, run.italic)),
                resource: None,
                size: (Some(run.size) != base && run.size.is_finite() && run.size > 0.0).then_some(run.size),
                color: Some(run.color),
                underline: underlines_vary.then_some(run.underline),
                char_spacing: None,
                scale: None,
                rise: None,
            });
        }
        // The whole paragraph's colour gives way to its parts'.
        if !style.ranges.is_empty() {
            style.color = None;
        }
    }
    edit
}

/// A paragraph's parts as the parts of the box it is turned into (Thai edition), by characters of
/// `text`. None when the paragraph is of one look, or when its parts don't fit the text.
fn turned_runs(text: &str, runs: &[pdfcraft_engine::TextRun]) -> Vec<pdfcraft_engine::AddedRun> {
    let len = text.chars().count();
    if runs.len() < 2 || runs.iter().any(|r| r.chars.end > len || r.chars.start > r.chars.end) {
        return Vec::new();
    }
    if runs.windows(2).all(|w| w[0].same_look(&w[1])) {
        return Vec::new();
    }
    runs.iter()
        .filter(|r| r.chars.start < r.chars.end)
        .map(|r| pdfcraft_engine::AddedRun {
            chars: r.chars.clone(),
            color: r.color,
            size: r.size,
            bold: r.bold,
            italic: r.italic,
            underline: r.underline,
            family: r.family,
            rise: 0.0,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thai edition: a rendered preview covers the page's width around the boxes, with room
    /// above and below for text the change makes larger, and nothing for no boxes.
    #[test]
    fn a_rendered_preview_is_drawn_in_a_band_round_its_boxes() {
        let page = egui::Rect::from_min_max(egui::pos2(100.0, 0.0), egui::pos2(700.0, 900.0));
        let line = egui::Rect::from_min_max(egui::pos2(200.0, 400.0), egui::pos2(500.0, 420.0));
        let band = preview_band(page, &[line]).unwrap();
        assert_eq!(band.x_range(), page.x_range());
        assert!(band.top() <= line.top() - 24.0 && band.bottom() >= line.bottom() + 24.0, "{band:?}");
        let tall = egui::Rect::from_min_max(egui::pos2(200.0, 500.0), egui::pos2(500.0, 600.0));
        let band = preview_band(page, &[line, tall]).unwrap();
        assert!(band.top() <= 200.0 && band.bottom() >= 800.0, "{band:?}");
        assert!(preview_band(page, &[]).is_none());
    }

    #[test]
    fn a_change_touches_only_what_it_names() {
        let look0 = AddedText { size: 12.0, color: [1.0, 0.0, 0.0], bold: true, ..AddedText::default() };
        let after = AddedText { size: 18.0, ..look0.clone() };
        let change = change_between(&look0, &after, None);
        assert_eq!(change, LookPreview { size: Some(18.0), ..Default::default() });
        // Only the size: the paragraph keeps its own font, colour and weight.
        let style = paragraph_style(&look0, &change);
        assert_eq!(style, BlockStyle { size: Some(18.0), ..Default::default() });
        // Bold off alone still names the face, as the paragraph editor does.
        let style = paragraph_style(&look0, &LookPreview { bold: Some(false), ..Default::default() });
        assert_eq!(style.family, Some((look0.family, false, false)));
        assert_eq!((style.size, style.color), (None, None));
        // The painter's whole look over a paragraph that already has it changes nothing.
        assert_eq!(paragraph_style(&look0, &all_of(&look0, None)), BlockStyle::default());
    }

    /// Thai edition: alignment is a change of its own, and a paragraph is aligned inside its box.
    #[test]
    fn alignment_is_passed_on() {
        let look0 = AddedText { size: 12.0, ..AddedText::default() };
        let after = AddedText { align: TextAlign::Center, ..look0.clone() };
        let change = change_between(&look0, &after, None);
        assert_eq!(change, LookPreview { align: Some(TextAlign::Center), ..Default::default() });
        assert_eq!(paragraph_style(&look0, &change), BlockStyle { align: Some(TextAlign::Center), ..Default::default() });
        // Lines aligned on their own, set back to the box's alignment, is a change too.
        let mixed = AddedText { aligns: vec![None, Some(TextAlign::Right)], ..look0.clone() };
        assert_eq!(change_between(&mixed, &look0, None).align, Some(TextAlign::Left));
    }

    /// Thai edition: a paragraph its box remembers justified shows Justify picked, though its one
    /// row fills its box and so sits at the left; without it, that row shows as left.
    #[test]
    fn a_remembered_justified_paragraph_shows_justify() {
        let mut b = pdfcraft_engine::TextBlock {
            text: "One two".into(),
            rect: [100.0, 700.0, 300.0, 712.0],
            base_font: "Helvetica".into(),
            size: 10.0,
            bold: false,
            italic: false,
            color: [0.0; 3],
            rotation: 0.0,
            lines: Vec::new(),
            rows: Vec::new(),
            editor_text: "One two".into(),
            reflow_text: "One two".into(),
            spans: Vec::new(),
            invisible: false,
            underlined: false,
            underlined_parts: Vec::new(),
            group: None,
            frame: Some([100.0, 700.0, 300.0, 712.0]),
            justified: false,
        };
        assert_eq!(rows_align(&b, &[]), TextAlign::Left);
        b.justified = true;
        assert_eq!(rows_align(&b, &[]), TextAlign::Justify);
    }

    /// Thai edition: a new size grows or shrinks a one-line paragraph about its centre, so a word
    /// centred in a table cell stays there instead of growing out to the right and up.
    #[test]
    fn a_resized_paragraph_keeps_its_centre() {
        let content = "BT /F1 16 Tf 200 500 Td (Hardware) Tj ET";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 600 800] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!(
                "<< /Length {} >>
stream
{content}
endstream",
                content.len() + 1
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut pdf = b"%PDF-1.7
"
        .to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(
                format!(
                    "{} 0 obj
{o}
endobj
",
                    i + 1
                )
                .as_bytes(),
            );
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref
0 {}
0000000000 65535 f 
",
                objs.len() + 1
            )
            .as_bytes(),
        );
        for o in offsets {
            pdf.extend_from_slice(
                format!(
                    "{o:010} 00000 n 
"
                )
                .as_bytes(),
            );
        }
        pdf.extend_from_slice(
            format!(
                "trailer
<< /Size {} /Root 1 0 R >>
startxref
{xref}
%%EOF
",
                objs.len() + 1
            )
            .as_bytes(),
        );
        let mut s = pdfcraft_engine::Session::new();
        let id = s.open("cell.pdf", None, std::sync::Arc::new(pdf), None).unwrap();
        let centre = |s: &pdfcraft_engine::Session| {
            let r = s.get(id).unwrap().text_blocks(0)[0].rect;
            [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0]
        };
        let before = centre(&s);
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        for size in [48.0, 8.0] {
            let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { size: Some(size), ..Default::default() }, None).unwrap();
            s.apply(id, edit).unwrap();
            let after = centre(&s);
            assert!((after[0] - before[0]).abs() < 0.5 && (after[1] - before[1]).abs() < 0.5, "at {size} pt: {before:?} → {after:?}");
        }
    }

    /// Thai edition: a paragraph in a box of its own (`/PCBox`, its width dragged or kept) keeps
    /// its place in that box at a new size: grown about its centre, as a word in a table cell
    /// is, a body row picked a size larger jumped left past the margin (the owner's log,
    /// 2026-12-12: "moved -37.5").
    #[test]
    fn a_resized_paragraph_in_its_own_box_stays_put() {
        let content = "/PCBox <</W 400/H 20>> BDC BT /F1 13 Tf 72 500 Td (A body row in a box of its own) Tj ET EMC";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 600 800] >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len() + 1),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for o in offsets {
            pdf.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
        let mut s = pdfcraft_engine::Session::new();
        let id = s.open("box.pdf", None, std::sync::Arc::new(pdf), None).unwrap();
        let b = s.get(id).unwrap().text_blocks(0)[0].clone();
        assert!(b.frame.is_some(), "in a box of its own");
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { size: Some(15.0), ..Default::default() }, None).unwrap();
        let Edit::EditTextBlock { style, .. } = &edit else { panic!("{edit:?}") };
        assert_eq!(style.offset, None, "it stays where its box is");
        s.apply(id, edit).unwrap();
        let after = s.get(id).unwrap().text_blocks(0)[0].rect;
        assert!((after[0] - b.rect[0]).abs() < 0.5, "its left edge {} stays at {}", after[0], b.rect[0]);
    }

    /// Thai edition: the painter lays a copied paragraph's parts over the one it paints, from its
    /// start: "Hard" blue and "ware" black on "Software", the part past its end dropped.
    #[test]
    fn the_painter_lays_each_copied_part_on_the_paragraph() {
        let runs = [
            pdfcraft_engine::TextRun { chars: 0..4, color: [0.0, 0.0, 1.0], size: 12.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 4..8, color: [0.0; 3], size: 12.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 20..30, color: [1.0, 0.0, 0.0], size: 12.0, ..Default::default() },
        ];
        let edit =
            Edit::EditTextBlock { page: 0, block: 3, text: "Software".into(), style: BlockStyle { color: Some([0.5; 3]), ..Default::default() } };
        let Edit::EditTextBlock { style, .. } = with_runs(edit, &runs, pdfcraft_engine::FontFamily::Helvetica) else {
            panic!("still a paragraph edit")
        };
        let parts: Vec<_> = style.ranges.iter().map(|r| (r.range.clone(), r.color, r.size)).collect();
        assert_eq!(parts, vec![(0..4, Some([0.0, 0.0, 1.0]), Some(12.0)), (4..8, Some([0.0; 3]), Some(12.0))]);
        assert_eq!(style.color, None, "the parts' colours, not one for the whole");
    }

    /// Thai edition: the format painter's regular, painted on a paragraph whose first part is
    /// regular and a later one bold, makes all of it regular: judged by the first part alone, the
    /// bold part was left bold.
    #[test]
    fn painting_regular_on_a_partly_bold_paragraph_makes_all_of_it_regular() {
        if pdfcraft_engine::FontFamily::Sarabun.craft(true, false).is_none() {
            return; // built without craft-fonts
        }
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s.create_blank(595.0, 842.0, 1).unwrap();
        let id = s.open("blank.pdf", None, pdf, None).unwrap();
        let text = AddedText {
            text: "โดยหนังสือฉบับนี้".into(),
            rect: [60.0, 600.0, 400.0, 620.0],
            family: pdfcraft_engine::FontFamily::Sarabun,
            size: 16.0,
            ..Default::default()
        };
        s.apply(id, Edit::AddText { page: 0, text: text.clone() }).unwrap();
        s.apply(id, Edit::ReleaseContent { page: 0, index: 0 }).unwrap();
        let b = s.get(id).unwrap().text_blocks(0).remove(0);
        let at = b.editor_text.find("หนังสือ").unwrap();
        let bold = pdfcraft_engine::RangeStyle {
            range: at..at + "หนังสือ".len(),
            family: Some((pdfcraft_engine::FontFamily::Sarabun, true, false)),
            resource: None,
            size: None,
            color: None,
            underline: None,
            char_spacing: None,
            scale: None,
            rise: None,
        };
        s.apply(
            id,
            Edit::EditTextBlock { page: 0, block: 0, text: b.editor_text.clone(), style: BlockStyle { ranges: vec![bold], ..Default::default() } },
        )
        .unwrap();
        assert!(s.get(id).unwrap().text_lines(0).iter().any(|l| l.bold), "a bold part to begin with");
        let regular = AddedText { text: String::new(), ..text };
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &all_of(&regular, None), None).expect("a change");
        let Edit::EditTextBlock { style, .. } = &edit else { panic!("a paragraph edit") };
        assert_eq!(style.family, Some((pdfcraft_engine::FontFamily::Sarabun, false, false)), "the regular face for all of it");
        s.apply(id, edit).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        assert!(lines.iter().all(|l| !l.bold), "all of it regular: {lines:?}");
    }

    /// Thai edition: the painter's look with no underline takes the underline off a paragraph
    /// whose parts have one, as Word's does (the owner's report: a heading painted from a plain
    /// one lost its colours but kept its underlined words).
    #[test]
    fn a_plain_painter_takes_the_underline_off() {
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[200; 16]).unwrap())]).unwrap();
        let id = s.open("scan.pdf", None, pdf, None).unwrap();
        let text = AddedText {
            text: "Hello world".into(),
            rect: [10.0, 10.0, 300.0, 30.0],
            family: pdfcraft_engine::FontFamily::Times,
            size: 14.0,
            ..Default::default()
        };
        let runs = vec![
            pdfcraft_engine::TextRun { chars: 0..5, color: [1.0, 0.0, 0.0], size: 14.0, underline: true, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 5..11, color: [0.0; 3], size: 14.0, ..Default::default() },
        ];
        s.apply(id, Edit::AddStyledText { page: 0, text: text.clone(), runs }).unwrap();
        let parts = |s: &pdfcraft_engine::Session| {
            let doc = s.get(id).unwrap();
            let b = doc.text_blocks(0).remove(0);
            crate::edit_text_ui::paragraph_runs(&b, &doc.text_lines(0)).iter().map(|r| r.underline).collect::<Vec<_>>()
        };
        assert!(parts(&s).contains(&true), "an underlined part to begin with");
        let plain = AddedText { text: String::new(), ..text };
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &all_of(&plain, None), None).expect("a change");
        s.apply(id, with_runs(edit, &[], plain.family)).unwrap();
        let after = parts(&s);
        assert!(!after.contains(&true), "no part underlined: {after:?}");
    }

    /// Thai edition: the painter copies each part's weight, slant and underline too, not only its
    /// colour: "Hard" bold and underlined, "ware" plain, in the copied family.
    #[test]
    fn the_painter_copies_each_parts_weight_and_underline() {
        let runs = [
            pdfcraft_engine::TextRun { chars: 0..4, color: [0.0; 3], size: 12.0, bold: true, underline: true, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 4..8, color: [0.0; 3], size: 12.0, ..Default::default() },
        ];
        let edit = Edit::EditTextBlock { page: 0, block: 0, text: "Software".into(), style: BlockStyle::default() };
        let Edit::EditTextBlock { style, .. } = with_runs(edit, &runs, pdfcraft_engine::FontFamily::Sarabun) else {
            panic!("still a paragraph edit")
        };
        let parts: Vec<_> = style.ranges.iter().map(|r| (r.range.clone(), r.family, r.underline)).collect();
        assert_eq!(
            parts,
            vec![
                (0..4, Some((pdfcraft_engine::FontFamily::Sarabun, true, false)), Some(true)),
                (4..8, Some((pdfcraft_engine::FontFamily::Sarabun, false, false)), Some(false)),
            ]
        );
    }

    /// Thai edition: a larger size given to a one-row paragraph (from Format text or the format
    /// painter) leaves it room to stay one row, but no box wider than its text: kept as its box,
    /// that room ran on over the next box on the row (the owner's report, 2026-11-25).
    #[test]
    fn a_resized_row_keeps_no_box_past_its_text() {
        let content = "BT /F1 20 Tf 72 700 Td (Left box) Tj ET BT /F1 20 Tf 250 700 Td (Right box) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!(
                "<< /Length {} >>
stream
{content}
endstream",
                content.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        ];
        let mut pdf = b"%PDF-1.7
"
        .to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(
                format!(
                    "{} 0 obj
{o}
endobj
",
                    i + 1
                )
                .as_bytes(),
            );
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref
0 {}
0000000000 65535 f 
",
                objects.len() + 1
            )
            .as_bytes(),
        );
        for o in offsets {
            pdf.extend_from_slice(
                format!(
                    "{o:010} 00000 n 
"
                )
                .as_bytes(),
            );
        }
        pdf.extend_from_slice(
            format!(
                "trailer
<< /Size {} /Root 1 0 R >>
startxref
{xref}
%%EOF
",
                objects.len() + 1
            )
            .as_bytes(),
        );
        let mut s = pdfcraft_engine::Session::new();
        let id = s.open("row.pdf", None, std::sync::Arc::new(pdf), None).unwrap();
        let edit = {
            let d = s.get(id).unwrap();
            assert_eq!(d.text_blocks(0).len(), 2, "two boxes on the row");
            let change = LookPreview { size: Some(24.0), ..Default::default() };
            restyle_edit(d, 0, &[ObjectTarget { kind: ObjectKind::Text, index: 0 }], &change, None).expect("a change")
        };
        s.apply(id, edit).unwrap();
        let blocks = s.get(id).unwrap().text_blocks(0);
        let left = blocks.iter().find(|b| b.editor_text == "Left box").expect("still its own box");
        assert!(left.frame.is_none_or(|f| f[2] <= left.rect[2] + 1.0), "no box past its text: {:?} for {:?}", left.frame, left.rect);
        assert!(left.size > 23.0, "it took the size: {}", left.size);
    }

    /// Thai edition: a box set in two fonts gives each part its own font, not one for all (the
    /// owner's report: "หนัง" in one font and the rest in another came out in one font).
    #[test]
    fn the_painter_copies_each_parts_font() {
        use pdfcraft_engine::FontFamily as F;
        let runs = [
            pdfcraft_engine::TextRun { chars: 0..4, color: [0.9, 0.1, 0.1], size: 22.0, bold: true, family: Some(F::Times), ..Default::default() },
            pdfcraft_engine::TextRun { chars: 4..8, color: [0.0; 3], size: 22.0, bold: true, family: Some(F::Sarabun), ..Default::default() },
        ];
        let edit = Edit::EditTextBlock { page: 0, block: 0, text: "Software".into(), style: BlockStyle::default() };
        let Edit::EditTextBlock { style, .. } = with_runs(edit, &runs, F::Sarabun) else { panic!("still a paragraph edit") };
        let parts: Vec<_> = style.ranges.iter().map(|r| (r.range.clone(), r.family)).collect();
        assert_eq!(parts, vec![(0..4, Some((F::Times, true, false))), (4..8, Some((F::Sarabun, true, false)))]);
        // Parts in one font name none: the paragraph's own family stands.
        let same = [
            pdfcraft_engine::TextRun { chars: 0..4, color: [0.9, 0.1, 0.1], size: 22.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 4..8, color: [0.0; 3], size: 22.0, ..Default::default() },
        ];
        let edit = Edit::EditTextBlock { page: 0, block: 0, text: "Software".into(), style: BlockStyle::default() };
        let Edit::EditTextBlock { style, .. } = with_runs(edit, &same, F::Sarabun) else { panic!("still a paragraph edit") };
        assert!(style.ranges.iter().all(|r| r.family.is_none()), "{:?}", style.ranges);
    }

    /// Thai edition: a format of several colours painted on an added box, or a colour given to a
    /// selected part of a box being typed, makes it text of the page with those parts coloured,
    /// and one Undo brings the box back.
    #[test]
    fn parts_painted_or_coloured_on_an_added_box_take_their_colours() {
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[200; 16]).unwrap())]).unwrap();
        let id = s.open("scan.pdf", None, pdf, None).unwrap();
        let text = AddedText { text: "Hardware".into(), rect: [10.0, 10.0, 200.0, 30.0], ..Default::default() };
        s.apply(id, Edit::AddText { page: 0, text: text.clone() }).unwrap();
        let red = |c: [f64; 3]| c[0] > 0.9 && c[1] < 0.1;
        let runs = vec![
            pdfcraft_engine::TextRun { chars: 0..4, color: [1.0, 0.0, 0.0], size: 12.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 4..8, color: [0.0; 3], size: 12.0, ..Default::default() },
        ];
        let painter = Painter { look: text.clone(), keep: false, runs };
        let edit = paint_runs_on_added(s.get(id).unwrap(), 0, 0, &painter).unwrap();
        s.apply(id, edit).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        assert!(s.get(id).unwrap().added().is_empty(), "text of the page now");
        assert!(lines.iter().any(|l| l.text.trim() == "Hard" && red(l.color)), "{lines:?}");
        assert!(lines.iter().any(|l| l.text.trim() == "ware" && !red(l.color)), "{lines:?}");
        s.undo(id).unwrap();
        assert_eq!(s.get(id).unwrap().added().len(), 1, "one Undo brings the box back");
        // A part of a box being typed, coloured red.
        let d = crate::content_ui::TextDraft {
            page: 0,
            index: Some(0),
            rect: text.rect,
            text: "Hardware".into(),
            style: AddedText { text: "Hardware".into(), ..text.clone() },
            focus: true,
            auto: false,
            selection: Some(4..8),
            typing_from: None,
        };
        let (edit, chars) = crate::content_ui::part_styled_draft(&d, &AddedText { color: [1.0, 0.0, 0.0], ..text.clone() }, Some(600.0)).unwrap();
        assert_eq!(chars, 4..8);
        s.apply(id, edit).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        assert!(lines.iter().any(|l| l.text.trim() == "ware" && red(l.color)), "{lines:?}");
        assert!(lines.iter().any(|l| l.text.trim() == "Hard" && !red(l.color)), "{lines:?}");
        let whole = crate::content_ui::TextDraft { selection: Some(0..8), ..d };
        assert!(crate::content_ui::part_styled_draft(&whole, &text, None).is_none(), "all of it: the box's own colour");
    }

    /// Thai edition: a paragraph whose first part is black and the rest red takes black all over
    /// when black, the colour it shows, is picked for it.
    #[test]
    fn picking_the_shown_colour_of_a_mixed_paragraph_colours_all_of_it() {
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[200; 16]).unwrap())]).unwrap();
        let id = s.open("scan.pdf", None, pdf, None).unwrap();
        let text = AddedText { text: "Hardware".into(), rect: [10.0, 10.0, 200.0, 30.0], ..Default::default() };
        let runs = vec![
            pdfcraft_engine::TextRun { chars: 0..4, color: [0.0; 3], size: 12.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 4..8, color: [1.0, 0.0, 0.0], size: 12.0, ..Default::default() },
        ];
        s.apply(id, Edit::AddStyledText { page: 0, text, runs }).unwrap();
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { color: Some([0.0; 3]), ..Default::default() }, None).unwrap();
        s.apply(id, edit).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        assert!(lines.iter().all(|l| l.color[0] < 0.1), "all black: {lines:?}");
        s.undo(id).unwrap();
        // Bold, or a new size, keeps each part's colour.
        for change in [LookPreview { bold: Some(true), ..Default::default() }, LookPreview { size: Some(20.0), ..Default::default() }] {
            let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &change, None).unwrap();
            s.apply(id, edit).unwrap();
            let lines = s.get(id).unwrap().text_lines(0);
            assert!(lines.iter().any(|l| l.text.contains("ware") && l.color[0] > 0.9), "{change:?}: red stays: {lines:?}");
            assert!(lines.iter().any(|l| l.text.contains("Hard") && l.color[0] < 0.1), "{change:?}: black stays: {lines:?}");
            s.undo(id).unwrap();
        }
    }

    /// Thai edition: Bold then Italic on a one-line paragraph with a part of another colour gives
    /// it the width the same text of one colour takes, on one line: the letters are not squeezed
    /// into the old width, and no word falls to a new line.
    #[test]
    fn bold_on_a_mixed_paragraph_widens_it_like_a_plain_one() {
        let mut widths = Vec::new();
        for mixed in [false, true] {
            let mut s = pdfcraft_engine::Session::new();
            let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[200; 16]).unwrap())]).unwrap();
            let id = s.open("scan.pdf", None, pdf, None).unwrap();
            let text = AddedText {
                text: "Dell Latitude 5440".into(),
                rect: [10.0, 10.0, 300.0, 30.0],
                family: pdfcraft_engine::FontFamily::Times,
                size: 14.0,
                ..Default::default()
            };
            let orange = if mixed { [1.0, 0.5, 0.0] } else { [0.0; 3] };
            let runs = vec![
                pdfcraft_engine::TextRun { chars: 0..3, color: [0.0; 3], size: 14.0, ..Default::default() },
                pdfcraft_engine::TextRun { chars: 3..4, color: orange, size: 14.0, ..Default::default() },
                pdfcraft_engine::TextRun { chars: 4..18, color: [0.0; 3], size: 14.0, ..Default::default() },
            ];
            s.apply(id, Edit::AddStyledText { page: 0, text, runs }).unwrap();
            let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
            let before = s.get(id).unwrap().text_blocks(0)[0].rect;
            for change in [LookPreview { bold: Some(true), ..Default::default() }, LookPreview { italic: Some(true), ..Default::default() }] {
                let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &change, None).unwrap();
                s.apply(id, edit).unwrap();
            }
            let blocks = s.get(id).unwrap().text_blocks(0);
            assert_eq!(blocks.len(), 1);
            let b = &blocks[0];
            assert_eq!(b.rows.len(), 1, "one line: {:?}", b.editor_text);
            assert!((b.rect[1] - before[1]).abs() < 1.0, "on its line");
            widths.push(b.rect[2] - b.rect[0]);
        }
        assert!((widths[0] - widths[1]).abs() < 0.5, "plain and mixed alike: {widths:?}");
    }

    /// Thai edition: Italic for all of "Dell Latitude 5440", with "Dell" red and "Latitude" green and
    /// bold, makes every part italic and keeps "Latitude" bold. The weight was taken from the first
    /// part for all of them: "Latitude" lost its bold, or was drawn in another face.
    #[test]
    fn italic_for_a_mixed_paragraph_keeps_a_bold_part_bold() {
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[200; 16]).unwrap())]).unwrap();
        let id = s.open("scan.pdf", None, pdf, None).unwrap();
        let text = AddedText {
            text: "Dell Latitude 5440".into(),
            rect: [10.0, 10.0, 300.0, 30.0],
            family: pdfcraft_engine::FontFamily::Times,
            size: 14.0,
            ..Default::default()
        };
        let (red, green) = ([0.9, 0.1, 0.1], [0.1, 0.6, 0.3]);
        let runs = vec![
            pdfcraft_engine::TextRun { chars: 0..5, color: red, size: 14.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 5..13, color: green, size: 14.0, bold: true, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 13..18, color: [0.0; 3], size: 14.0, ..Default::default() },
        ];
        s.apply(id, Edit::AddStyledText { page: 0, text, runs }).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        assert!(lines.iter().any(|l| l.text.contains("Latitude") && l.bold), "set up bold: {lines:?}");
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { italic: Some(true), ..Default::default() }, None).unwrap();
        s.apply(id, edit).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        let line = |w: &str| lines.iter().find(|l| l.text.contains(w)).unwrap_or_else(|| panic!("{w}: {lines:?}"));
        assert!(lines.iter().filter(|l| !l.text.trim().is_empty()).all(|l| l.italic), "all italic: {lines:?}");
        assert!(line("Latitude").bold && !line("Dell").bold && !line("5440").bold, "only Latitude bold: {lines:?}");
        assert_eq!((line("Dell").color, line("Latitude").color), (red, green), "colours kept: {lines:?}");
        assert!((line("Latitude").size - 14.0).abs() < 0.1, "its size: {lines:?}");
    }

    /// Thai edition: a paragraph of several colours set in an installed font (whose widths aren't
    /// read back) keeps its width when underlined, and then takes a new size all through, in
    /// that font. Skipped on a machine without Tahoma.
    #[test]
    fn underline_and_size_on_a_mixed_paragraph_in_an_installed_font() {
        let Some(i) = pdfcraft_fonts::installed_families().iter().position(|f| f.name == "Tahoma") else {
            eprintln!("skipped: Tahoma isn't installed");
            return;
        };
        let tahoma = pdfcraft_engine::FontFamily::Installed(u16::try_from(i).unwrap());
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s.create_from_images(&[("scan.png".into(), pdfcraft_engine::export::encode_png(2, 2, &[200; 16]).unwrap())]).unwrap();
        let id = s.open("scan.pdf", None, pdf, None).unwrap();
        let text = AddedText {
            text: "Dell Latitude 5440".into(),
            rect: [10.0, 10.0, 300.0, 30.0],
            family: pdfcraft_engine::FontFamily::Times,
            size: 14.0,
            ..Default::default()
        };
        let runs = vec![
            pdfcraft_engine::TextRun { chars: 0..5, color: [0.0; 3], size: 14.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 5..9, color: [1.0, 0.4, 0.7], size: 14.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 9..18, color: [0.0; 3], size: 14.0, ..Default::default() },
        ];
        s.apply(id, Edit::AddStyledText { page: 0, text, runs }).unwrap();
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        // Tahoma chosen in Format text, as the owner did.
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { family: Some(tahoma), ..Default::default() }, None).unwrap();
        s.apply(id, edit).unwrap();
        let width = |s: &pdfcraft_engine::Session| {
            let blocks = s.get(id).unwrap().text_blocks(0);
            assert_eq!(blocks.len(), 1, "one paragraph: {:?}", blocks.iter().map(|b| &b.text).collect::<Vec<_>>());
            blocks[0].rect[2] - blocks[0].rect[0]
        };
        let before = width(&s);
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { underline: Some(true), ..Default::default() }, None).unwrap();
        s.apply(id, edit).unwrap();
        let after = width(&s);
        assert!((after - before).abs() < before * 0.05, "underlined, the same width: {before} -> {after}");
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { size: Some(20.0), ..Default::default() }, None).unwrap();
        s.apply(id, edit).unwrap();
        let lines = s.get(id).unwrap().text_lines(0);
        assert!(lines.iter().all(|l| (l.size - 20.0).abs() < 0.1 && l.base_font.contains("Tahoma")), "all 20 pt Tahoma: {lines:?}");
    }

    /// Thai edition: a paragraph in a font installed on this machine is drawn again from that font
    /// when it is only underlined or resized (its embedded subsets drew some letters in another
    /// face), keeping each part's colour; growing near the page's left edge, it stays on the page.
    /// Skipped on a machine without Tahoma.
    #[test]
    fn an_installed_font_paragraph_is_redrawn_from_its_font() {
        let Some(i) = pdfcraft_fonts::installed_families().iter().position(|f| f.name == "Tahoma") else {
            eprintln!("skipped: Tahoma isn't installed");
            return;
        };
        let tahoma = pdfcraft_engine::FontFamily::Installed(u16::try_from(i).unwrap());
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s
            .create_from_images(&[("page.png".into(), pdfcraft_engine::export::encode_png(400, 120, &vec![255u8; 400 * 120 * 4]).unwrap())])
            .unwrap();
        let id = s.open("page.pdf", None, pdf, None).unwrap();
        let text = AddedText {
            text: "Hardware".into(),
            rect: [4.0, 10.0, 300.0, 30.0],
            family: pdfcraft_engine::FontFamily::Times,
            size: 20.0,
            ..Default::default()
        };
        let runs = vec![
            pdfcraft_engine::TextRun { chars: 0..1, color: [1.0, 0.5, 0.0], size: 20.0, ..Default::default() },
            pdfcraft_engine::TextRun { chars: 1..8, color: [0.0; 3], size: 20.0, ..Default::default() },
        ];
        s.apply(id, Edit::AddStyledText { page: 0, text, runs }).unwrap();
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &LookPreview { family: Some(tahoma), ..Default::default() }, None).unwrap();
        s.apply(id, edit).unwrap();
        for change in [LookPreview { underline: Some(true), ..Default::default() }, LookPreview { size: Some(40.0), ..Default::default() }] {
            let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &change, None).unwrap();
            let Edit::EditTextBlock { style, .. } = &edit else { panic!("a paragraph edit") };
            assert_eq!(style.family.map(|f| f.0), Some(tahoma), "{change:?}: drawn again from Tahoma");
            s.apply(id, edit).unwrap();
            let lines = s.get(id).unwrap().text_lines(0);
            assert!(lines.iter().any(|l| l.text.starts_with('H') && l.color[0] > 0.9), "{change:?}: the orange H stays: {lines:?}");
            assert!(lines.iter().all(|l| l.rect[0] >= -0.5), "{change:?}: on the page: {lines:?}");
        }
    }

    /// Thai edition: a paragraph in an installed font with a part in another installed font keeps
    /// that part's font when it is aligned, resized or coloured: drawn again from the paragraph's
    /// font, "(WI-…)" set in Curlz MT came back in the font of its first part. Skipped on a
    /// machine without Tahoma and Verdana.
    #[test]
    fn a_part_in_a_font_of_its_own_keeps_it_when_the_paragraph_is_restyled() {
        let installed = pdfcraft_fonts::installed_families();
        let find =
            |name: &str| installed.iter().position(|f| f.name == name).map(|i| pdfcraft_engine::FontFamily::Installed(u16::try_from(i).unwrap()));
        let (Some(tahoma), Some(verdana)) = (find("Tahoma"), find("Verdana")) else {
            eprintln!("skipped: Tahoma or Verdana isn't installed");
            return;
        };
        let mut s = pdfcraft_engine::Session::new();
        let pdf = s
            .create_from_images(&[("page.png".into(), pdfcraft_engine::export::encode_png(400, 120, &vec![255u8; 400 * 120 * 4]).unwrap())])
            .unwrap();
        let id = s.open("page.pdf", None, pdf, None).unwrap();
        let text =
            AddedText { text: "Manual (WI-01) applies".into(), rect: [10.0, 10.0, 380.0, 30.0], family: tahoma, size: 14.0, ..Default::default() };
        let run = |chars: std::ops::Range<usize>, family| pdfcraft_engine::TextRun {
            chars,
            color: [0.0; 3],
            size: 14.0,
            family: Some(family),
            ..Default::default()
        };
        let runs = vec![run(0..7, tahoma), run(7..14, verdana), run(14..22, tahoma)];
        s.apply(id, Edit::AddStyledText { page: 0, text, runs }).unwrap();
        let target = [ObjectTarget { kind: ObjectKind::Text, index: 0 }];
        let fonts = |s: &pdfcraft_engine::Session| {
            let lines = s.get(id).unwrap().text_lines(0);
            let of = |start: &str| lines.iter().find(|l| l.text.trim_start().starts_with(start)).map(|l| l.base_font.clone()).unwrap_or_default();
            (of("Manual"), of("(WI"), lines.iter().map(|l| (l.text.clone(), l.base_font.clone())).collect::<Vec<_>>())
        };
        let (manual, wi, all) = fonts(&s);
        assert!(manual.contains("Tahoma") && wi.contains("Verdana"), "as set: {all:?}");
        for change in [
            LookPreview { align: Some(pdfcraft_engine::TextAlign::Left), ..Default::default() },
            LookPreview { size: Some(16.0), ..Default::default() },
            LookPreview { color: Some([0.0, 0.0, 1.0]), ..Default::default() },
        ] {
            let edit = restyle_edit(s.get(id).unwrap(), 0, &target, &change, None).unwrap();
            s.apply(id, edit).unwrap();
            let (manual, wi, all) = fonts(&s);
            assert!(manual.contains("Tahoma"), "{change:?}: the paragraph stays Tahoma: {all:?}");
            assert!(wi.contains("Verdana"), "{change:?}: the part stays Verdana: {all:?}");
        }
    }

    #[test]
    fn missing_fonts_are_named_once_without_subset_tags() {
        assert_eq!(plain_name("ABCDEF+AngsanaNew-Bold"), "AngsanaNew-Bold");
        assert_eq!(plain_name("Abc+Def"), "Abc+Def");
        assert!(missing_font_message(&[]).is_none());
        let message = missing_font_message(&[
            ("AngsanaNew".into(), "TH Sarabun PSK".into()),
            ("AngsanaNew".into(), "TH Sarabun PSK".into()),
            ("CordiaNew".into(), "TH Sarabun PSK".into()),
        ])
        .unwrap();
        assert_eq!(message.matches("AngsanaNew").count(), 2, "{message}");
        assert_eq!(message.matches("TH Sarabun PSK").count(), 1, "{message}");
        assert!(message.contains("CordiaNew"), "{message}");
    }

    #[test]
    fn standard_and_installed_fonts_need_no_install() {
        assert!(font_available("Helvetica-Bold"));
        assert!(font_available("ABCDEF+ArialMT"));
        assert!(!font_available("ABCDEF+NoSuchHouseFont-Bold"));
    }
}
