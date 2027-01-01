//! Word, Excel, PowerPoint and CSV files joining the list (MaewPDF): another program turns each
//! into a PDF, which takes seconds, so it runs on a thread of its own, one file at a time. Files
//! added together wait for each other and join the list together, in the order they were added.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use super::files::Incoming;
use super::{Arc, PdfCraftApp};

type Converted = Result<Arc<Vec<u8>>, String>;

/// Files on their way into the list.
pub(crate) struct Converting {
    /// Makes the PDF; tests put their own here, so none starts Office.
    pub(super) convert: fn(&str, &Arc<Vec<u8>>) -> Converted,
    /// What was added together, oldest first.
    batches: VecDeque<Vec<Incoming>>,
    /// The file of the oldest batch being converted, by its place there.
    running: Option<(usize, Receiver<Converted>)>,
}

impl Default for Converting {
    fn default() -> Self {
        let convert = |name: &str, bytes: &Arc<Vec<u8>>| pdfcraft_engine::office_to_pdf(name, bytes).map_err(|e| e.to_string());
        Converting { convert, batches: VecDeque::new(), running: None }
    }
}

impl Converting {
    pub(crate) fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    /// The name of the file being converted.
    pub(crate) fn name(&self) -> Option<&str> {
        let (at, _) = self.running.as_ref()?;
        self.batches.front()?.get(*at).map(|f| f.name.as_str())
    }

    pub(super) fn add(&mut self, batch: Vec<Incoming>) {
        self.batches.push_back(batch);
    }

    /// Take in a finished conversion and start the next. Gives back a batch whose files are all
    /// PDFs (or have a reason why not).
    fn step(&mut self, ctx: Option<&egui::Context>) -> Option<Vec<Incoming>> {
        if let Some((at, receiver)) = &self.running {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err("the conversion stopped unexpectedly".into()),
            };
            if let Some(file) = self.batches.front_mut().and_then(|batch| batch.get_mut(*at)) {
                file.converted = Some(result);
            }
            self.running = None;
        }
        let batch = self.batches.front_mut()?;
        let Some((at, file)) = batch.iter_mut().enumerate().find(|(_, f)| f.needs_converting()) else { return self.batches.pop_front() };
        let (reply, receiver) = channel();
        let (name, bytes, ctx, convert) = (file.name.clone(), file.bytes.clone(), ctx.cloned(), self.convert);
        let thread = std::thread::Builder::new().name("combine-convert".into()).spawn(move || {
            let result = pdfcraft_engine::guard(|| convert(&name, &bytes)).unwrap_or_else(Err);
            let _ = reply.send(result);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        match thread {
            Ok(_) => self.running = Some((at, receiver)),
            Err(e) => file.converted = Some(Err(e.to_string())),
        }
        None
    }
}

impl PdfCraftApp {
    /// Move the files being converted for the list along. Called every frame.
    pub(crate) fn poll_combine_conversions(&mut self) {
        let ctx = self.ctx.clone();
        while let Some(batch) = self.combine_converting.step(ctx.as_ref()) {
            // The tab is not brought to the front: the user may be elsewhere by now.
            self.add_to_combine_list(batch);
        }
    }
}
