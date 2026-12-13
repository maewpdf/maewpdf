//! Format text, laid out as Acrobat's panel: the font across the panel; size, colour, lists and
//! alignment; bold, italic, underline, superscript and subscript; line and paragraph spacing;
//! horizontal scale and character spacing. One panel serves a paragraph being edited (with the
//! fonts already on its page and the spacing controls) and added text (the standard families,
//! size, colour, style with underline, alignment, line spacing and character spacing). What PdfCraft can't apply yet (lists,
//! paragraph spacing, or superscript, subscript and scale for added text) is shown
//! disabled and says so.
//!
//! The icons are Lucide's (AGENTS.md §1); only the arrangement follows Acrobat.

use crate::widgets::Tip as _;
use egui::{Align, Color32, CornerRadius, Layout, Rect, Sense, Stroke, vec2};
use pdfcraft_engine::text_script::Script;
use pdfcraft_engine::{AddedText, FontFamily, TextAlign};

use crate::edit_text_ui::Extras;
use crate::theme::Tokens;
use crate::{icons, widgets};

/// A font picked from the font list. The caller applies it, since keeping the paragraph's own
/// font also means restoring the family it started with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FontChoice {
    /// The fonts the paragraph already uses.
    KeepSource,
    /// One of the page's fonts, by resource name.
    Resource(String),
    /// A standard family.
    Family(FontFamily),
    /// Load font…: pick a font file.
    Load,
    /// A font file installed on this computer.
    Installed(std::path::PathBuf),
}

/// What the font list offers and shows.
pub(crate) struct Fonts<'a> {
    /// The fonts on the paragraph's page (resource, face); `None` for added text, which has the
    /// standard families only.
    pub sources: Option<&'a [(String, String)]>,
    /// The name the list shows for the current choice.
    pub shown: String,
    pub mixed_size: bool,
    /// The text's direction can be chosen (Thai edition): added text, and selected boxes.
    pub directions: bool,
    /// Its horizontal scale can be set (Thai edition): a paragraph of the page, open or selected.
    /// Added text has no scale of its own.
    pub scale: bool,
}

/// Text being typed in, for the alignment buttons: with some of it selected, they show and set the
/// alignment of the paragraphs (lines between `\n`s) the selection touches; with none, the box's.
pub(crate) struct Paragraphs<'a> {
    pub text: &'a str,
    /// A byte range of `text`; empty or `None` is nothing selected.
    pub selection: Option<std::ops::Range<usize>>,
    /// The box's own alignment is known (added text), so a paragraph set to it keeps no entry of its
    /// own. An edited paragraph's alignment is only guessed from where its rows sit: its rows keep
    /// every alignment set.
    pub tidy: bool,
    /// Thai edition: superscript and subscript raise or lower the selection (the PDF's text rise)
    /// rather than swap its characters for Unicode's raised forms: whether the selection is
    /// raised (`Some(Some(Super))`), lowered, or on the line (`Some(None)`). `None`: the
    /// characters say, as before.
    pub raised: Option<Option<Script>>,
}

impl Paragraphs<'_> {
    /// The paragraphs a selection touches, or `None` with nothing selected.
    fn selected(&self) -> Option<std::ops::RangeInclusive<usize>> {
        self.selection.clone().filter(|r| !r.is_empty()).map(|r| pdfcraft_engine::paragraph_align::selected(self.text, r))
    }

    /// The alignment the buttons show: the first selected paragraph's, or the box's.
    fn shown(&self, look: &AddedText) -> TextAlign {
        self.selected().map_or(look.align, |which| look.paragraph_align(*which.start()))
    }

    /// `align` picked: for the selected paragraphs, or the whole box (dropping theirs).
    fn choose(&self, look: &mut AddedText, align: TextAlign) {
        if !self.tidy && self.selected().is_some() {
            return;
        }
        match self.selected() {
            Some(which) => {
                let count = pdfcraft_engine::paragraph_align::count(self.text);
                look.aligns = pdfcraft_engine::paragraph_align::set(&look.aligns, count, which, align, self.tidy.then_some(look.align));
            }
            None => {
                look.align = align;
                look.aligns.clear();
            }
        }
    }
}

/// The alignment a click on `picked` gives when `shown` is the one picked now (Thai edition): as a
/// word processor's buttons, picking the alignment already picked again takes it off, back to
/// the left. Left picked again stays left.
fn toggled_align(shown: TextAlign, picked: TextAlign) -> TextAlign {
    if shown == picked { TextAlign::Left } else { picked }
}

/// What the panel changed: the style (in place) and a font picked from the list.
#[derive(Default)]
pub(crate) struct Outcome {
    pub changed: bool,
    pub size_committed: bool,
    pub font: Option<FontChoice>,
    /// Superscript or Subscript was clicked, for the selected paragraphs' text.
    pub script: Option<Script>,
    /// A colour swatch was clicked, even the one already shown (Thai edition).
    pub colour_picked: bool,
    /// An alignment was clicked, even the one already shown (Thai edition): Align left on a row
    /// with room left of it in its box takes it to the box's left edge.
    pub align_picked: bool,
}

// Thai edition: tighter than single too, down to the engine's least (0.5): the owner could only
// spread lines apart.
const LINE_SPACINGS: [f64; 11] = [0.5, 0.7, 0.8, 0.9, 1.0, 1.15, 1.2, 1.5, 2.0, 2.5, 3.0];
const SCALES: [f64; 8] = [50.0, 75.0, 90.0, 100.0, 110.0, 125.0, 150.0, 200.0];
const CHAR_SPACINGS: [f64; 8] = [-1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0, 5.0];
/// A row's height: the tallest control in it (the 30 pt icon buttons). Every control is centred
/// on the row, whatever its own height, so lists, swatches and buttons line up (#3037).
const ROW: f32 = 30.0;
/// The gap between a row's controls.
const GAP: f32 = 6.0;
/// The icon naming a list or field ([`labelled_icon`]).
const LABEL_ICON: f32 = 22.0;
/// The button beside a number field that opens its list of common values: just an arrow, so the
/// field keeps the room its value needs.
const PRESET_LIST: f32 = 22.0;
/// The column of a number field's step arrows (Thai edition), out of the field's own room: the
/// pane keeps its narrowest width, and "-5.0 pt" still fits beside them.
const STEPPER: f32 = 12.0;
/// The room a number field keeps for its value ("-5.0 pt"), beside the arrow in its box.
const NUMBER_MIN: f32 = 52.0;
/// The size field's room in the row (the edition's size box: its value and its arrow).
const SIZE_FIELD: f32 = 62.0;
/// The least width the panel's widest rows need, which sets how narrow the Tools pane may be
/// dragged. Size and alignment: the size field and its arrow (in their box), the swatch, the
/// divider, three 30 pt buttons, and the gaps between those six. The spacing rows: two icons and
/// two number fields with their arrows (in a box each), the space between the columns, and four
/// gaps.
pub(crate) const MIN_ROW: f32 = {
    let size_row = (SIZE_FIELD + PRESET_LIST + 2.0) + 28.0 + 9.0 + 3.0 * 30.0 + 5.0 * GAP;
    let spacing_row = 2.0 * LABEL_ICON + 2.0 * (NUMBER_MIN + PRESET_LIST + 2.0) + 8.0 + 4.0 * GAP;
    if size_row > spacing_row { size_row } else { spacing_row }
};
/// What can be typed: horizontal scale in percent, character spacing in points.
const SCALE_RANGE: std::ops::RangeInclusive<f64> = 10.0..=400.0;
const CHAR_SPACING_RANGE: std::ops::RangeInclusive<f64> = -5.0..=50.0;

/// The family a font of the file is shown as (its name in "Fonts in this file"), to preview it in:
/// an installed or bundled family of that name, or the standard family it starts with
/// ("Times New Roman" not installed: Times).
fn family_named(face: &str) -> Option<pdfcraft_engine::FontFamily> {
    let squeezed = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let name = squeezed(face);
    pdfcraft_engine::FontFamily::like_font(face)
        .or_else(|| pdfcraft_engine::FontFamily::bundled().into_iter().find(|f| name.starts_with(&squeezed(f.label()))))
}

/// A number as the lists show it: no trailing zeros ("1.2", "100", "-0.5").
fn number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub(crate) fn panel(
    ui: &mut egui::Ui,
    t: &Tokens,
    look: &mut AddedText,
    extras: Option<&mut Extras>,
    fonts: Fonts,
    paragraphs: Option<Paragraphs>,
) -> Outcome {
    let before = (look.clone(), extras.as_deref().copied());
    let mut out = Outcome::default();
    // What the pointer rests on, previewed on the text (Thai edition).
    let mut hover = crate::content_ui::LookPreview::default();
    widgets::section_title(ui, tl!("Format text"));

    // The font, across the panel.
    ui.spacing_mut().combo_height = 360.0;
    let width = ui.available_width();
    let font_resp = outlined(ui, |ui| {
        craft_ui::ComboBox::from_id_salt("format-font")
            .selected_text(fonts.shown.as_str())
            .width(width)
            .height(360.0)
            // Typing in the font search must not close the list (Thai edition).
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                // Thai edition: one search box on top, for the document's own fonts (listed first)
                // and the standard families, TH Sarabun PSK and the families installed on this
                // machine, as Add text has always offered them.
                let search = ui.make_persistent_id("format-font-search");
                let mut source_choice = None;
                let mut source_hover = None;
                let above = |ui: &mut egui::Ui, want: &str| {
                    let Some(sources) = fonts.sources else { return };
                    let shown: Vec<&(String, String)> = sources
                        .iter()
                        .filter(|(r, face)| !r.starts_with("PCApproved") && (want.is_empty() || face.to_lowercase().contains(want)))
                        .collect();
                    if want.is_empty() && ui.selectable_label(false, tl!("Keep source fonts")).clicked() {
                        source_choice = Some(FontChoice::KeepSource);
                    }
                    if !shown.is_empty() {
                        ui.label(egui::RichText::new(tl!("Fonts in this file")).small().color(ui.visuals().weak_text_color()));
                    }
                    for (resource, face) in shown {
                        let resp = ui.selectable_label(false, face);
                        // Previewed in its family, as the fonts listed below are (the owner,
                        // 2026-12-11: hovering a font of the file previewed nothing).
                        if resp.hovered() {
                            source_hover = family_named(face);
                        }
                        if resp.clicked() {
                            source_choice = Some(FontChoice::Resource(resource.clone()));
                            ui.close();
                        }
                    }
                    ui.separator();
                };
                let family =
                    crate::content_ui::family_list_with(ui, search, fonts.sources.is_none().then_some(look.family), &mut hover.family, above);
                if let Some(choice) = source_choice {
                    out.font = Some(choice);
                }
                if hover.family.is_none() {
                    hover.family = source_hover;
                }
                if let Some(f) = family {
                    out.font = Some(FontChoice::Family(f));
                }
                if fonts.sources.is_some() {
                    ui.separator();
                    if ui.selectable_label(false, tl!("Load font…")).clicked() {
                        out.font = Some(FontChoice::Load);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    ui.menu_button(tl!("Installed fonts…"), |ui| {
                        ui.set_min_width(260.0);
                        let reload = ui.button(tl!("Reload")).clicked();
                        match crate::files::installed_font_files(ui.ctx(), reload) {
                            Some(list) if list.is_empty() => {
                                ui.label(tl!("No openly licensed document fonts found. Load a font file."));
                            }
                            Some(list) => {
                                let search_id = ui.scope_id().with("installed-font-search");
                                let mut query = ui.data(|d| d.get_temp::<String>(search_id)).unwrap_or_default();
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                                    crate::icons::paint(ui, icon_rect, "search", 13.0, ui.visuals().text_color().gamma_multiply(0.6));
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut query).hint_text(tl!("Search…")).desired_width(ui.available_width() - 8.0),
                                    );
                                    if resp.changed() {
                                        ui.data_mut(|d| d.insert_temp(search_id, query.clone()));
                                    }
                                });
                                ui.separator();

                                let query_lower = query.trim().to_lowercase();
                                let mut families: std::collections::BTreeMap<&str, Vec<&pdfcraft_engine::text_fonts::FontFile>> =
                                    std::collections::BTreeMap::new();
                                for font in &list {
                                    if query_lower.is_empty()
                                        || font.family.to_lowercase().contains(&query_lower)
                                        || font.face.to_lowercase().contains(&query_lower)
                                    {
                                        families.entry(&font.family).or_default().push(font);
                                    }
                                }

                                if families.is_empty() {
                                    ui.label(tl!("No openly licensed document fonts found. Load a font file."));
                                } else {
                                    egui::ScrollArea::vertical().max_height(350.0).show(ui, |ui| {
                                        for (family, faces) in families {
                                            if faces.len() == 1 {
                                                if let Some(&font) = faces.first() {
                                                    let label =
                                                        if font.face != font.family && !font.face.is_empty() { font.face.as_str() } else { family };
                                                    if ui.button(label).clicked() {
                                                        out.font = Some(FontChoice::Installed(font.path.clone()));
                                                        ui.close();
                                                    }
                                                }
                                            } else {
                                                ui.menu_button(family, |ui| {
                                                    ui.set_min_width(180.0);
                                                    for font in faces {
                                                        let label = font
                                                            .face
                                                            .strip_prefix(family)
                                                            .map(str::trim)
                                                            .filter(|s| !s.is_empty())
                                                            .unwrap_or(&font.face);
                                                        if ui.button(label).clicked() {
                                                            out.font = Some(FontChoice::Installed(font.path.clone()));
                                                            ui.close();
                                                        }
                                                    }
                                                });
                                            }
                                        }
                                    });
                                }
                            }
                            None => {
                                ui.label(tl!("Finding document fonts…"));
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
            })
            .response
    });
    font_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), tl!("Font")));
    font_resp.tip(format!("{}\n{}", tl!("Font"), tl!("Thai and Arabic use regular fallback fonts when available.")));
    ui.add_space(4.0);

    // Size and colour | bullets, numbering and alignment.
    let mut size_committed = false;
    let mut colour_picked = false;
    let mut align_picked = false;
    row(ui, |ui| {
        // Any size from 1 to 500 pt can be typed, with the usual ones in a list (Thai edition).
        size_committed = crate::content_ui::size_control(ui, &mut look.size, &mut hover.size, fonts.mixed_size);
        let swatch = colour_button(ui, t, look.color);
        egui::Popup::menu(&swatch).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            if let Some(picked) = crate::comments::swatch_grid_hover(ui, Some(look.color), &mut hover.color) {
                // Drops a gray or CMYK ink the new colour isn't the look of (#6440).
                look.set_color(picked);
                colour_picked = true;
                ui.close();
            }
        });
        let (sep, _) = ui.allocate_exact_size(vec2(9.0, 26.0), Sense::hover());
        ui.painter().vline(sep.center().x, sep.y_range().shrink(3.0), Stroke::new(1.0, t.divider));
        planned(ui, "list", tl!("Bulleted list"));
        planned(ui, "list-ordered", tl!("Numbered list"));
        let shown = paragraphs.as_ref().map_or(look.align, |p| p.shown(look));
        let current = match shown {
            TextAlign::Left => "align-left",
            TextAlign::Center => "align-center",
            TextAlign::Right => "align-right",
            TextAlign::Justify => "align-justify",
        };
        let supported = paragraphs.as_ref().is_none_or(|p| p.tidy || p.selected().is_none());
        let align = ui
            .add_enabled_ui(supported, |ui| icons::button(ui, current, 30.0, false, tl!("Alignment")))
            .inner
            .on_disabled_hover_text(format!("{} — {}", tl!("Alignment"), tl!("Planned")));
        let align = flyout(ui, t, align);
        egui::Popup::menu(&align).show(|ui| {
            ui.horizontal(|ui| {
                for (a, icon, tip) in [
                    (TextAlign::Left, "align-left", tl!("Align left")),
                    (TextAlign::Center, "align-center", tl!("Centre")),
                    (TextAlign::Right, "align-right", tl!("Align right")),
                    (TextAlign::Justify, "align-justify", tl!("Justify")),
                ] {
                    if icons::button(ui, icon, 30.0, shown == a, tip).clicked() {
                        align_picked = true;
                        let a = toggled_align(shown, a);
                        match &paragraphs {
                            Some(p) => p.choose(look, a),
                            None => {
                                look.align = a;
                                look.aligns.clear();
                            }
                        }
                        ui.close();
                    }
                }
            });
        });
    });

    // Bold, italic, underline, superscript, subscript.
    let mut extras = extras;
    row(ui, |ui| {
        let bold = icons::button(ui, "bold", 30.0, look.bold, tl!("Bold"));
        if bold.clicked() {
            look.bold = !look.bold;
        }
        hover.bold = toggle_preview(ui, &bold, look.bold);
        let italic = icons::button(ui, "italic", 30.0, look.italic, tl!("Italic"));
        if italic.clicked() {
            look.italic = !look.italic;
        }
        hover.italic = toggle_preview(ui, &italic, look.italic);
        match extras.as_deref_mut() {
            Some(e) => {
                let underline = icons::button(ui, "underline", 30.0, e.underline, tl!("Underline"));
                if underline.clicked() {
                    e.underline = !e.underline;
                }
                hover.underline = toggle_preview(ui, &underline, e.underline);
            }
            None => {
                let underline = icons::button(ui, "underline", 30.0, look.underline, tl!("Underline"));
                if underline.clicked() {
                    look.underline = !look.underline;
                }
                hover.underline = toggle_preview(ui, &underline, look.underline);
            }
        }
        if let Some(p) = &paragraphs {
            for (script, icon, tip) in [(Script::Super, "superscript", tl!("Superscript")), (Script::Sub, "subscript", tl!("Subscript"))] {
                let on = match p.raised {
                    Some(raised) => raised == Some(script),
                    None => pdfcraft_engine::text_script::is_in(p.text, p.selection.as_ref(), script),
                };
                if icons::button(ui, icon, 30.0, on, tip).clicked() {
                    out.script = Some(script);
                }
            }
        } else {
            planned(ui, "superscript", tl!("Superscript"));
            planned(ui, "subscript", tl!("Subscript"));
        }
    });

    // Line and paragraph spacing; horizontal scale and character spacing: two columns, each an
    // icon and its control, `half` wide.
    // From the font list's width, not what is left now: a row above that overflows (a long
    // translation of "Mixed" in the size field) widens the panel's layout.
    let half = ((width - 2.0 * LABEL_ICON - 8.0 - 3.0 * GAP) / 2.0).max(40.0);
    let editing = extras.is_some();
    let mut fallback = Extras::default();
    let e = extras.as_deref_mut().unwrap_or(&mut fallback);
    // Added text has line spacing of its own too (Thai edition).
    {
        row(ui, |ui| {
            let label = labelled_icon(ui, t, "arrow-up-down", tl!("Line spacing"));
            let own = tl!("Auto").to_string();
            let line_spacing = if editing { &mut e.line_spacing } else { &mut look.line_spacing };
            let shown = if *line_spacing == 0.0 { own.clone() } else { number(*line_spacing) };
            outlined(ui, |ui| {
                // The column is `half` wide in every language: a longer "Auto" is cut short (the
                // menu and the tooltip have it whole).
                ui.set_max_width(half);
                let spacing_resp = craft_ui::ComboBox::from_id_salt("format-line-spacing")
                    .selected_text(centred(ui, &shown))
                    .width(half)
                    .wrap_mode(egui::TextWrapMode::Truncate)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(line_spacing, 0.0, own.as_str());
                        for v in LINE_SPACINGS {
                            ui.selectable_value(line_spacing, v, number(v));
                        }
                    })
                    .response
                    .labelled_by(label.id);
                spacing_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), tl!("Line spacing")));
                spacing_resp.tip(&shown);
            });
            ui.add_space(8.0);
            ui.add_enabled_ui(false, |ui| {
                let label = labelled_icon(ui, t, "pilcrow", tl!("Paragraph spacing"));
                let tip = format!("{} — {}", tl!("Paragraph spacing"), tl!("Planned"));
                let _ = outlined(ui, |ui| {
                    craft_ui::ComboBox::from_id_salt("format-paragraph-spacing")
                        .selected_text(centred(ui, "0"))
                        .width(half)
                        .show_ui(ui, |_| {})
                        .response
                        .labelled_by(label.id)
                        .disabled_tip(tip)
                });
            });
        });
    }
    // Which way added text runs (Thai edition).
    if fonts.directions {
        row(ui, |ui| {
            // Named in words, not only an icon: the owner couldn't find it by its icon. Where the
            // words would squeeze the list (a long translation in a narrow pane), the icon alone.
            labelled_icon(ui, t, "type", tl!("Text direction"));
            let caption = egui::RichText::new(tl!("Text direction")).color(t.text_muted);
            let words = ui
                .fonts_mut(|f| f.layout_no_wrap(tl!("Text direction").to_owned(), egui::TextStyle::Body.resolve(ui.style()), t.text_muted).size().x);
            if ui.available_width() - words - GAP >= 100.0 {
                ui.label(caption);
            }
            let width = ui.available_width().max(0.0);
            use pdfcraft_engine::TextDirection;
            let name = |d: TextDirection| match d {
                TextDirection::Horizontal => tl!("Horizontal"),
                TextDirection::Stacked => tl!("Vertical, letters upright"),
                TextDirection::Rotated => tl!("Vertical, turned 90°"),
            };
            let resp = outlined(ui, |ui| {
                // Kept to the room left in the row: a long name is cut short (the menu has it whole).
                ui.set_max_width(width);
                craft_ui::ComboBox::from_id_salt("format-text-direction")
                    .selected_text(centred(ui, name(look.direction)))
                    .width(width)
                    .wrap_mode(egui::TextWrapMode::Truncate)
                    .show_ui(ui, |ui| {
                        for d in [TextDirection::Horizontal, TextDirection::Stacked, TextDirection::Rotated] {
                            ui.selectable_value(&mut look.direction, d, name(d));
                        }
                    })
                    .response
            });
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), tl!("Text direction")));
        });
    }
    // Any value the engine takes can be typed; the lists hold the common ones. Added text has
    // character spacing of its own (#4245), but no scale yet.
    row(ui, |ui| {
        ui.add_enabled_ui(editing && fonts.scale, |ui| {
            // Thai edition: the two fields look alike (owner's report), so each says what it does.
            let tip = format!(
                "{}\n{}",
                tl!("Horizontal scale"),
                tl!("Stretches or squeezes the letters sideways: under 100 % narrower, over 100 % wider. Their height stays the same.")
            );
            let label = labelled_icon_tip(ui, t, "move-horizontal", tl!("Horizontal scale"), &tip);
            let scale = Number { value: &mut e.scale, range: SCALE_RANGE, speed: 1.0, suffix: " %" };
            number_with_presets(ui, scale, &SCALES, half, (label.id, tl!("Horizontal scale"), &tip));
        });
        ui.add_space(8.0);
        let tip = format!(
            "{}\n{}",
            tl!("Character spacing"),
            tl!("The gap between letters, in points: under 0 they move closer, over 0 they spread apart. The letters keep their shape.")
        );
        let label = labelled_icon_tip(ui, t, "arrow-left-right", tl!("Character spacing"), &tip);
        let value = if editing { &mut e.char_spacing } else { &mut look.char_spacing };
        let spacing = Number { value, range: CHAR_SPACING_RANGE, speed: 0.1, suffix: " pt" };
        number_with_presets(ui, spacing, &CHAR_SPACINGS, half, (label.id, tl!("Character spacing"), &tip));
    });

    out.size_committed = size_committed;
    out.colour_picked = colour_picked;
    out.align_picked = align_picked;
    out.changed = out.changed || size_committed || (look.clone(), extras.as_deref().copied()) != before;
    crate::content_ui::note_hover(ui.ctx(), Some(hover));
    ui.add_space(6.0);
    ui.separator();
    out
}

/// What resting the pointer on a style button (now `on`) previews: the style turned the other way.
/// Not right after a click on it, which already shows the new style: until the pointer leaves.
fn toggle_preview(ui: &egui::Ui, resp: &egui::Response, on: bool) -> Option<bool> {
    let id = resp.id.with("clicked-here");
    if resp.clicked() {
        ui.data_mut(|d| d.insert_temp(id, true));
    } else if !resp.hovered() {
        ui.data_mut(|d| d.remove::<bool>(id));
    }
    let clicked_here = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    (resp.hovered() && !clicked_here).then_some(!on)
}

/// Runs `add` with the panel's fields outlined and filled, so a list or number field reads as one
/// beside the plain icon buttons around it.
fn outlined<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope(|ui| {
        let t = Tokens::get(ui.ctx());
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = t.field;
        w.inactive.bg_stroke = Stroke::new(1.0, t.border);
        w.hovered.bg_stroke = Stroke::new(1.0, t.text_muted);
        // A list's text, pad and arrow touch: its gaps would widen it past the column it is given.
        ui.spacing_mut().icon_spacing = 0.0;
        add(ui)
    })
    .inner
}

/// One row of the panel, [`ROW`] high, its controls [`GAP`] apart and centred on it.
fn row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let size = vec2(ui.available_width(), ROW);
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        // A list lays itself out from the default control height and grows downward, which leaves
        // it below the row's middle; at a list's own height it is centred like the rest.
        let list = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
        ui.spacing_mut().interact_size.y = ui.spacing().interact_size.y.max(list);
        add(ui)
    })
    .inner
}

/// A control PdfCraft doesn't have yet: its icon, disabled, saying so when hovered.
fn planned(ui: &mut egui::Ui, icon: &str, label: &str) {
    let _ = ui.add_enabled_ui(false, |ui| icons::button(ui, icon, 30.0, false, label)).inner.disabled_tip(format!("{label} — {}", tl!("Planned")));
}

/// The small corner mark Acrobat puts on a button that opens a menu.
fn flyout(ui: &egui::Ui, t: &Tokens, resp: egui::Response) -> egui::Response {
    let r = resp.rect;
    let tri = vec![r.right_bottom() + vec2(-3.0, -3.0), r.right_bottom() + vec2(-8.0, -3.0), r.right_bottom() + vec2(-3.0, -8.0)];
    ui.painter().add(egui::Shape::convex_polygon(tri, t.text_faint, Stroke::NONE));
    resp
}

/// An icon naming the list beside it, for screen readers too. Returns it, for the control it
/// labels.
fn labelled_icon(ui: &mut egui::Ui, t: &Tokens, icon: &str, label: &str) -> egui::Response {
    labelled_icon_tip(ui, t, icon, label, label)
}

/// [`labelled_icon`] whose tooltip says more than its name.
fn labelled_icon_tip(ui: &mut egui::Ui, t: &Tokens, icon: &str, label: &str, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(LABEL_ICON, 26.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), label));
    let tint = if ui.is_enabled() { t.icon } else { t.text_faint };
    icons::paint(ui, Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), icon, 17.0, tint);
    resp.tip(tip)
}

/// A value typed in a number field: what it edits, what may be typed, and how it reads.
struct Number<'a> {
    value: &'a mut f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
    suffix: &'static str,
}

/// A number field with an arrow beside it that lists common values, in `width` all told: type any
/// value in its range, or pick one. Both are named by `label`: the icon before them, its text,
/// and the tooltip the field shows.
/// A combo box's selected text, centred in its button. The button lays out the text and then its
/// arrow, and every growing atom takes an equal share of the room left: a pad as wide as the arrow
/// before the text balances the arrow after it, and the text centres itself in its own share. Text
/// longer than the list is wide (a translated "Auto") is cut short rather than widening it.
fn centred<'a>(ui: &egui::Ui, text: &str) -> egui::Atoms<'a> {
    use egui::AtomExt as _;
    let pad = egui::Atom::custom(egui::IdSalt::new("combo-pad"), vec2(ui.spacing().icon_width, 0.0)).atom_grow(true);
    let text = egui::Atom::from(text.to_string()).atom_grow(true).atom_shrink(true).atom_align(egui::Align2::CENTER_CENTER);
    egui::Atoms::new((pad, text))
}

/// The arrow that lists a field's common values, centred on the 26-point field beside it.
fn preset_arrow(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let (slot, _) = ui.allocate_exact_size(vec2(PRESET_LIST, 26.0), Sense::hover());
    let at = Rect::from_center_size(slot.center(), vec2(PRESET_LIST, PRESET_LIST));
    ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| icons::button(ui, "chevron-down", PRESET_LIST, false, label)).inner
}

/// One box round a value and its arrow, like a list's, so the pair reads as a single control.
fn boxed(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let t = Tokens::get(ui.ctx());
    let edge = if ui.is_enabled() { t.border } else { t.border.gamma_multiply(0.5) };
    egui::Frame::new().fill(t.field).stroke(Stroke::new(1.0, edge)).corner_radius(CornerRadius::same(4)).show(ui, |ui| {
        let w = &mut ui.visuals_mut().widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            state.bg_stroke = Stroke::NONE;
        }
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding.x = 2.0;
        add(ui);
    });
}

fn number_with_presets(ui: &mut egui::Ui, n: Number<'_>, presets: &[f64], width: f32, label: (egui::Id, &str, &str)) {
    boxed(ui, |ui| {
        let field = egui::DragValue::new(&mut *n.value).range(n.range.clone()).speed(n.speed).max_decimals(2).suffix(n.suffix);
        let drag_resp = ui.add_sized([(width - PRESET_LIST - STEPPER - 2.0).max(30.0), 26.0], field).labelled_by(label.0);
        drag_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, ui.is_enabled(), label.1));
        let drag_resp = drag_resp.tip(label.2);
        // Thai edition: one step up or down a click (1 % of scale, 0.1 pt of spacing), to fit a
        // row to its line exactly; a drag moved it too far, and the lists hold round values.
        if let Some(v) = stepper(ui, *n.value, n.speed, &n.range) {
            *n.value = v;
        }
        let list = preset_arrow(ui, label.1);
        // The wheel over the field steps it too, as over the font size (owner's request).
        let field = drag_resp.rect.union(list.rect);
        if ui.is_enabled() && ui.rect_contains_pointer(field) {
            let notches = wheel_notches(ui);
            if notches != 0.0 {
                *n.value = stepped(*n.value, notches * n.speed, &n.range);
                // The panel doesn't scroll under the wheel as well.
                ui.ctx().input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
            }
        }
        egui::Popup::menu(&list).show(|ui| {
            for &v in presets {
                if ui.selectable_label(*n.value == v, number(v)).clicked() {
                    *n.value = v;
                    ui.close();
                }
            }
        });
    });
}

/// Thai edition: the wheel's notches this frame, up positive. A quick turn comes as one event of
/// several lines, each a notch (one step for all of them, in the installed app); a trackpad's
/// points, a step an event.
fn wheel_notches(ui: &egui::Ui) -> f64 {
    let notch = |e: &egui::Event| match e {
        egui::Event::MouseWheel { delta, unit: egui::MouseWheelUnit::Line, .. } if delta.y != 0.0 => {
            let lines = f64::from(delta.y).round().clamp(-20.0, 20.0);
            if lines == 0.0 { f64::from(delta.y.signum()) } else { lines }
        }
        egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => f64::from(delta.y.signum()),
        _ => 0.0,
    };
    ui.input(|i| i.events.iter().map(notch).sum())
}

/// Thai edition: two small arrows, one above the other, that step `value` by `step` within
/// `range`; the new value when one is clicked.
fn stepper(ui: &mut egui::Ui, value: f64, step: f64, range: &std::ops::RangeInclusive<f64>) -> Option<f64> {
    let (slot, _) = ui.allocate_exact_size(vec2(STEPPER, 26.0), Sense::hover());
    let mut out = None;
    for (icon, sign, tip) in [("chevron-up", 1.0, tl!("Increase")), ("chevron-down", -1.0, tl!("Decrease"))] {
        let half = if sign > 0.0 {
            Rect::from_min_max(slot.min, egui::pos2(slot.max.x, slot.center().y))
        } else {
            Rect::from_min_max(egui::pos2(slot.min.x, slot.center().y), slot.max)
        };
        let resp = ui.scope_builder(egui::UiBuilder::new().max_rect(half), |ui| icons::button(ui, icon, STEPPER, false, tip)).inner;
        if resp.clicked() {
            out = Some(stepped(value, sign * step, range));
        }
    }
    out
}

/// `value` moved by `delta`, kept in `range`, and rounded to hundredths (so ten steps of 0.1 make 1, not 0.9999999).
fn stepped(value: f64, delta: f64, range: &std::ops::RangeInclusive<f64>) -> f64 {
    let v = ((value + delta) * 100.0).round() / 100.0;
    if v.is_finite() { v.clamp(*range.start(), *range.end()) } else { value }
}

/// The text colour as a square swatch that opens the palette.
fn colour_button(ui: &mut egui::Ui, t: &Tokens, color: [f64; 3]) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Colour")));
    let [r, g, b] = color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let fill = rect.shrink(4.0);
    ui.painter().rect_filled(fill, CornerRadius::same(2), Color32::from_rgb(r, g, b));
    let stroke = if resp.hovered() { t.text } else { t.border };
    ui.painter().rect_stroke(fill, CornerRadius::same(2), Stroke::new(1.0, stroke), egui::StrokeKind::Outside);
    crate::theme::hand(resp).tip(tl!("Colour"))
}

/// Thai edition: what Prepare a form's Format text row changed, for the selected fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FieldFormat {
    pub font: Option<pdfcraft_engine::FieldFont>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub color: Option<[f64; 3]>,
    pub size: Option<f64>,
    pub align: Option<i64>,
}

/// Thai edition: Prepare a form's Format text for the selected text fields: the font, size and
/// colour, bold and italic, and alignment, each for the whole field (a field has one look for all
/// its text). `look`, `size` (0 = auto) and `align` (`/Q`) are the first selected field's.
pub(crate) fn field_format(ui: &mut egui::Ui, t: &Tokens, look: &pdfcraft_engine::FieldLook, size: f64, align: i64) -> FieldFormat {
    let mut out = FieldFormat::default();
    widgets::section_title(ui, tl!("Format text"));
    let mut font = look.font;
    ui.scope(|ui| {
        ui.set_width(ui.available_width());
        if crate::content_ui::field_font_menu(ui, "prepare-format-font", &mut font, None) {
            out.font = Some(font);
        }
    });
    ui.add_space(4.0);
    row(ui, |ui| {
        let mut shown = size;
        let mut hovered = None;
        // A field sized to fit (0) says so, not "0".
        let auto = (size == 0.0).then(|| tl!("Auto").to_owned());
        if crate::content_ui::size_control_with(ui, &mut shown, &mut hovered, auto) && shown > 0.0 && (shown - size).abs() > 1e-6 {
            out.size = Some(shown);
        }
        let swatch = colour_button(ui, t, look.text);
        egui::Popup::menu(&swatch).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            if let Some(picked) = crate::comments::swatch_grid(ui, Some(look.text)) {
                out.color = Some(picked);
                ui.close();
            }
        });
        let (sep, _) = ui.allocate_exact_size(vec2(9.0, 26.0), Sense::hover());
        ui.painter().vline(sep.center().x, sep.y_range().shrink(3.0), Stroke::new(1.0, t.divider));
        if icons::button(ui, "bold", 30.0, look.bold, tl!("Bold")).clicked() {
            out.bold = Some(!look.bold);
        }
        if icons::button(ui, "italic", 30.0, look.italic, tl!("Italic")).clicked() {
            out.italic = Some(!look.italic);
        }
    });
    row(ui, |ui| {
        for (q, icon, tip) in [(0, "align-left", tl!("Align left")), (1, "align-center", tl!("Centre")), (2, "align-right", tl!("Align right"))] {
            if icons::button(ui, icon, 30.0, align == q, tip).clicked() && align != q {
                out.align = Some(q);
            }
        }
        let (sep, _) = ui.allocate_exact_size(vec2(9.0, 26.0), Sense::hover());
        ui.painter().vline(sep.center().x, sep.y_range().shrink(3.0), Stroke::new(1.0, t.divider));
        // Auto: the text shrinks to fit the field.
        let mut auto = size == 0.0;
        if ui.add(widgets::checkbox(&mut auto, tl!("Auto"))).changed() {
            out.size = Some(if auto { 0.0 } else { 12.0 });
        }
    });
    out
}

#[cfg(test)]
mod tests {
    /// Thai edition: a step of a number field stays in its range and on hundredths.
    #[test]
    fn a_step_stays_in_range_and_on_hundredths() {
        let spacing = -5.0..=50.0;
        let mut v = 0.0;
        for _ in 0..10 {
            v = super::stepped(v, 0.1, &spacing);
        }
        assert_eq!(v, 1.0);
        assert_eq!(super::stepped(-4.95, -0.1, &spacing), -5.0);
        assert_eq!(super::stepped(100.0, 1.0, &(10.0..=400.0)), 101.0);
        assert_eq!(super::stepped(400.0, 1.0, &(10.0..=400.0)), 400.0);
    }

    /// Thai edition: an alignment picked again is taken off, as in a word processor.
    #[test]
    fn an_alignment_picked_again_goes_back_to_the_left() {
        use pdfcraft_engine::TextAlign::{Center, Justify, Left, Right};
        assert_eq!(super::toggled_align(Left, Justify), Justify);
        assert_eq!(super::toggled_align(Justify, Justify), Left);
        assert_eq!(super::toggled_align(Center, Center), Left);
        assert_eq!(super::toggled_align(Right, Center), Center);
        assert_eq!(super::toggled_align(Left, Left), Left);
    }

    /// Thai edition: a font of the file is previewed in the family of its name.
    #[test]
    fn a_font_of_the_file_is_previewed_in_its_family() {
        use pdfcraft_engine::FontFamily;
        assert_eq!(super::family_named("Times"), Some(FontFamily::Times));
        assert_eq!(super::family_named("Courier Bold"), Some(FontFamily::Courier));
        if FontFamily::Sarabun.craft(false, false).is_some() {
            assert_eq!(super::family_named("TH Sarabun PSK"), Some(FontFamily::Sarabun));
        }
        assert_eq!(super::family_named("Zzyzx Unknown"), None);
    }

    #[test]
    fn numbers_read_like_the_lists() {
        assert_eq!(super::number(1.2), "1.2");
        assert_eq!(super::number(100.0), "100");
        assert_eq!(super::number(-0.5), "-0.5");
        assert_eq!(super::number(0.0), "0");
        assert_eq!(super::number(1.15), "1.15");
    }
}
