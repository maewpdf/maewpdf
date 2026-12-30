//! View ▸ Read out loud (MaewPDF): the installed voices read the selected text, or the document
//! from the current page on, while the view follows; a small bar pauses, stops and sets the speed.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Align2, Color32, CornerRadius, Stroke, vec2};
use pdfcraft_engine::read_aloud::{Passage, Reader};
use pdfcraft_engine::{DocId, read_aloud};
use pdfcraft_platform::speech::{self, Control, Voice};
use serde::{Deserialize, Serialize};

use crate::PdfCraftApp;
use crate::theme::{self, Tokens};

/// The speeds the bar offers.
const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// The reader's settings, kept with the app's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub speed: f64,
    /// The chosen voices by name; empty takes the first that speaks the language.
    pub thai_voice: String,
    pub other_voice: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { speed: 1.0, thai_voice: String::new(), other_voice: String::new() }
    }
}

/// How a passage is spoken: the platform's voices, or a test's.
pub type Say = Arc<dyn Fn(&str, &Voice, &Control) -> Result<(), String> + Send + Sync>;

/// The voices and how they speak; tests put their own in.
#[derive(Clone)]
pub struct Speech {
    pub voices: Vec<Voice>,
    pub say: Say,
}

impl Speech {
    fn system() -> Result<Self, String> {
        Ok(Self { voices: speech::voices()?, say: Arc::new(speech::say) })
    }
}

/// What the speaking thread tells the app.
enum Told {
    Page(usize),
    /// Over: whether anything was said.
    Finished(bool),
    Failed(String),
}

/// Reading that is under way.
pub(crate) struct Reading {
    doc: DocId,
    /// The page being read; `None` for selected text.
    page: Option<usize>,
    control: Arc<Control>,
    told: Receiver<Told>,
    voices: Vec<Voice>,
    /// The chosen voices, which the speaking thread looks up for every passage.
    chosen: Arc<Mutex<Settings>>,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.control.stop();
    }
}

/// What to read.
enum What {
    Text(Vec<Passage>),
    Pages(Box<Reader>, usize),
}

struct Job {
    what: What,
    speech: Speech,
    chosen: Arc<Mutex<Settings>>,
    control: Arc<Control>,
    tell: Sender<Told>,
    ctx: Option<egui::Context>,
}

impl Job {
    fn tell(&self, told: Told) {
        // The app may have let go of this reading: then nobody listens, and `control` says stop.
        let _ = self.tell.send(told);
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    fn say_all(&self, passages: &[Passage]) -> Result<bool, String> {
        let mut any = false;
        for p in passages {
            if self.control.stopped() {
                break;
            }
            let chosen = {
                let settings = self.chosen.lock().unwrap_or_else(PoisonError::into_inner);
                if p.thai { settings.thai_voice.clone() } else { settings.other_voice.clone() }
            };
            let voice = match speech::voice_for(&self.speech.voices, p.language(), &chosen) {
                Some(v) => v,
                // Any voice makes something of Latin letters; only a Thai one reads Thai.
                None if !p.thai => self.speech.voices.first().ok_or("no voice is installed on this computer")?,
                None => return Err("no Thai voice is installed on this computer".into()),
            };
            (self.speech.say)(&p.text, voice, &self.control)?;
            any = true;
        }
        Ok(any)
    }

    fn run(mut self) {
        let said = match std::mem::replace(&mut self.what, What::Text(Vec::new())) {
            What::Text(passages) => self.say_all(&passages),
            What::Pages(mut reader, from) => self.say_pages(&mut reader, from),
        };
        self.tell(match said {
            Ok(any) => Told::Finished(any),
            Err(e) => Told::Failed(e),
        });
    }

    fn say_pages(&self, reader: &mut Reader, from: usize) -> Result<bool, String> {
        let mut any = false;
        for page in from..reader.pages() {
            if self.control.stopped() {
                break;
            }
            let passages = reader.page(page)?;
            if !passages.is_empty() {
                self.tell(Told::Page(page));
                any |= self.say_all(&passages)?;
            }
        }
        Ok(any)
    }
}

impl PdfCraftApp {
    /// Whether a document is being read out loud.
    pub fn reading_aloud(&self) -> bool {
        self.reading.is_some()
    }

    /// View ▸ Read out loud: start with the selected text, or from the current page; again stops.
    pub(crate) fn toggle_read_aloud(&mut self) {
        if self.reading.take().is_some() {
            return;
        }
        let Some((index, id)) = self.active_ids() else { return };
        let speech = match self.speech_override.clone().map_or_else(Speech::system, Ok) {
            Ok(s) => s,
            Err(e) => return self.notify_error(e),
        };
        let (Some(view), Some(doc)) = (self.views.get(index), self.session.get(id)) else { return };
        let (what, page) = match view.selected_text().map(|t| read_aloud::passages(&t)).filter(|p| !p.is_empty()) {
            Some(passages) => (What::Text(passages), None),
            None => (What::Pages(Box::new(Reader::new(doc.export_source())), view.current), Some(view.current)),
        };
        let control = Arc::new(Control::new(self.read_aloud.speed));
        let (tell, told) = std::sync::mpsc::channel();
        let voices = speech.voices.clone();
        let chosen = Arc::new(Mutex::new(self.read_aloud.clone()));
        let job = Job { what, speech, chosen: chosen.clone(), control: control.clone(), tell, ctx: self.ctx.clone() };
        match std::thread::Builder::new().name("maewpdf-read-aloud".into()).spawn(move || job.run()) {
            Ok(_) => self.reading = Some(Reading { doc: id, page, control, told, voices, chosen }),
            Err(e) => self.notify_error(e),
        }
    }

    /// Follow the reading: turn to the page being read, and put the bar away when it is over.
    pub(crate) fn poll_read_aloud(&mut self) {
        let Some(reading) = self.reading.as_mut() else { return };
        if self.session.get(reading.doc).is_none() {
            self.reading = None;
            return;
        }
        let (id, mut turn, mut over) = (reading.doc, None, None);
        while let Ok(told) = reading.told.try_recv() {
            match told {
                Told::Page(page) => {
                    if reading.page != Some(page) {
                        turn = Some(page);
                    }
                    reading.page = Some(page);
                }
                end => over = Some(end),
            }
        }
        if let Some(page) = turn
            && let Some(view) = self.views.iter_mut().find(|v| v.id == id)
        {
            view.go_to_page(page);
        }
        match over {
            Some(Told::Finished(any)) => {
                self.reading = None;
                if !any {
                    self.notify_tr("There is no text to read from here on. A scanned page needs Scan & OCR first.");
                }
            }
            Some(Told::Failed(e)) => {
                self.reading = None;
                self.notify_error(e);
            }
            _ => {}
        }
    }

    /// The reader's bar, over the foot of the pages in `area`.
    pub(crate) fn read_aloud_bar(&mut self, ctx: &egui::Context, area: egui::Rect, t: &Tokens) {
        let Some(reading) = self.reading.as_ref() else { return };
        let mut stop = false;
        let settings = &mut self.read_aloud;
        egui::Area::new(egui::Id::unique("read-aloud-bar"))
            .order(egui::Order::Middle)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(area.center_bottom() - vec2(0.0, 18.0))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(t.card)
                    .stroke(Stroke::new(1.0, t.border))
                    .corner_radius(CornerRadius::same(10))
                    .shadow(egui::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(if t.dark() { 90 } else { 30 }) })
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let paused = reading.control.paused();
                            let says = match reading.page {
                                Some(p) => crate::i18n::fmt(tl!("Reading page {n}"), &[("n", &(p + 1).to_string())]),
                                None => tl!("Reading the selected text").to_owned(),
                            };
                            ui.label(egui::RichText::new(says).font(theme::semibold(13.0)));
                            ui.separator();
                            if ui.button(if paused { tl!("Go on") } else { tl!("Pause") }).clicked() {
                                reading.control.set_paused(!paused);
                            }
                            stop = ui.button(tl!("Stop")).clicked();
                            ui.separator();
                            ui.menu_button(tl!("Speed"), |ui| {
                                for speed in SPEEDS {
                                    if ui.selectable_label(settings.speed == speed, format!("{speed}×")).clicked() {
                                        settings.speed = speed;
                                        reading.control.set_rate(speed);
                                        ui.close();
                                    }
                                }
                            });
                            ui.menu_button(tl!("Voice"), |ui| {
                                for v in &reading.voices {
                                    let chosen = if v.speaks("th") { &mut settings.thai_voice } else { &mut settings.other_voice };
                                    if ui.selectable_label(*chosen == v.name, format!("{} ({})", v.name, v.language)).clicked() {
                                        *chosen = v.name.clone();
                                        *reading.chosen.lock().unwrap_or_else(PoisonError::into_inner) = settings.clone();
                                        ui.close();
                                    }
                                }
                            });
                        });
                    });
            });
        if stop {
            self.reading = None;
        }
    }
}
