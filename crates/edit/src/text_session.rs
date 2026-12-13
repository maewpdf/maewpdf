//! A text editing session for one paragraph (#2512). Opening it reads the page once; each draft
//! is laid out from that reading, on a copy of the document as it was opened, so no draft sees
//! another one's output; the commit writes into the document it was opened on, and refuses if
//! that document has changed since.

use super::{
    BlockStyle, Document, EditError, LineEdit, MAX_TYPE3_GLYPHS, TextBlock, TextEditLayout, TextLine, group_blocks, layout_draft, rejoined_wraps,
    rewrite_block_from, text_lines,
};

/// One paragraph being edited: the document as it was opened, and the page's lines then.
pub struct TextSession {
    base: Document,
    base_state: pdfcraft_cos::ReadState,
    page: usize,
    block: usize,
    lines: Vec<TextLine>,
    source: TextBlock,
}

impl TextSession {
    /// Opens paragraph `block` on `page` (both 0-based) of `doc`.
    pub fn open(doc: &Document, page: usize, block: usize) -> Result<Self, EditError> {
        Self::open_with_lines(doc, page, block, text_lines(doc, page)?)
    }

    /// [`Self::open`] with the page's lines as just read from `doc` ([`text_lines`]), for a caller
    /// that has read them already (Thai edition): read again, a long page spent a sixth of a
    /// second of each edit on them.
    pub fn open_with_lines(doc: &Document, page: usize, block: usize, lines: Vec<TextLine>) -> Result<Self, EditError> {
        let source = group_blocks(&lines)
            .get(block)
            .cloned()
            .ok_or_else(|| EditError::Invalid(format!("page {} has no paragraph {}", page + 1, block + 1)))?;
        Ok(Self { base: doc.clone(), base_state: doc.read_state(), page, block, lines, source })
    }

    /// The paragraph as it was when the session opened.
    pub fn source(&self) -> &TextBlock {
        &self.source
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn block(&self) -> usize {
        self.block
    }

    /// Whether `doc` is still the document the session was opened on (nothing applied since).
    pub fn is_current(&self, doc: &Document) -> bool {
        self.base_state.matches(doc)
    }

    /// Lays a draft out without writing it: the rewrite Apply runs, on a copy of the opened document.
    pub fn layout(&self, text: &str, style: &BlockStyle) -> Result<TextEditLayout, EditError> {
        let style = crate::text::boxed_style(&self.source, &self.lines, style);
        layout_draft(&self.base, self.page, &self.lines, &self.source, self.block, text, &style)
    }

    /// Writes the draft into `doc`, which must still be the document the session was opened on.
    pub fn commit(&self, doc: &mut Document, text: Option<&str>, style: &BlockStyle) -> Result<LineEdit, EditError> {
        self.commit_with_limit(doc, text, style, MAX_TYPE3_GLYPHS)
    }

    pub(crate) fn commit_with_limit(
        &self,
        doc: &mut Document,
        text: Option<&str>,
        style: &BlockStyle,
        max_glyphs: usize,
    ) -> Result<LineEdit, EditError> {
        if !self.is_current(doc) {
            return Err(EditError::Invalid("the paragraph changed while it was being edited".into()));
        }
        // Thai edition: written again from its own editor text (a colour, a font), the rows this
        // app wrapped are rejoined and wrapped again, so they stay wraps: sent a row on each line,
        // they came back as line breaks typed in, and the box widened never rejoined them. The
        // parts styled move with their text.
        let rejoined = text.filter(|t| *t == self.source.editor_text).and_then(|_| rejoined_wraps(&self.source, &self.lines));
        let moved;
        let (text, style) = match &rejoined {
            Some((joined, map)) => {
                let at = |byte: usize| map.get(byte).copied().unwrap_or(joined.len());
                let mut s = style.clone();
                for r in &mut s.ranges {
                    r.range = at(r.range.start)..at(r.range.end);
                }
                moved = s;
                (Some(joined.as_str()), &moved)
            }
            None => (text, style),
        };
        // Thai edition: the box the paragraph keeps, and the width its text wraps at.
        let style = crate::text::boxed_style(&self.source, &self.lines, style);
        rewrite_block_from(doc, self.page, self.lines.clone(), self.block, text, &style, max_glyphs)
    }
}
