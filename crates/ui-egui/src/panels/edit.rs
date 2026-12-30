use super::tools::row_label;
use super::{
    Align2, Availability, Color32, CornerRadius, LeftPanel, PdfCraftApp, Rect, Sense, Stroke, Tokens, ToolGroup, ToolItem, catalog, icons, theme,
    vec2, widgets,
};
use crate::widgets::Tip as _;

/// The page operations Edit shows as a row of icon buttons, as Acrobat's Edit panel does.
const EDIT_PAGE_BUTTONS: [&str; 4] = ["page.rotate", "page.insert", "page.delete", "page.extract"];

/// Add content items shown before More.
const EDIT_CONTENT_SHOWN: usize = 5;

/// Other options: the tools Acrobat's Edit panel links to.
const EDIT_OTHER_TOOLS: [&str; 3] = ["combine", "redact", "form"];

/// Edit a PDF, laid out as Acrobat's Edit panel: the title with Preferences and Close; Format text
/// while text is being edited or added; Modify page as a row of icon buttons and Organize pages;
/// Add content with the rarer items under More; and Other options, the neighbouring tools.
/// Edit text & images itself is on the floating toolbar, and on from the moment Edit opens (Thai
/// edition: and a row of its own at the top of Modify page).
/// Every item comes from the catalogue, so its label, icon and availability have one source.
pub(super) fn edit_panel(app: &mut PdfCraftApp, ui: &mut egui::Ui, t: &Tokens, g: &'static ToolGroup) {
    let items = || g.sections.iter().flat_map(|s| s.items.iter());
    let item = |command: &str| items().find(|i| i.command == command);
    let mut run = None;
    let mut tool = None;
    // Back to All tools only when Edit was opened from there; the Edit tab is its own way back.
    let from_all_tools = app.mode != crate::Mode::Edit;
    ui.horizontal(|ui| {
        if from_all_tools && icons::button(ui, "chevron-left", 26.0, false, tl!("Back to all tools")).clicked() {
            app.left = LeftPanel::AllTools;
            app.enter_mode(crate::Mode::AllTools);
        }
        // "Edit" under the Edit tab, as Acrobat titles it; the tool's own name from All tools.
        let title = if from_all_tools { tl!(g.label) } else { tl!("Edit") };
        let title_width = (ui.available_width() - 2.0 * (26.0 + ui.spacing().item_spacing.x)).max(1.0);
        ui.add_sized([title_width, 26.0], egui::Label::new(egui::RichText::new(title).font(theme::semibold(15.5)).color(t.text)).truncate())
            .tip(title);
        if icons::button(ui, "settings", 26.0, false, tl!("Preferences")).clicked() {
            run = Some("app.preferences");
        }
        if icons::button(ui, "x", 26.0, false, tl!("Close panel")).clicked() {
            app.left_open = false;
            // Closing Edit PDF leaves edit mode (Thai edition): back to the Select tool, which fills
            // forms and leaves added text alone.
            if matches!(app.quick_tool, crate::QuickTool::EditText | crate::QuickTool::AddText) {
                app.put_down_edit_text();
            }
        }
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(6.0);
    // Several objects selected: how many, and how to move them. Acrobat's panel has no idle hint.
    let count = app.active_ids().filter(|_| app.quick_tool == crate::QuickTool::EditText).map_or(0, |(i, _)| app.views[i].objects.count());
    if count > 0 {
        ui.label(crate::i18n::trn(crate::i18n::current(), count as u64, "{n} object selected", "{n} objects selected"));
        ui.label(tl!("Drag the selection to move it. Esc clears the selection."));
        ui.add_space(6.0);
    }
    // Format text at the top while text is selected or being added.
    format_section(app, ui, t);
    let list = egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        super::tools::clear_of_scrollbar(ui);
        widgets::section_title(ui, tl!("Modify page"));
        // Thai edition: Edit text & images as a row too, for whoever doesn't use its shortcut
        // (Ctrl+E) or the floating toolbar.
        if let Some(i) = item("edit.edit_text") {
            let resp = edit_row(ui, t, i.icon, tl!(i.label), i.availability);
            let keys = crate::commands::command_shortcut_label(ui.ctx(), i.command);
            let resp = if keys.is_empty() { resp } else { resp.tip(format!("{} ({keys})", tl!(i.label))) };
            if resp.clicked() && app.quick_tool != crate::QuickTool::EditText {
                run = Some(i.command);
            }
            ui.add_space(2.0);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for i in EDIT_PAGE_BUTTONS.iter().filter_map(|c| item(c)) {
                // Enabled as the command itself is: a document that forbids page assembly refuses these.
                let enabled = pdfcraft_engine::commands::command(i.command).is_some_and(|spec| app.command_enabled(spec));
                let resp = ui.add_enabled_ui(enabled, |ui| icons::button(ui, i.icon, 34.0, false, tl!(i.label))).inner;
                if resp.clicked() {
                    run = Some(i.command);
                }
            }
        });
        ui.add_space(2.0);
        // Organize pages is a workspace of its own: its panel replaces this one, with the grid.
        if let Some(i) = item("page.organize")
            && edit_row(ui, t, i.icon, tl!(i.label), i.availability).clicked()
        {
            // With no document there is no grid to open: the command asks for a file first.
            if app.active.is_some() {
                tool = Some("organize");
            } else {
                run = Some("page.organize");
            }
        }

        widgets::section_title(ui, tl!("Add content"));
        let content: Vec<_> =
            g.sections.iter().filter(|s| s.title == "Add content").flat_map(|s| s.items.iter()).filter(|i| i.command != "edit.edit_text").collect();
        let more_id = egui::Id::unique("edit_panel_more");
        let more = ui.data(|d| d.get_temp::<bool>(more_id)).unwrap_or(false);
        let shown = if more { content.len() } else { EDIT_CONTENT_SHOWN.min(content.len()) };
        for i in content.iter().take(shown) {
            let resp = edit_row(ui, t, i.icon, tl!(i.label), i.availability);
            // Thai edition: the tool's keyboard shortcut in its tip (Ctrl+T for Add text).
            let keys = crate::commands::command_shortcut_label(ui.ctx(), i.command);
            let resp = if keys.is_empty() { resp } else { resp.tip(format!("{} ({keys})", tl!(i.label))) };
            // Header and footer, Watermark and Background open their Add / Update / Remove menu.
            if i.actions.is_empty() {
                if resp.clicked() {
                    run = Some(i.command);
                }
            } else if let Some(cmd) = actions_menu(app, ui, &resp, i, resp.rect.right_center() - vec2(14.0, 0.0), t.text) {
                run = Some(cmd);
            }
        }
        if content.len() > EDIT_CONTENT_SHOWN {
            ui.add_space(4.0);
            let label = if more { tl!("Less") } else { tl!("More") };
            let resp = ui
                .add(
                    egui::Label::new(egui::RichText::new(label).color(t.accent_text).font(theme::medium(13.0)))
                        .selectable(false)
                        .sense(Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                ui.data_mut(|d| d.insert_temp(more_id, !more));
            }
        }

        widgets::section_title(ui, tl!("Other options"));
        for other in EDIT_OTHER_TOOLS.iter().filter_map(|id| catalog::group(id)) {
            if edit_row(ui, t, other.icon, tl!(other.label), other.availability).clicked() {
                tool = Some(other.id);
            }
        }
    });
    crate::cat_pattern::sidebar(ui, t, app.cat_pattern, &list);
    if let Some(id) = tool {
        app.select_tool(id);
    }
    if let Some(cmd) = run {
        app.run_command(cmd);
    }
}

/// A tool entry with further commands (Add / Update / Remove): a caret at `caret` says it opens a
/// menu, and each command is enabled by its own needs. Returns the command chosen.
pub(super) fn actions_menu(
    app: &PdfCraftApp,
    ui: &egui::Ui,
    resp: &egui::Response,
    item: &ToolItem,
    caret: egui::Pos2,
    color: Color32,
) -> Option<&'static str> {
    ui.painter().add(egui::Shape::convex_polygon(
        vec![caret + vec2(-3.5, -2.0), caret + vec2(3.5, -2.0), caret + vec2(0.0, 2.5)],
        color,
        egui::Stroke::NONE,
    ));
    let mut run = None;
    egui::Popup::menu(resp).show(|ui| {
        ui.set_min_width(180.0);
        for (n, id) in item.actions.iter().enumerate() {
            let Some(spec) = pdfcraft_engine::commands::command(id) else { continue };
            // Add stays usable with no document open: it asks for a file first.
            let enabled = (n == 0 && app.active.is_none()) || app.command_enabled(spec);
            let label = crate::i18n::menu_label(spec.id, spec.label);
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                run = Some(spec.id);
                ui.close();
            }
        }
    });
    run
}

/// One row of the Edit panel: a monochrome icon and the label, as Acrobat draws them. A planned
/// item is muted and says when it ships when hovered.
fn edit_row(ui: &mut egui::Ui, t: &Tokens, icon: &str, label: &str, availability: Availability) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let press = theme::Press::track(ui, &resp);
    press.wash(ui, rect, 6, false);
    let body = rect.translate(press.offset());
    let ready = availability == Availability::Ready;
    let fg = if ready { t.text } else { t.text_muted };
    icons::paint(ui, Rect::from_min_size(body.min + vec2(6.0, 8.0), vec2(18.0, 18.0)), icon, 17.0, if ready { t.text } else { t.text_faint });
    row_label(ui, label, theme::regular(13.5), fg, body.left_center() + vec2(34.0, 0.0), rect.width() - 42.0);
    let resp = theme::hand(resp);
    match availability {
        Availability::Ready => resp,
        Availability::Planned(m) => resp.tip(format!("{} {m}", tl!("Planned for milestone"))),
        Availability::Provider => resp.tip(tl!("Optional: needs an AI provider you configure")),
    }
}

/// Add a stamp: Dynamic, Sign Here and Standard Business stamps; click one, then click on the
/// page to place it.
pub(super) fn stamp_palette(app: &mut PdfCraftApp, ui: &mut egui::Ui, t: &Tokens) {
    use pdfcraft_engine::{StampGroup, StampKind};
    ui.label(egui::RichText::new(tl!("Choose a stamp, then click on the page to place it.")).small().color(t.text_faint));
    let list = egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        super::tools::clear_of_scrollbar(ui);
        crate::stamps_ui::thai_section(app, ui);
        for (group, title) in [
            (StampGroup::Dynamic, tl!("Dynamic")),
            (StampGroup::SignHere, tl!("Sign Here")),
            (StampGroup::StandardBusiness, tl!("Standard Business")),
        ] {
            widgets::section_title(ui, title);
            for kind in StampKind::ALL.into_iter().filter(|k| k.group() == group) {
                let active = app.quick_tool == crate::QuickTool::Stamp(kind);
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, kind.label()));
                let press = theme::Press::track(ui, &resp);
                press.wash(ui, rect, 6, active);
                let body = rect.translate(press.offset());
                let [r, g, b] = kind.color().map(|v| (v * 255.0) as u8);
                let col = Color32::from_rgb(r, g, b);
                let chip = Rect::from_min_size(body.min + vec2(8.0, 5.0), vec2((rect.width() - 16.0).min(200.0), 28.0));
                if group == StampGroup::SignHere {
                    let tip = chip.height() * 0.45;
                    let pts = vec![
                        chip.left_center(),
                        chip.left_top() + vec2(tip, 0.0),
                        chip.right_top(),
                        chip.right_bottom(),
                        chip.left_bottom() + vec2(tip, 0.0),
                    ];
                    ui.painter().add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
                    let label = kind.label();
                    let font = theme::semibold(11.0);
                    let shown = crate::widgets::fit_line(label, (chip.width() - 10.0).max(0.0), |s| crate::widgets::text_width(ui, s, &font));
                    ui.painter().with_clip_rect(chip.shrink(3.0)).text(
                        chip.center() + vec2(tip / 2.0, 0.0),
                        Align2::CENTER_CENTER,
                        shown,
                        font,
                        Color32::WHITE,
                    );
                } else {
                    ui.painter().rect(chip, CornerRadius::same(5), col.gamma_multiply(0.1), Stroke::new(1.5, col), egui::StrokeKind::Inside);
                    let y = if group == StampGroup::Dynamic { chip.center().y - 4.0 } else { chip.center().y };
                    let font = theme::semibold(11.0);
                    let shown = crate::widgets::fit_line(kind.label(), (chip.width() - 10.0).max(0.0), |s| crate::widgets::text_width(ui, s, &font));
                    ui.painter().with_clip_rect(chip.shrink(3.0)).text(egui::pos2(chip.center().x, y), Align2::CENTER_CENTER, shown, font, col);
                    if group == StampGroup::Dynamic {
                        let by = "By name at time, date";
                        let by_font = theme::regular(7.5);
                        let by_shown = crate::widgets::fit_line(by, (chip.width() - 8.0).max(0.0), |s| crate::widgets::text_width(ui, s, &by_font));
                        ui.painter().with_clip_rect(chip.shrink(2.0)).text(
                            egui::pos2(chip.center().x, chip.bottom() - 6.0),
                            Align2::CENTER_CENTER,
                            by_shown,
                            by_font,
                            col,
                        );
                    }
                }
                if theme::hand(resp).clicked() {
                    app.quick_tool = crate::QuickTool::Stamp(kind);
                }
            }
        }
        crate::stamps_ui::palette_section(app, ui, t);
    });
    crate::cat_pattern::sidebar(ui, t, app.cat_pattern, &list);
}

/// Fonts by (resource, name).
type FontNames = Vec<(String, String)>;

/// Thai edition: the page's fonts for Format text, each named by its program as people read a
/// font's name ("LQQKTR+AngsanaNew-Bold" reads "Angsana New Bold", not the subset tag or the name a
/// rewrite gave it): all of them by resource, for reading what a paragraph is set in, and each font
/// once for the menu, a complete face of the page first. A much edited page has dozens of
/// resources sharing one program, which listed the same font over and over. The menu leaves out
/// symbol fonts (the check marks' Wingdings) and fonts that lack letters of the paragraph's `text`,
/// which couldn't draw it, unless the paragraph is drawn in them (`own`, its resources).
fn font_sources<B: AsRef<[u8]>>(programs: impl IntoIterator<Item = (String, String, B)>, text: &str, own: &[String]) -> (FontNames, FontNames) {
    struct Entry {
        resource: String,
        label: String,
        len: usize,
        approved: bool,
        usable: bool,
        covers: bool,
    }
    let letters: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut all = Vec::new();
    let mut menu: Vec<Entry> = Vec::new();
    for (resource, face, bytes) in programs {
        let bytes = bytes.as_ref();
        // Its style always said, so a program that names itself and a bare subset of the same
        // face are one font.
        let label = program_label(bytes).unwrap_or_else(|| {
            let (family, bold, italic) = family_and_style(&readable_font_name(&pdfcraft_fonts::embedding::names(bytes).map_or(face, |(_, ps)| ps)));
            styled_label(&family, bold, italic)
        });
        let approved = resource.starts_with("PCApproved");
        let covers = letters.is_empty() || pdfcraft_fonts::embedding::covers(bytes, &letters);
        let usable = !is_symbol_font(&label) && (own.contains(&resource) || covers);
        match menu.iter_mut().find(|e| e.label == label) {
            // A program that has the paragraph's letters first: a much edited page holds a font as
            // many subsets, and the biggest of them lacked "ห", so picking the font failed. Then a
            // resource of the page over the edition's own face, then the complete program over a subset.
            Some(entry) => {
                let better = (covers, !approved, bytes.len()) > (entry.covers, !entry.approved, entry.len);
                if better {
                    (entry.resource, entry.len, entry.approved, entry.covers) = (resource.clone(), bytes.len(), approved, covers);
                }
                entry.usable |= usable;
            }
            None => menu.push(Entry { resource: resource.clone(), label: label.clone(), len: bytes.len(), approved, usable, covers }),
        }
        all.push((resource, label));
    }
    (all, menu.into_iter().filter(|e| e.usable).map(|e| (e.resource, e.label)).collect())
}

/// A font program's name as [`family_and_style`] reads it (Thai edition): its family as the
/// program names it, then its style as its flags say, always said ("Britannic Bold Regular").
/// The family's own words are never taken for its style: Britannic Bold, a regular face, was
/// listed as the bold face of a "Britannic" and B showed on. `None` when the program doesn't
/// say (a bare subset), which is then named from its PostScript name.
fn program_label(bytes: &[u8]) -> Option<String> {
    let (family, _) = pdfcraft_fonts::embedding::names(bytes).ok()?;
    let (bold, italic) = pdfcraft_fonts::embedding::style(bytes)?;
    Some(styled_label(&readable_font_name(&family), bold, italic))
}

/// A PDF font name (`ABCDEF+BritannicBold-Regular`) as a face's name with its style said (Thai
/// edition): its family read from the part before the style ("Britannic Bold"), and the style
/// the font has (`bold`, `italic`), so [`family_and_style`] reads both back.
pub(crate) fn face_label(name: &str, bold: bool, italic: bool) -> String {
    let name = pdfcraft_engine::strip_subset_tag(name);
    styled_label(&readable_font_name(name.split(['-', ',']).next().unwrap_or(name)), bold, italic)
}

/// A face's name with its style said: "Angsana UPC Regular", "Britannic Bold Bold".
fn styled_label(family: &str, bold: bool, italic: bool) -> String {
    let style = match (bold, italic) {
        (false, false) => "Regular",
        (true, false) => "Bold",
        (false, true) => "Italic",
        (true, true) => "Bold Italic",
    };
    format!("{family} {style}")
}

/// A font's family and style from its readable name (Thai edition): "Angsana UPC Bold Italic" is
/// ("Angsana UPC", bold, italic). One style is read off its end, so a family named with a style
/// word keeps it when the style is said after it ("Britannic Bold Regular", "Britannic Bold
/// Bold"). The family keeps at least one word.
pub(crate) fn family_and_style(label: &str) -> (String, bool, bool) {
    let mut words: Vec<&str> = label.split_whitespace().collect();
    let last = |words: &[&str]| if words.len() > 1 { words.last().map(|w| w.to_lowercase()) } else { None };
    let (mut bold, mut italic) = (false, false);
    match last(&words).as_deref() {
        Some("regular") => {
            words.pop();
        }
        Some("bold") => {
            bold = true;
            words.pop();
        }
        Some("bolditalic" | "boldoblique") => {
            (bold, italic) = (true, true);
            words.pop();
        }
        Some("italic" | "oblique") => {
            italic = true;
            words.pop();
            if last(&words).as_deref() == Some("bold") {
                bold = true;
                words.pop();
            }
        }
        _ => {}
    }
    (words.join(" "), bold, italic)
}

/// The file's fonts a row a family (Thai edition), named by the family: a PDF holds each style as
/// a font of its own, and the list showed "Angsana UPC", "Angsana UPC Bold", "… Italic" and
/// "… Bold Italic" apart. A row stands for the family's regular face when the file has one.
fn by_family(menu: &[(String, String)]) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String, bool)> = Vec::new();
    for (resource, label) in menu {
        let (family, bold, italic) = family_and_style(label);
        let regular = !bold && !italic;
        match rows.iter_mut().find(|(_, f, _)| *f == family) {
            Some(row) if regular && !row.2 => (row.0, row.2) = (resource.clone(), true),
            Some(_) => {}
            None => rows.push((resource.clone(), family, regular)),
        }
    }
    rows.into_iter().map(|(resource, family, _)| (resource, family)).collect()
}

/// The face of the family `row` stands for that is `bold` and `italic` as the text is (Thai
/// edition), so picking a family keeps the text's weight and slant; else its regular face, else
/// `row` itself. Only a face that `fits` (can draw the text) is picked.
/// The family on this computer that writes the letters a font of the file named `base` can't
/// (`fits` false), when it has one (Thai edition): a font MaewPDF embedded whole (PCFull29, TH
/// Sarabun or a machine's AngsanaUPC) writes only the letters it was given, and picking it for
/// others failed the edit ("cannot show U+0061").
fn family_in_place_of(base: Option<&str>, fits: bool) -> Option<pdfcraft_engine::FontFamily> {
    if fits { None } else { base.and_then(pdfcraft_engine::FontFamily::like_font) }
}

fn face_of(fonts: &[(String, String)], row: &str, bold: bool, italic: bool, fits: impl Fn(&str) -> bool) -> String {
    let style = |r: &str| fonts.iter().find(|(res, _)| res == r).map(|(_, label)| family_and_style(label));
    let Some((family, ..)) = style(row) else { return row.to_owned() };
    face_in_family(fonts, &family, bold, italic, fits).unwrap_or_else(|| row.to_owned())
}

/// The file's face of `family` that is `bold` and `italic`, else its regular face (Thai edition),
/// of those that `fits`: a page holds a font as many subsets, and one that lacks the text's
/// letters failed the edit ("cannot show U+0E2B").
fn face_in_family(fonts: &[(String, String)], family: &str, bold: bool, italic: bool, fits: impl Fn(&str) -> bool) -> Option<String> {
    styled_face(fonts, family, bold, italic, &fits).or_else(|| styled_face(fonts, family, false, false, &fits))
}

/// The file's face of `family` that is `bold` and `italic` and `fits`, and no other.
fn styled_face(fonts: &[(String, String)], family: &str, bold: bool, italic: bool, fits: &impl Fn(&str) -> bool) -> Option<String> {
    fonts.iter().find(|(r, label)| family_and_style(label) == (family.to_owned(), bold, italic) && fits(r)).map(|(r, _)| r.clone())
}

/// B or I pressed (Thai edition): the file's face to draw the text with now, `bold` and `italic`
/// as asked, of the family of `current` (the face chosen so far) or else `shown_family`. None when
/// the file has no such face that `fits`: the text's family draws the style instead. The regular
/// face in its place drew the text upright and thin while B and I showed it on (owner's report,
/// 2026-12-10: a page with only a regular Angsana subset that had the letters).
fn toggled_face(
    fonts: &[(String, String)],
    current: Option<&str>,
    shown_family: &str,
    bold: bool,
    italic: bool,
    fits: impl Fn(&str) -> bool,
) -> Option<String> {
    let family = match current {
        Some(r) => match fonts.iter().find(|(res, _)| res == r) {
            Some((_, label)) => family_and_style(label).0,
            // A face this list doesn't name stays: nothing here says what its family is.
            None => return Some(r.to_owned()),
        },
        None => shown_family.to_owned(),
    };
    styled_face(fonts, &family, bold, italic, &fits)
}

/// Whether the font `base` (a PDF font name) is one this computer has no family for, so another
/// family stands in for it (Thai edition): its bold or italic is then drawn by hand on the font
/// itself. A font it has keeps its family's own faces (Angsana UPC's bold), and the standard
/// fonts their standard ones.
fn stood_in_for(base: &str) -> bool {
    let name = pdfcraft_engine::strip_subset_tag(base).to_ascii_lowercase();
    pdfcraft_engine::FontFamily::like_font(base).is_none()
        && !["helvetica", "times", "courier", "arial"].iter().any(|standard| name.starts_with(standard))
}

/// A symbol font: its glyphs are pictures (check marks, arrows), not letters to write with.
fn is_symbol_font(name: &str) -> bool {
    let name = name.to_lowercase().replace(' ', "");
    ["wingdings", "webdings", "symbol", "dingbats", "mtextra", "marlett"].iter().any(|s| name.contains(s))
}

/// A font's name as people read it (Thai edition): without the subset tag ("LQQKTR+"), its words
/// apart ("AngsanaNew" → "Angsana New", "THSarabunPSK" → "TH Sarabun PSK") and its style after
/// them ("Angsana New Bold"), a regular style left unsaid; PostScript's `MT`/`PS` endings go. A
/// name with spaces of its own keeps its words.
pub(crate) fn readable_font_name(name: &str) -> String {
    let name =
        name.split_once('+').map_or(name, |(tag, rest)| if tag.len() == 6 && tag.chars().all(|c| c.is_ascii_uppercase()) { rest } else { name });
    let (family, style) = name.split_once(['-', ',']).unwrap_or((name, ""));
    let words = |part: &str| -> String {
        let part = part.trim();
        if part.contains(' ') {
            return part.to_owned();
        }
        let part = ["PSMT", "MT", "PS"].iter().find_map(|end| part.strip_suffix(end).filter(|p| p.len() > 2)).unwrap_or(part);
        let chars: Vec<char> = part.chars().collect();
        let mut out = String::with_capacity(part.len() + 4);
        for (i, c) in chars.iter().enumerate() {
            let prev = i.checked_sub(1).and_then(|j| chars.get(j));
            let next = chars.get(i + 1);
            if c.is_ascii_uppercase()
                && prev.is_some_and(|p| p.is_ascii_lowercase() || (p.is_ascii_uppercase() && next.is_some_and(char::is_ascii_lowercase)))
            {
                out.push(' ');
            }
            out.push(*c);
        }
        out
    };
    let family = words(family);
    let style = words(style);
    match style.to_lowercase().as_str() {
        "" | "regular" | "roman" | "normal" | "book" => family,
        _ => format!("{family} {style}"),
    }
}

/// Edit a PDF ▸ Format text: for the selected added text (one undoable change), or the style
/// new text gets.
fn format_section(app: &mut PdfCraftApp, ui: &mut egui::Ui, t: &Tokens) {
    // Editing a paragraph of existing text: its formatting, applied as it changes.
    if let Some((i, _)) = app.active_ids()
        && let Some(ed) = app.views[i].line_editor.clone()
    {
        use crate::format_text_ui::{FontChoice, Fonts};
        let mut ed = ed;
        let programs = app.session.get(app.views[i].id).map(|d| d.text_editor_fonts_shared(ed.page)).unwrap_or_default();
        let (sources, menu) =
            font_sources(programs.iter().map(|f| (f.resource.clone(), f.face.clone(), f.bytes.as_slice())), &ed.text, &ed.own_resources());
        // A face fits the text being changed (Thai edition) when it can be picked (not a preview
        // face) and has the letters of the selection, or of the paragraph without one.
        let changing: String = ed.selection.clone().and_then(|r| ed.text.get(r)).unwrap_or(&ed.text).chars().filter(|c| !c.is_whitespace()).collect();
        let fmt = ed.selection_formatting(&sources);
        ed.sync_selection_look(&fmt);
        ed.sync_selection_underline();
        // One row a family (Thai edition): its bold and italic faces are what B and I pick.
        let families = by_family(&menu);
        let mut shown = family_and_style(&fmt.font_shown).0;
        let mixed_size = fmt.size.is_none();
        // Thai edition: the paragraph's own font, when this computer doesn't have it.
        if ed.own_font_missing() {
            shown = format!("{shown} ({})", tl!("not on this computer"));
        }
        let source_font = ed.source_font().map(str::to_owned);
        let clear = painter_button(app, ui, i, &ed.look, ed.painter_runs(), source_font.as_deref());
        // A selection aligns the rows it touches; the caret alone, the whole paragraph.
        let paragraphs =
            crate::format_text_ui::Paragraphs { text: &ed.text, selection: ed.selection.clone(), tidy: false, raised: Some(ed.selection_script()) };
        let (doc, page) = (app.session.get(app.views[i].id), ed.page);
        let fits = |resource: &str| !resource.starts_with("PCApproved") && doc.is_some_and(|d| d.text_font_encodes(page, resource, &changing));
        let styled = (ed.look.bold, ed.look.italic);
        let out = crate::format_text_ui::panel(
            ui,
            t,
            &mut ed.look,
            Some(&mut ed.extras),
            Fonts { sources: Some(&families), shown, mixed_size, directions: false, scale: true },
            Some(paragraphs),
        );
        if out.size_committed {
            ed.choose_size(ed.look.size);
        }
        // B or I on a font of the file (Thai edition): that family's bold or italic face.
        // The paragraph's own font, made bold or upright: the file's face of that family, not a
        // standard family that only looks like it (a bold Angsana turned TH Sarabun).
        if (ed.look.bold, ed.look.italic) != styled && (ed.font_resource.is_some() || !ed.family_chosen()) {
            let shown_family = family_and_style(&fmt.font_shown).0;
            let face = toggled_face(&sources, ed.font_resource.as_deref(), &shown_family, ed.look.bold, ed.look.italic, fits);
            // No such face in the file: the font the text is in, drawn bold or slanted by hand as
            // Word does (Thai edition). A standard family took its place on a computer without
            // the font, Britannic Bold turned Helvetica Bold.
            // A font this computer has keeps its family's own faces (Angsana UPC's bold).
            let own = || ed.selection_resource().filter(|(_, base)| stood_in_for(base)).map(|(r, _)| r);
            ed.font_resource = face.or_else(|| ed.font_resource.clone().or_else(own).filter(|r| fits(r)));
        }
        if out.colour_picked {
            ed.choose_color();
        }
        let mut changed = out.changed || out.colour_picked;
        // Clear formatting (Thai edition): the selection, or the whole paragraph, back to the plain
        // look, and back on the line when it is raised or lowered.
        if clear {
            ed.choose_family(plain_family());
            ed.look.bold = false;
            ed.look.italic = false;
            ed.look.color = [0.0; 3];
            ed.choose_color();
            ed.extras.underline = false;
            ed.clear_rise();
            changed = true;
        }
        // Thai edition: the selection raised or lowered (or put back on the line), in any script.
        if let Some(script) = out.script {
            changed |= ed.toggle_rise(script);
        }
        match out.font {
            Some(FontChoice::KeepSource) => {
                ed.keep_source_font();
                changed = true;
            }
            Some(FontChoice::Resource(resource)) => {
                let face = face_of(&sources, &resource, ed.look.bold, ed.look.italic, fits);
                let base = programs.iter().find(|f| f.resource == face).map(|f| f.face.as_str());
                match family_in_place_of(base, fits(&face)) {
                    Some(family) => ed.choose_family(family),
                    None => ed.font_resource = Some(face),
                }
                changed = true;
            }
            Some(FontChoice::Family(family)) => {
                ed.choose_family(family);
                changed = true;
            }
            Some(FontChoice::Load) => app.pick_files(crate::files::FilePurpose::TextFont { page: ed.page }, false),
            #[cfg(not(target_arch = "wasm32"))]
            Some(FontChoice::Installed(path)) => app.use_paths(crate::files::FilePurpose::TextFont { page: ed.page }, &[path]),
            #[cfg(target_arch = "wasm32")]
            Some(FontChoice::Installed(_)) => {}
            None => {}
        }
        if changed {
            app.apply_line_format(i, ed, Some(ui.ctx()));
        }
        return;
    }
    // Typing added text: the box's formatting, and alignment for the lines a selection touches.
    if let Some(i) = app.active_ids().map(|(i, _)| i)
        && let Some(draft) = app.views[i].content.draft.clone()
    {
        if draft.index.is_none() && app.quick_tool == crate::QuickTool::AddText {
            crate::content_ui::hint(ui, t);
        }
        let mut style = draft.style.clone();
        // Clear formatting while typing (Thai edition): the box's plain look.
        if ui.horizontal(clear_button).inner {
            style = cleared(&style);
        }
        let paragraphs = crate::format_text_ui::Paragraphs {
            text: &draft.text,
            selection: draft.selection.clone(),
            tidy: true,
            raised: Some(crate::content_ui::draft_script(&draft)),
        };
        let out = added_text_format(ui, t, &mut style, Some(paragraphs));
        // Thai edition: the selected characters raised or lowered as a part of the box (or put back
        // on the line), in any script, rather than swapped for Unicode's raised forms.
        if let Some(script) = out.script {
            let mut toggled = draft.clone();
            if crate::content_ui::toggle_draft_rise(&mut toggled, script) {
                app.views[i].content.draft = Some(toggled);
            }
        }
        if style != draft.style {
            app.restyle_draft(i, style);
        }
        return;
    }
    if selected_boxes_format(app, ui, t) {
        return;
    }
    let image = app.active_ids().and_then(|(i, id)| {
        let (page, index) = app.views[i].content.selected?;
        let doc = app.session.get(id)?;
        match &doc.added().iter().filter(|a| a.page == page).nth(index)?.content {
            pdfcraft_engine::AddedContent::Image(img) => Some((page, index, img.clone(), doc.added_solid_colour(page, index))),
            _ => None,
        }
    });
    if let Some((page, index, img, solid)) = image {
        // Thai edition: a cover box (a picture of one colour) takes another colour after it is drawn.
        if let Some(current) = solid {
            let mut picked = None;
            ui.menu_button(tl!("Colour"), |ui| {
                picked = crate::comments::swatch_grid(ui, Some(current));
                if picked.is_some() {
                    ui.close();
                }
            });
            if let Some(edit) = picked.and_then(|c| recolour_cover(page, index, c)) {
                app.apply_edit(edit);
            }
        }
        match crate::content_ui::image_panel(ui, t, &img) {
            Some(crate::content_ui::ImageAction::Update(content)) => {
                app.apply_edit(pdfcraft_engine::Edit::UpdateContent { page, index, content: *content });
            }
            Some(crate::content_ui::ImageAction::Replace) => app.replace_image_dialog(page, index),
            None => {}
        }
        ui.add_space(6.0);
        ui.separator();
        return;
    }
    let selected = app.active_ids().and_then(|(i, id)| {
        let (page, index) = app.views[i].content.selected?;
        let doc = app.session.get(id)?;
        let a = doc.added().iter().filter(|a| a.page == page).nth(index)?;
        match &a.content {
            pdfcraft_engine::AddedContent::Text(text) => Some((page, index, text.clone(), doc.info.pages.get(page).map(|p| p.width as f64))),
            _ => None,
        }
    });
    match selected {
        Some((page, index, text, page_width)) => {
            let mut clear = false;
            if let Some((i, _)) = app.active_ids() {
                clear = painter_button(app, ui, i, &text, Vec::new(), None);
            }
            let mut style = if clear { cleared(&text) } else { text.clone() };
            added_text_format(ui, t, &mut style, None);
            if style != text {
                // A box that hugged its text is refitted to the new font or size (Thai edition).
                let fitted = crate::content_ui::restyled(&text, style.clone(), page_width);
                // The reusable style follows the selection only when the edit took, so a refused one adds nothing odd later.
                if app.apply_edit(pdfcraft_engine::Edit::UpdateContent { page, index, content: pdfcraft_engine::AddedContent::Text(fitted) }) {
                    app.text_style = pdfcraft_engine::AddedText { text: String::new(), rect: [0.0; 4], aligns: Vec::new(), ..style };
                }
            }
        }
        None if app.quick_tool == crate::QuickTool::AddText => {
            crate::content_ui::hint(ui, t);
            let mut style = app.text_style.clone();
            added_text_format(ui, t, &mut style, None);
            app.text_style = style;
        }
        None => {}
    }
}

/// Thai edition: the edit giving cover box `index` of `page` colour `c` (RGB 0–1): its one-pixel
/// picture replaced by one of the new colour, its box kept, as one undo step.
pub(crate) fn recolour_cover(page: usize, index: usize, c: [f64; 3]) -> Option<pdfcraft_engine::Edit> {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let png = pdfcraft_engine::export::encode_png(1, 1, &[r, g, b, 255]).ok()?;
    Some(pdfcraft_engine::Edit::ReplaceImage { page, index, name: "cover.png".into(), bytes: std::sync::Arc::new(png) })
}

/// Format text for the text boxes selected on the page (Thai edition): one click, Shift+click or
/// a box dragged around them, paragraphs of the page and added text alike. It shows the first
/// box's look, and what is changed there is changed in every box, the rest of each box's look
/// kept, as one undo step; the boxes stay selected. `false` when no text box is selected.
fn selected_boxes_format(app: &mut PdfCraftApp, ui: &mut egui::Ui, t: &Tokens) -> bool {
    let Some((i, id)) = app.active_ids() else { return false };
    if app.views[i].line_editor.is_some() {
        return false;
    }
    let Some(doc) = app.session.get(id) else { return false };
    let Some((page, targets)) = crate::restyle::text_targets(&app.views[i], doc) else { return false };
    let Some(first) = targets.first().and_then(|t| crate::restyle::look_of(doc, page, *t)) else { return false };
    if targets.len() > 1 {
        ui.label(egui::RichText::new(crate::i18n::fmt(tl!("{n} text boxes"), &[("n", &targets.len().to_string())])).color(t.text_muted));
    }
    // A paragraph of several colours or sizes alone: the painter copies each part (Thai edition).
    let runs = match targets.as_slice() {
        [only] if only.kind == pdfcraft_engine::ObjectKind::Text => {
            doc.text_blocks(page).get(only.index).map_or(Vec::new(), |b| crate::edit_text_ui::paragraph_runs(b, &doc.text_lines(page)))
        }
        _ => Vec::new(),
    };
    let runs_shown = runs.clone();
    // OCR rows among the boxes: their invisible text reads as black (Thai edition; see below).
    let ocr_rows = {
        let blocks = doc.text_blocks(page);
        targets.iter().any(|t| t.kind == pdfcraft_engine::ObjectKind::Text && blocks.get(t.index).is_some_and(|b| b.invisible))
    };
    let clear = painter_button(app, ui, i, &first.text, runs, first.source_font.as_deref());
    // Clear formatting (Thai edition): every box selected back to the plain look.
    if clear {
        let change = crate::content_ui::LookPreview {
            family: Some(plain_family()),
            color: Some([0.0; 3]),
            bold: Some(false),
            italic: Some(false),
            underline: Some(false),
            clear: true,
            ..Default::default()
        };
        let Some(doc) = app.session.get(id) else { return true };
        let xf = app.views[i].page_xform(page);
        if let Some(edit) = crate::restyle::restyle_edit(doc, page, &targets, &change, xf.as_ref()) {
            app.views[i].objects.keep_after_restyle();
            app.apply_edit(edit);
        }
        return true;
    }
    let mut look = first.text.clone();
    // Its underline shows as it is, so it can be turned off here too (Thai edition).
    // Its spacing too, so what is picked there reaches the boxes (Thai edition): it was dropped.
    // A paragraph's scale and spacing as the page has them (Thai edition), for its arrows to
    // step from.
    let (scale0, spacing0) = app
        .session
        .get(id)
        .zip(targets.first())
        .and_then(|(doc, t)| crate::restyle::spacing_of(doc, page, *t))
        .unwrap_or((100.0, first.text.char_spacing));
    let extras0 =
        crate::edit_text_ui::Extras { underline: first.text.underline, line_spacing: first.text.line_spacing, char_spacing: spacing0, scale: scale0 };
    let mut extras = extras0;
    let mut shown = match &first.source_font {
        // An OCR layer's font is nobody's choice: the box shows as what draws it.
        Some(font) if font != pdfcraft_fonts::thai_text::INVISIBLE_NAME => readable_font_name(font),
        _ => look.family.label().to_owned(),
    };
    if first.source_font.as_deref().is_some_and(|f| !crate::restyle::font_available(f)) {
        shown = format!("{shown} ({})", tl!("not on this computer"));
    }
    // Scale for paragraphs among them; added text has none of its own (Thai edition).
    let scale = targets.iter().any(|t| t.kind == pdfcraft_engine::ObjectKind::Text);
    let out = crate::format_text_ui::panel(
        ui,
        t,
        &mut look,
        Some(&mut extras),
        crate::format_text_ui::Fonts { sources: None, shown, mixed_size: false, directions: true, scale },
        None,
    );
    if let Some(crate::format_text_ui::FontChoice::Family(family)) = out.font {
        look.family = family;
    }
    let underline = (extras.underline != extras0.underline).then_some(extras.underline);
    let mut change = crate::restyle::change_between(&first.text, &look, underline);
    change.line_spacing = (extras.line_spacing != extras0.line_spacing).then_some(extras.line_spacing);
    change.char_spacing = (extras.char_spacing != extras0.char_spacing).then_some(extras.char_spacing);
    change.scale = (extras.scale != extras0.scale && scale).then_some(extras.scale);
    // Thai edition: the colour shown for a paragraph of several colours is its first part's, so
    // a swatch of that colour clicked still colours all of it. An OCR row's invisible text reads
    // as black, and black picked for it draws it in black: it changed nothing, and another colour
    // had to be picked first.
    if change.is_empty() && out.colour_picked && (!runs_shown.is_empty() || ocr_rows) {
        change.color = Some(look.color);
    }
    // An alignment clicked counts though it is the one shown (Thai edition): a row left of
    // centre in its box shows as left, and Align left takes it to the box's left edge.
    if change.is_empty() && out.align_picked {
        change.align = Some(look.align);
    }
    if change.is_empty() {
        return true;
    }
    let Some(doc) = app.session.get(id) else { return true };
    let xf = app.views[i].page_xform(page);
    if let Some(edit) = crate::restyle::restyle_edit(doc, page, &targets, &change, xf.as_ref()) {
        // Paragraphs turned into added boxes are new objects: those are selected afterwards.
        let turned = change.direction.is_some() && targets.iter().any(|t| t.kind == pdfcraft_engine::ObjectKind::Text);
        if turned {
            app.views[i].objects.keep_after_turn();
        } else {
            app.views[i].objects.keep_after_restyle();
        }
        app.apply_edit(edit);
    }
    true
}

/// The format painter (Thai edition), as in Word: a click takes `look` for the next text box
/// clicked, a double click for every box clicked until Esc. `source_font` is the paragraph's own
/// font: one this computer lacks is named, as the boxes it is given to get a stand-in.
fn painter_button(
    app: &mut PdfCraftApp,
    ui: &mut egui::Ui,
    i: usize,
    look: &pdfcraft_engine::AddedText,
    runs: Vec<pdfcraft_engine::TextRun>,
    source_font: Option<&str>,
) -> bool {
    let on = app.views.get(i).is_some_and(|v| v.format_painter.is_some());
    // Clear formatting beside it (Thai edition): back to the plain look, as in Word.
    let (resp, clear) = ui
        .horizontal(|ui| {
            let painter = crate::widgets::icon_pill(ui, "brush", tl!("Format painter"), on)
                .tip(tl!("Click, then click a text box to give it this format. Double-click to format several boxes; Esc stops."));
            (painter, clear_button(ui))
        })
        .inner;
    let Some(view) = app.views.get_mut(i) else { return clear };
    let keep = resp.double_clicked();
    if resp.clicked() || keep {
        view.format_painter = if on && !keep { None } else { Some(crate::restyle::Painter { look: look.clone(), keep, runs }) };
        if view.format_painter.is_some()
            && let Some(font) = source_font.filter(|f| !crate::restyle::font_available(f))
            && let Some(message) =
                crate::restyle::missing_font_message(&[(crate::restyle::plain_name(font).to_owned(), look.family.label().to_owned())])
        {
            app.notify(message);
        }
    }
    ui.add_space(4.0);
    clear
}

/// The Clear formatting button (Thai edition); `true` when it was clicked.
fn clear_button(ui: &mut egui::Ui) -> bool {
    crate::widgets::icon_pill(ui, "eraser", tl!("Clear formatting"), false)
        .tip(tl!("Back to TH Sarabun PSK in black: not bold, italic or underlined, nor raised or lowered. The size stays."))
        .clicked()
}

/// The family Clear formatting gives text (Thai edition): TH Sarabun PSK, which has Thai and
/// English alike, or Helvetica in a build without it.
pub(crate) fn plain_family() -> pdfcraft_engine::FontFamily {
    if pdfcraft_engine::FontFamily::Sarabun.craft(false, false).is_some() {
        pdfcraft_engine::FontFamily::Sarabun
    } else {
        pdfcraft_engine::FontFamily::Helvetica
    }
}

/// `look` with its formatting cleared (Thai edition): the plain family, black, not bold, italic or
/// underlined, no parts of their own (and so nothing raised or lowered). Its size, alignment,
/// spacing and direction stay.
pub(crate) fn cleared(look: &pdfcraft_engine::AddedText) -> pdfcraft_engine::AddedText {
    let mut plain =
        pdfcraft_engine::AddedText { family: plain_family(), bold: false, italic: false, underline: false, runs: Vec::new(), ..look.clone() };
    plain.set_ink(None);
    plain.set_color([0.0; 3]);
    plain
}

/// Format text for added text: the standard families, size, colour, style and alignment
/// (of the lines `paragraphs` selects, while the text is being typed).
fn added_text_format(
    ui: &mut egui::Ui,
    t: &Tokens,
    style: &mut pdfcraft_engine::AddedText,
    paragraphs: Option<crate::format_text_ui::Paragraphs>,
) -> crate::format_text_ui::Outcome {
    let shown = style.family.label().to_string();
    let out = crate::format_text_ui::panel(
        ui,
        t,
        style,
        None,
        crate::format_text_ui::Fonts { sources: None, shown, mixed_size: false, directions: true, scale: false },
        paragraphs,
    );
    if let Some(crate::format_text_ui::FontChoice::Family(family)) = out.font {
        style.family = family;
    }
    out
}

impl PdfCraftApp {
    /// Format text changed while added text is being typed in view `index`: the box takes the new
    /// style at once and stays open. Text already on the page is updated with what has been typed,
    /// as one undoable change; new text waits until it is finished. Text typed after this styling
    /// starts from it too.
    pub(crate) fn restyle_draft(&mut self, index: usize, mut style: pdfcraft_engine::AddedText) {
        // A gray or CMYK ink the colour no longer shows goes now (#6440): kept, the draft would
        // differ from the item the page reads back without it, and a later pick of the ink's
        // look would bring it back.
        style.drop_stale_ink();
        let Some(view) = self.views.get_mut(index) else { return };
        // Text the standard fonts can't draw stays in the box, unwritten, until it is corrected (#125).
        let blocked = view.content.blocked().is_some();
        let Some(d) = view.content.draft.as_mut() else { return };
        let committed = d.style.clone();
        // Thai edition: a font, bold, italic, size, colour or underline for a selected part of the
        // box makes it text of the page, that part in its own look, as one undo step (an added box
        // has one look). The paragraph it became opens in Edit text with the part still selected,
        // so a second choice reaches the same text.
        if !blocked
            && let Some((edit, chars)) = crate::content_ui::part_styled_draft(
                d,
                &style,
                self.session.get(view.id).and_then(|doc| doc.info.pages.get(d.page)).map(|p| f64::from(p.width)),
            )
        {
            let (page, text) = (d.page, d.text.trim_end().to_string());
            // Only Edit text & images opens page paragraphs; the Add text tool leaves it closed.
            let reopen = self.quick_tool == crate::QuickTool::EditText;
            if self.apply_edit(edit)
                && let Some(v) = self.views.get_mut(index)
            {
                v.content.draft = None;
                if !reopen {
                    return;
                }
                let blocks = self.session.get(v.id).map(|doc| doc.text_blocks(page)).unwrap_or_default();
                let visible = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
                if let Some(b) = blocks.iter().rev().find(|b| visible(&b.editor_text) == visible(&text)) {
                    v.pending_text_open = Some((page, pdfcraft_engine::BlockKey::of(b)));
                    v.pending_text_selection = Some(pdfcraft_engine::editor_range(&text, &b.editor_text, chars));
                }
            }
            return;
        }
        // Aligning stops the box following its text (Thai edition, the owner's choice): the text
        // is aligned inside the box as it stands.
        if style.align != committed.align || style.aligns != committed.aligns {
            d.auto = false;
        }
        // `text` and `rect` stay what the page has; the rest is the new style.
        d.style = pdfcraft_engine::AddedText { text: committed.text.clone(), rect: committed.rect, ..style };
        d.focus = true;
        self.text_style = pdfcraft_engine::AddedText { text: String::new(), rect: [0.0; 4], aligns: Vec::new(), ..d.style.clone() };
        let (page, item) = (d.page, d.index);
        let text = d.text.trim_end().to_string();
        let Some(item) = item.filter(|_| !text.trim().is_empty() && !blocked) else { return };
        let aligns = pdfcraft_engine::paragraph_align::remap(&d.text, &text, &d.style.aligns);
        let updated = pdfcraft_engine::AddedText { text, rect: d.rect, aligns, ..d.style.clone() };
        if updated == committed {
            return;
        }
        if self.apply_edit(pdfcraft_engine::Edit::UpdateContent { page, index: item, content: pdfcraft_engine::AddedContent::Text(updated.clone()) })
            && let Some(d) = self.views.get_mut(index).and_then(|v| v.content.draft.as_mut())
        {
            // What the page has now. The aligns stay those of the text in the box.
            d.style = pdfcraft_engine::AddedText { aligns: std::mem::take(&mut d.style.aligns), ..updated };
            // The page has the box's text: its typing history restarts at the next claim, even
            // when the restyle left the text as it was, so a Redo can't put undone typing back.
            d.typing_from = None;
        }
    }

    /// Apply the open paragraph's formatting as one change; the paragraph stays open.
    pub(crate) fn apply_line_format(&mut self, index: usize, mut ed: crate::edit_text_ui::LineEditor, ctx: Option<&egui::Context>) {
        let edit = pdfcraft_engine::Edit::EditTextBlock { page: ed.page, block: ed.block, text: ed.text.clone(), style: ed.style() };
        if self.apply_edit(edit) {
            ed.applied();
            if let Some(doc) = self.session.get(self.views[index].id)
                && let Some(block) = doc.text_blocks(ed.page).get(ed.block)
            {
                ed.refresh_source(block, doc.text_lines(ed.page));
                if let Some(ctx) = ctx {
                    ed.fonts = crate::edit_text_ui::install_source_fonts(ctx, doc, ed.page);
                }
            }
        }
        self.views[index].line_editor = Some(ed);
    }
}

#[cfg(test)]
mod font_source_tests {
    /// Thai edition: Format text lists each font of the page once, named by its program, a
    /// resource of the page first, while every resource keeps its name for reading.
    #[test]
    fn each_font_is_listed_once_by_its_own_name() {
        let Some((bytes, _)) = pdfcraft_engine::FontFamily::Sarabun.craft(false, false).and_then(pdfcraft_fonts::face_data) else {
            return; // built without craft-fonts
        };
        let regular = bytes.to_vec();
        let mut programs: Vec<(String, String, Vec<u8>)> =
            (0..40).map(|k| (format!("PCFull{k}"), "BCDHEETHSarabunPSK".to_owned(), regular.clone())).collect();
        programs.insert(0, ("PCApprovedTH Sarabun PSK Regular".into(), "THSarabunPSK".into(), regular.clone()));
        let (all, menu) = super::font_sources(programs, "", &[]);
        assert_eq!(all.len(), 41);
        assert_eq!(menu.len(), 1, "{menu:?}");
        assert_eq!(menu[0].0, "PCFull0", "a resource of the page");
        assert!(menu[0].1.starts_with("TH Sarabun PSK"), "named by the program: {menu:?}");
    }

    /// Thai edition: a font of the page reads as people name it, without its subset tag, its words
    /// apart and its style after them.
    #[test]
    fn fonts_of_the_page_read_as_people_name_them() {
        for (pdf, shown) in [
            ("LQQKTR+AngsanaNew", "Angsana New"),
            ("WJFYRV+AngsanaNew-Bold", "Angsana New Bold"),
            ("THSarabunPSK-BoldItalic", "TH Sarabun PSK Bold Italic"),
            ("THSarabunPSK-Regular", "TH Sarabun PSK"),
            ("OXECJL+Arial-BoldMT", "Arial Bold"),
            ("TimesNewRomanPSMT", "Times New Roman"),
            ("TH Sarabun New,Bold", "TH Sarabun New Bold"),
            ("Tahoma", "Tahoma"),
            ("", ""),
        ] {
            assert_eq!(super::readable_font_name(pdf), shown, "{pdf}");
        }
    }

    /// Thai edition: of a font the page holds as many subsets, the menu picks one that has the
    /// paragraph's letters, not the biggest (which lacked "ห", so picking the font failed).
    #[test]
    fn the_menu_picks_the_subset_that_has_the_letters() {
        let Some((bytes, _)) = pdfcraft_engine::FontFamily::Sarabun.craft(false, false).and_then(pdfcraft_fonts::face_data) else {
            return; // built without craft-fonts
        };
        let thai = bytes.to_vec();
        let name = super::readable_font_name(&pdfcraft_fonts::embedding::names(&thai).map(|(_, ps)| ps).unwrap_or_default());
        // A bigger program of the same name that has no letters at all.
        let programs = vec![("PCFull0".to_owned(), name.clone(), thai.clone()), ("PCFull1".to_owned(), name, vec![0; thai.len() * 2])];
        let (_, menu) = super::font_sources(programs, "หนังสือ", &["PCFull1".to_owned()]);
        assert_eq!(menu.len(), 1, "{menu:?}");
        assert_eq!(menu[0].0, "PCFull0", "the subset with the letters");
    }

    /// Thai edition: the file's fonts show a row a family, and picking one keeps the text's weight
    /// and slant.
    #[test]
    fn the_files_fonts_show_a_row_a_family() {
        let menu: Vec<(String, String)> = [
            ("F1", "Angsana UPC Bold"),
            ("F2", "Angsana UPC"),
            ("F3", "Angsana UPC Italic"),
            ("F4", "Angsana UPC Bold Italic"),
            ("F5", "TH Sarabun PSK Italic"),
            ("F6", "Tahoma"),
        ]
        .iter()
        .map(|(r, l)| (r.to_string(), l.to_string()))
        .collect();
        let rows = super::by_family(&menu);
        let shown: Vec<(&str, &str)> = rows.iter().map(|(r, l)| (r.as_str(), l.as_str())).collect();
        assert_eq!(shown, [("F2", "Angsana UPC"), ("F5", "TH Sarabun PSK"), ("F6", "Tahoma")], "the regular face stands for its family");
        let all = |_: &str| true;
        assert_eq!(super::face_of(&menu, "F2", true, false, all), "F1");
        assert_eq!(super::face_of(&menu, "F2", true, true, all), "F4");
        assert_eq!(super::face_of(&menu, "F2", false, false, all), "F2");
        assert_eq!(super::face_of(&menu, "F5", true, false, all), "F5", "no bold face: the one there is");
        // A face that can't draw the text is never picked: the regular face, else none.
        assert_eq!(super::face_of(&menu, "F2", true, true, |r| r != "F4"), "F2");
        assert_eq!(super::face_in_family(&menu, "Angsana UPC", true, true, |r| r == "F3"), None);
        // B or I: the face of that style, never the regular one in its place (owner's report).
        assert_eq!(super::toggled_face(&menu, None, "Angsana UPC", true, false, all), Some("F1".into()));
        assert_eq!(super::toggled_face(&menu, Some("F2"), "Tahoma", false, true, all), Some("F3".into()), "the chosen face's family");
        assert_eq!(super::toggled_face(&menu, Some("F1"), "Angsana UPC", false, false, all), Some("F2".into()), "B off: the regular face");
        assert_eq!(super::toggled_face(&menu, None, "Angsana UPC", true, false, |r| r != "F1"), None, "no bold face fits: none");
        assert_eq!(super::toggled_face(&menu, Some("F2"), "Angsana UPC", true, true, |r| r == "F2"), None);
        assert_eq!(super::toggled_face(&menu, None, "TH Sarabun PSK", true, false, all), None, "no bold face at all");
        assert_eq!(super::toggled_face(&menu, Some("F9"), "Angsana UPC", true, false, all), Some("F9".into()), "a face not listed stays");
        assert_eq!(super::family_and_style("Angsana UPC Bold Italic"), ("Angsana UPC".into(), true, true));
        assert_eq!(super::family_and_style("Bold"), ("Bold".into(), false, false), "a family keeps a word");
        // A family named with a style word keeps it when its style is said (owner's report).
        assert_eq!(super::family_and_style("Britannic Bold Regular"), ("Britannic Bold".into(), false, false));
        // A font no family here has is drawn bold on itself; a standard one has its own bold.
        assert!(super::stood_in_for("ABCDEF+NoSuchFontAnywhere-Regular"));
        assert!(!super::stood_in_for("ABCDEF+Arial,Bold"));
        assert!(!super::stood_in_for("Helvetica"));
        assert_eq!(super::family_and_style("Britannic Bold Bold"), ("Britannic Bold".into(), true, false));
        assert_eq!(super::family_and_style("Angsana UPC Italic"), ("Angsana UPC".into(), false, true));
        // A font MaewPDF embedded whole that can't write the letters (Thai edition, owner's log:
        // "font resource PCFull29 (failed)"): its family writes them; a font that can, itself.
        if pdfcraft_engine::FontFamily::Sarabun.craft(false, false).is_some() {
            assert_eq!(super::family_in_place_of(Some("THSarabunPSK"), false), Some(pdfcraft_engine::FontFamily::Sarabun));
        }
        assert_eq!(super::family_in_place_of(Some("THSarabunPSK"), true), None, "it fits: itself");
        assert_eq!(super::family_in_place_of(Some("ABCDEF+NoSuchFontAnywhere"), false), None, "no family: itself, and the edit says why");
    }

    /// Thai edition: the menu leaves out symbol fonts and fonts without the paragraph's letters,
    /// but not a font the paragraph is drawn in.
    #[test]
    fn the_menu_leaves_out_fonts_that_cannot_draw_the_paragraph() {
        let Some((bytes, _)) = pdfcraft_engine::FontFamily::Sarabun.craft(false, false).and_then(pdfcraft_fonts::face_data) else {
            return; // built without craft-fonts
        };
        let thai = bytes.to_vec();
        let latin = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf").to_vec();
        let programs = || {
            vec![
                ("PCFull0".to_owned(), "THSarabunPSK".to_owned(), thai.clone()),
                ("F2".to_owned(), "Inter".to_owned(), latin.clone()),
                ("F3".to_owned(), "UOEMPZ+Wingdings2".to_owned(), Vec::new()),
            ]
        };
        let labels = |menu: Vec<(String, String)>| menu.into_iter().map(|(_, l)| l).collect::<Vec<_>>();
        let (_, menu) = super::font_sources(programs(), "ไม่มีริ้วรอย", &[]);
        assert_eq!(labels(menu), ["TH Sarabun PSK Regular"], "Inter has no Thai, Wingdings is symbols");
        let (_, menu) = super::font_sources(programs(), "ไม่มีริ้วรอย", &["F2".to_owned()]);
        assert_eq!(labels(menu), ["TH Sarabun PSK Regular", "Inter Regular"], "the paragraph's own font stays");
    }
}
