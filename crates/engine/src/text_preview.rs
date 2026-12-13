//! The page beneath an inline text editor, with the source glyphs removed on a COS clone; and,
//! the same way, the page beneath a dragged added item or the marks an Update replaces.

use std::sync::Arc;

use pdfcraft_render::{PageRenderer, RenderConfig, RenderPool, RenderRequest, RenderedPage};

use crate::{Document, guard};

pub struct TextEditPreview {
    page: usize,
    bytes: Arc<Vec<u8>>,
    config: RenderConfig,
}

impl TextEditPreview {
    pub fn renderer(&self) -> RenderPool {
        RenderPool::new(self.bytes.clone(), 1, self.config.clone())
    }

    pub fn render_background(&self, scale: f32) -> Result<RenderedPage, String> {
        render_one(&self.bytes, &self.config, self.page, scale)
    }
}

/// A document's pages without its marks of one kind ([`Document::without_marks`]).
pub struct UnmarkedPages {
    bytes: Arc<Vec<u8>>,
    config: RenderConfig,
    /// Parsed on the first [`Self::render_page`], once (a copy that can't be parsed isn't tried
    /// again), and kept: parsing costs about as much as reading the document.
    parsed: Option<PageRenderer>,
    /// How many times it was parsed.
    #[cfg(test)]
    builds: u64,
}

impl UnmarkedPages {
    pub fn renderer(&self) -> RenderPool {
        RenderPool::new(self.bytes.clone(), 1, self.config.clone())
    }

    /// `page` at `scale`, on this thread.
    pub fn render_page(&mut self, page: usize, scale: f32) -> Result<RenderedPage, String> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err("preview scale must be finite and positive".into());
        }
        if self.parsed.is_none() {
            self.parsed = Some(PageRenderer::new(self.bytes.clone(), self.config.clone()));
            #[cfg(test)]
            {
                self.builds += 1;
            }
        }
        let Some(renderer) = self.parsed.as_mut() else { return Err("the document could not be parsed".into()) };
        let out = guard(|| renderer.render(RenderRequest { page, scale, ..Default::default() }));
        let out = match out {
            Ok(out) => out,
            Err(e) => {
                // A panic may have left it half-way: parse afresh next time.
                self.parsed = None;
                return Err(e);
            }
        };
        if let Some(e) = &out.error {
            return Err(e.clone());
        }
        Ok(out)
    }

    /// How many times [`Self::render_page`] has parsed the document.
    #[cfg(test)]
    pub(crate) fn parser_builds(&self) -> u64 {
        self.builds
    }
}

/// `page` of `bytes` at `scale`, on this thread.
fn render_one(bytes: &Arc<Vec<u8>>, config: &RenderConfig, page: usize, scale: f32) -> Result<RenderedPage, String> {
    if !scale.is_finite() || scale <= 0.0 {
        return Err("preview scale must be finite and positive".into());
    }
    guard(|| {
        let mut renderer = PageRenderer::new(bytes.clone(), config.clone());
        let out = renderer.render(RenderRequest { page, scale, ..Default::default() });
        if let Some(e) = &out.error {
            return Err(e.clone());
        }
        Ok(out)
    })?
}

impl Document {
    /// Thai edition: the document as `edit` would leave it (a Format text change the pointer
    /// rests on), on a COS clone, to render as the change will draw it. Read-only, like
    /// [`Self::text_edit_preview`]: nothing changes in the document, its history or dirty state.
    pub fn edit_preview(&self, page: usize, edit: &crate::Edit) -> Result<TextEditPreview, String> {
        self.edit_preview_job(page, edit).ok_or("the document can't be read")?()
    }

    /// [`Self::edit_preview`] as work for another thread (Thai edition): on a long page making the
    /// change on the copy takes a quarter of a second, and done on the interface's thread for each
    /// choice the pointer rested on, the window stood still. `None` when the document can't be read.
    pub fn edit_preview_job(&self, page: usize, edit: &crate::Edit) -> Option<impl FnOnce() -> Result<TextEditPreview, String> + Send + use<>> {
        let editor = self.editor.as_ref()?;
        let mut cos = editor.cos.clone();
        let (edit, config) = (edit.clone(), self.config.clone());
        // The page's lines when held already (Thai edition), as an edit applied takes them.
        let held = crate::session::editing::held_lines(&edit, editor);
        Some(move || {
            guard(move || {
                let mut cx = crate::edit::EditCtx::new(None, 0);
                cx.held_lines = held;
                crate::edit::run_edit(&mut cos, &edit, &mut cx).map_err(|e| e.to_string())?;
                let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
                Ok(TextEditPreview { page, bytes, config })
            })?
        })
    }

    /// Background for retyping an added text item, without changing its saved content.
    pub fn added_text_preview(&self, page: usize, index: usize) -> Result<TextEditPreview, String> {
        guard(|| {
            if !self.added().iter().filter(|a| a.page == page).nth(index).is_some_and(|a| matches!(a.content, crate::AddedContent::Text(_))) {
                return Err("the selected added item is not text".into());
            }
            let editor = self.editor.as_ref().ok_or("the document can't be read")?;
            let mut cos = editor.cos.clone();
            pdfcraft_edit::delete_content(&mut cos, page, index).map_err(|e| e.to_string())?;
            let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
            Ok(TextEditPreview { page, bytes, config: self.config.clone() })
        })?
    }

    /// Measure a draft without changing bytes, dirty state, or undo history.
    pub fn text_edit_layout(
        &self,
        page: usize,
        block: usize,
        text: &str,
        style: &pdfcraft_edit::BlockStyle,
    ) -> Result<pdfcraft_edit::text::TextEditLayout, String> {
        self.text_edit_layout_job(page, block, text, style).ok_or("the document can't be read")?()
    }

    /// [`Self::text_edit_layout`] as work for another thread (Thai edition): a draft of a long
    /// page's paragraph takes a quarter of a second to lay out, and measured on the interface's
    /// thread after each letter typed and each change, the window stood still. `None` when the
    /// document can't be read.
    pub fn text_edit_layout_job(
        &self,
        page: usize,
        block: usize,
        text: &str,
        style: &pdfcraft_edit::BlockStyle,
    ) -> Option<impl FnOnce() -> Result<pdfcraft_edit::text::TextEditLayout, String> + Send + use<>> {
        let cos = self.editor.as_ref()?.cos.clone();
        let (text, style) = (text.to_owned(), style.clone());
        Some(move || guard(move || pdfcraft_edit::text::text_edit_layout(&cos, page, block, &text, &style).map_err(|e| e.to_string()))?)
    }

    /// Embedded source faces for a text editor, bounded and validated as sfnt programs.
    /// This is read-only; no source font is installed or exported.
    pub fn text_editor_fonts(&self, page: usize) -> Vec<pdfcraft_edit::text::TextEditorFont> {
        self.text_editor_fonts_shared(page).as_ref().clone()
    }

    /// [`Self::text_editor_fonts`] without copying them (Thai edition): read once while the
    /// document is unchanged, for what asks every frame.
    pub fn text_editor_fonts_shared(&self, page: usize) -> std::sync::Arc<Vec<pdfcraft_edit::text::TextEditorFont>> {
        self.editor.as_ref().and_then(|e| e.text_editor_fonts(page).ok()).unwrap_or_default()
    }

    /// Thai edition: whether the page's font `resource` can write `text`, as an edit picking it
    /// requires (`pdfcraft_edit::text::font_resource_encodes`).
    pub fn text_font_encodes(&self, page: usize, resource: &str, text: &str) -> bool {
        self.editor.as_ref().is_some_and(|e| pdfcraft_edit::text::font_resource_encodes(&e.cos, page, resource, text))
    }

    /// Preparing the background never changes working bytes, dirty state or undo history.
    pub fn text_edit_preview(&self, page: usize, block: usize) -> Result<TextEditPreview, String> {
        self.text_edit_preview_job(page, block).ok_or("the document can't be read")?()
    }

    /// [`Self::text_edit_preview`] as work for another thread (Thai edition): on a long page it
    /// takes a tenth of a second, which the window stood still for each time a paragraph opened.
    /// `None` when the document can't be read.
    pub fn text_edit_preview_job(&self, page: usize, block: usize) -> Option<impl FnOnce() -> Result<TextEditPreview, String> + Send + use<>> {
        let mut cos = self.editor.as_ref()?.cos.clone();
        let config = self.config.clone();
        Some(move || {
            guard(move || {
                pdfcraft_edit::clear_block(&mut cos, page, block).map_err(|e| e.to_string())?;
                let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
                Ok(TextEditPreview { page, bytes, config })
            })?
        })
    }

    /// The page beneath an added item while it is dragged: `index` counts the page's added
    /// items, as `Edit::DeleteContent` does. Read-only, like [`Self::text_edit_preview`].
    pub fn added_content_preview(&self, page: usize, index: usize) -> Result<TextEditPreview, String> {
        guard(|| {
            let editor = self.editor.as_ref().ok_or("the document can't be read")?;
            let mut cos = editor.cos.clone();
            pdfcraft_edit::delete_content(&mut cos, page, index).map_err(|e| e.to_string())?;
            let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
            Ok(TextEditPreview { page, bytes, config: self.config.clone() })
        })?
    }

    /// The page beneath picture `index` of `page` while it is moved (Thai edition): the page
    /// with that picture deleted, so its old place shows what it covered instead of a blank.
    /// Read-only, like [`Self::text_edit_preview`].
    pub fn page_image_preview(&self, page: usize, index: usize) -> Result<TextEditPreview, String> {
        guard(|| {
            let editor = self.editor.as_ref().ok_or("the document can't be read")?;
            let mut cos = editor.cos.clone();
            crate::edit::run_edit_page_image(&mut cos, page, index, &crate::ImageEdit::Delete).map_err(|e| e.to_string())?;
            let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
            Ok(TextEditPreview { page, bytes, config: self.config.clone() })
        })?
    }

    /// The document without its marks of `kind`, on every page: what Update replaces them on, so
    /// its preview doesn't draw the new marks over the old ones (or tint the old background).
    /// Made once for all the pages a dialog steps through, as cloning and writing the document
    /// costs about a save. `None` when the document has none, and the thumbnails already are
    /// those pages. Read-only, like [`Self::text_edit_preview`].
    pub fn without_marks(&self, kind: crate::MarkKind) -> Result<Option<UnmarkedPages>, String> {
        if !self.marks().contains(&kind) {
            return Ok(None);
        }
        guard(|| {
            let editor = self.editor.as_ref().ok_or("the document can't be read")?;
            let mut cos = editor.cos.clone();
            let n = pdfcraft_model::pages(&cos).len();
            if pdfcraft_edit::remove_marks(&mut cos, &(0..n).collect::<Vec<_>>(), kind).map_err(|e| e.to_string())? == 0 {
                return Ok(None);
            }
            let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
            Ok(Some(UnmarkedPages {
                bytes,
                config: self.config.clone(),
                parsed: None,
                #[cfg(test)]
                builds: 0,
            }))
        })?
    }

    /// An added item alone, on a transparent page: what follows the pointer while it is dragged,
    /// so the page under its first place doesn't come along. Read-only, like
    /// [`Self::added_content_preview`].
    pub fn added_content_alone(&self, page: usize, index: usize) -> Result<TextEditPreview, String> {
        guard(|| {
            let editor = self.editor.as_ref().ok_or("the document can't be read")?;
            let mut cos = editor.cos.clone();
            pdfcraft_edit::isolate_content(&mut cos, page, index).map_err(|e| e.to_string())?;
            let bytes = Arc::new(pdfcraft_cos::write_incremental(&cos, &pdfcraft_cos::SaveOptions::default()).map_err(|e| e.to_string())?);
            Ok(TextEditPreview { page, bytes, config: RenderConfig { transparent: true, ..self.config.clone() } })
        })?
    }
}
