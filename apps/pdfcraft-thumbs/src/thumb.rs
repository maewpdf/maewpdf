//! Draws a PDF's first page as a small picture, within limits a folder full of strangers' files
//! needs. Anything that can't be drawn is `None`, and Windows shows the file's icon instead.

use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use pdfcraft_render::{PageRenderer, RenderConfig, RenderRequest, RequestKind};

/// Larger files keep their icon: the whole file is read into memory to draw it.
pub const MAX_FILE: u64 = 256 << 20;
/// How long a page may take before the file keeps its icon.
pub const TIME_LIMIT: Duration = Duration::from_secs(8);
/// The longest side drawn, whatever Windows asks for (it scales a smaller picture itself).
pub const MAX_SIDE: u32 = 1024;
const MIN_SIDE: u32 = 16;
/// As deep as the program's main thread on Windows allows, for nested page content.
const STACK: usize = 8 << 20;
/// The page's edge, so a white page shows on a white folder background.
const EDGE: [u8; 4] = [0xC4, 0xC4, 0xC4, 0xFF];

/// An opaque picture, rows from the top, four bytes a pixel: blue, green, red, 255.
#[derive(Debug, PartialEq, Eq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// What came of a drawing with a time limit.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Drawn(Thumbnail),
    /// Damaged, protected by a password, or nothing to draw.
    NotDrawn,
    /// The time ran out, and the drawing thread is still running.
    StillRunning,
}

/// The first page with its longer side `side` pixels, or `None` when it can't be drawn.
pub fn first_page(pdf: Vec<u8>, side: u32) -> Option<Thumbnail> {
    let side = side.clamp(MIN_SIDE, MAX_SIDE);
    // For the screen only, like the viewer: installed CJK faces may stand in for missing ones.
    let mut renderer = PageRenderer::new(Arc::new(pdf), RenderConfig::default().on_screen());
    let (w, h) = renderer.page_size(0)?;
    let scale = side as f32 / w.max(h);
    let page = renderer.render(RenderRequest { page: 0, kind: RequestKind::Pixels, tile: None, scale, tag: 0, preview: true });
    if page.error.is_some() || page.width == 0 || page.height == 0 {
        return None;
    }
    // The renderer's sizes are rounded up; what Windows asked for is a limit.
    let (width, height) = (page.width.min(side), page.height.min(side));
    let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
    for row in page.rgba.chunks_exact(page.width as usize * 4).take(height as usize) {
        for px in row.as_chunks::<4>().0.iter().take(width as usize) {
            bgra.extend_from_slice(&[px[2], px[1], px[0], 0xFF]);
        }
    }
    let mut picture = Thumbnail { width, height, bgra };
    picture.draw_edge();
    Some(picture)
}

impl Thumbnail {
    fn draw_edge(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        for (i, px) in self.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                *px = EDGE;
            }
        }
    }
}

/// [`first_page`] on its own thread, given up after `limit`.
pub fn first_page_within(pdf: Vec<u8>, side: u32, limit: Duration) -> Outcome {
    within(limit, move || first_page(pdf, side))
}

fn within(limit: Duration, draw: impl FnOnce() -> Option<Thumbnail> + Send + 'static) -> Outcome {
    let (tx, rx) = channel();
    let thread = std::thread::Builder::new().name("maewpdf-thumbnail".into()).stack_size(STACK).spawn(move || {
        // The receiver is gone once the time ran out; nobody wants the picture then.
        let _ = tx.send(draw());
    });
    let Ok(thread) = thread else { return Outcome::NotDrawn };
    match rx.recv_timeout(limit) {
        Err(RecvTimeoutError::Timeout) => Outcome::StillRunning,
        got => {
            // Finished (or panicked, which drops the sender): the library may be unloaded later,
            // so no thread of ours may still be running its code.
            let _ = thread.join();
            got.ok().flatten().map_or(Outcome::NotDrawn, Outcome::Drawn)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
