//! Add a stamp ▸ Certified true copy (MaewPDF): the window that sets the stamp up, with the stamp
//! shown as it will be, and the tool that places it with a click.

use std::sync::Arc;

use egui::{Align, Layout};
use pdfcraft_engine::certified_copy::{CertifiedCopy, MAX_LINE};
use serde::{Deserialize, Serialize};

use crate::stamps_ui::CustomStamp;
use crate::theme::{self, Tokens};
use crate::{Dialog, PdfCraftApp, QuickTool, widgets};

/// The inks the stamp comes in, blue first as most offices sign copies in blue.
const INKS: [(&str, [u8; 3]); 3] = [("Blue", [18, 60, 170]), ("Black", [20, 20, 20]), ("Red", [190, 30, 30])];

/// The stamp's settings, kept with the app's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub position: String,
    pub purpose: String,
    /// Draw the saved Fill & Sign signature; otherwise a dotted line to sign on.
    pub signature: bool,
    pub date: bool,
    pub thai_digits: bool,
    pub frame: bool,
    /// Index into [`INKS`].
    pub ink: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: String::new(),
            position: String::new(),
            purpose: String::new(),
            signature: true,
            date: true,
            thai_digits: false,
            frame: false,
            ink: 0,
        }
    }
}

#[derive(Default)]
pub struct CertifiedCopyDraft {
    pub settings: Settings,
    /// The stamp the tool places.
    pub(crate) stamp: Option<CustomStamp>,
    /// The stamp shown in the window, and what it was drawn from.
    preview: Option<(CertifiedCopy, Result<(Arc<Vec<u8>>, egui::TextureHandle), String>)>,
}

impl PdfCraftApp {
    /// Open the stamp's window.
    pub(crate) fn open_certified_copy(&mut self) {
        self.dialog = Some(Dialog::CertifiedCopy);
    }

    /// What the stamp says with the settings as they are, dated today.
    fn certified_copy(&self) -> CertifiedCopy {
        let s = &self.certified_copy.settings;
        let format = if s.thai_digits { "๐d mmmm bbbb" } else { "d mmmm bbbb" };
        let color = INKS.get(s.ink).unwrap_or(&INKS[0]).1.map(|c| f64::from(c) / 255.0);
        CertifiedCopy {
            purpose: s.purpose.clone(),
            signature: self.signature.as_ref().filter(|_| s.signature).and_then(crate::fill_sign::SavedSig::graphic),
            name: s.name.clone(),
            position: s.position.clone(),
            date: if s.date { self.session.today_text(Some(format), Some("th")).unwrap_or_default() } else { String::new() },
            color,
            frame: s.frame,
        }
    }

    /// Take the stamp up to place it with a click. `false`, with a message, when it can't be made.
    pub(crate) fn start_certified_copy(&mut self) -> bool {
        match self.certified_copy().file() {
            Ok(file) => {
                self.certified_copy.stamp = Some(CustomStamp {
                    category: String::new(),
                    name: pdfcraft_engine::certified_copy::HEADING.into(),
                    file: file.name,
                    page: file.page,
                    data: file.bytes,
                    line: None,
                });
                self.quick_tool = QuickTool::CertifiedCopy;
                self.notify_tr("Click on the page to place the stamp");
                true
            }
            Err(e) => {
                self.notify_error(e);
                false
            }
        }
    }
}

/// The stamp drawn at twice its size, for the window.
fn draw(ctx: &egui::Context, copy: &CertifiedCopy) -> Result<(Arc<Vec<u8>>, egui::TextureHandle), String> {
    let bytes = copy.pdf()?;
    let mut renderer = pdfcraft_render::PageRenderer::new(bytes.clone(), Default::default());
    let out = renderer.render(pdfcraft_render::RenderRequest { page: 0, scale: 2.0 * ctx.pixels_per_point().clamp(1.0, 3.0), ..Default::default() });
    if let Some(e) = out.error {
        return Err(e);
    }
    let image = crate::canvas::texture_image([out.width as usize, out.height as usize], out.rgba);
    Ok((bytes, ctx.load_texture("certified-copy", image, egui::TextureOptions::LINEAR)))
}

/// The window. Returns (place it, cancel).
pub(crate) fn body(ui: &mut egui::Ui, app: &mut PdfCraftApp, t: &Tokens) -> (bool, bool) {
    ui.set_width(420.0);
    ui.label(egui::RichText::new(tl!("Certified true copy")).font(theme::semibold(18.0)));
    ui.add_space(8.0);
    let copy = app.certified_copy();
    if app.certified_copy.preview.as_ref().is_none_or(|(of, _)| *of != copy) {
        let drawn = draw(ui.ctx(), &copy);
        app.certified_copy.preview = Some((copy, drawn));
    }
    // On paper, whatever the theme: the page the stamp goes on is white.
    let (sheet, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 176.0), egui::Sense::hover());
    ui.painter().rect(sheet, 6.0, egui::Color32::WHITE, egui::Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    let mut ready = false;
    match app.certified_copy.preview.as_ref().map(|(_, drawn)| drawn) {
        Some(Ok((_, texture))) => {
            ready = true;
            let size = texture.size_vec2();
            let k = ((sheet.width() - 16.0) / size.x).min((sheet.height() - 16.0) / size.y);
            let at = egui::Rect::from_center_size(sheet.center(), size * k);
            ui.painter().image(texture.id(), at, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        Some(Err(e)) => {
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(sheet.shrink(10.0)).layout(Layout::top_down(Align::Min)));
            inside.label(egui::RichText::new(e).color(egui::Color32::from_rgb(0xB0, 0x20, 0x20)));
        }
        None => {}
    }
    ui.add_space(10.0);
    let has_signature = app.signature.is_some();
    let s = &mut app.certified_copy.settings;
    egui::Grid::new("certified-copy").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
        for (label, text, hint) in [
            (tl!("Name:"), &mut s.name, tl!("e.g. Somying Jaidee")),
            (tl!("Position:"), &mut s.position, tl!("may be left empty")),
            (tl!("Use only for:"), &mut s.purpose, tl!("e.g. a job application")),
        ] {
            let l = ui.label(label);
            ui.add(widgets::line(text).desired_width(280.0).char_limit(MAX_LINE).hint_text(hint)).labelled_by(l.id);
            ui.end_row();
        }
        ui.label(tl!("Ink:"));
        ui.horizontal(|ui| {
            for (i, (name, _)) in INKS.iter().enumerate() {
                ui.radio_value(&mut s.ink, i, tl!(name));
            }
        });
        ui.end_row();
    });
    ui.add_space(6.0);
    ui.add_enabled_ui(has_signature, |ui| ui.add(widgets::checkbox(&mut s.signature, tl!("Draw my saved signature"))));
    if !has_signature {
        ui.label(
            egui::RichText::new(tl!("No signature is saved yet, so a line is left to sign on. Save one in Fill & Sign.")).small().color(t.text_muted),
        );
    }
    ui.add(widgets::checkbox(&mut s.date, tl!("Today's date")));
    ui.add_enabled_ui(s.date, |ui| ui.add(widgets::checkbox(&mut s.thai_digits, tl!("Date in Thai digits"))));
    ui.add(widgets::checkbox(&mut s.frame, tl!("Frame round the stamp")));
    ui.add_space(12.0);
    let (mut place, mut cancel) = (false, false);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui.add_enabled_ui(ready, |ui| widgets::pill_button(ui, tl!("Place on the page"), true)).inner.clicked() {
            place = true;
        }
        if widgets::pill_button(ui, tl!("Cancel"), false).clicked() {
            cancel = true;
        }
    });
    (place, cancel)
}
