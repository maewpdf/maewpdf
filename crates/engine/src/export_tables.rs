//! Export a PDF ▸ Excel (MaewPDF): the tables of the chosen pages, a sheet each.

/// The tables of a document as an Excel workbook ([`crate::Document::export_tables`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TablesExport {
    /// The `.xlsx` file.
    pub bytes: Vec<u8>,
    /// How many tables it holds, one a sheet.
    pub sheets: usize,
    /// Cells whose text was cut to the most Excel allows in one.
    pub cut_cells: usize,
    /// Pages (0-based) read only in part ([`crate::compare::OfficeExport::truncated_pages`]).
    pub truncated_pages: Vec<usize>,
}

/// Why there is no workbook to write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTables {
    /// The pages have text, none of it in a table.
    NoTable,
    /// The pages have no text at all: scans, or empty.
    NoText,
}

impl std::fmt::Display for NoTables {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoTables::NoTable => "no tables were found on these pages",
            NoTables::NoText => "these pages have no text to read; recognize text (OCR) first if they are scans",
        })
    }
}

impl std::error::Error for NoTables {}

impl crate::Document {
    /// The tables on `pages` (0-based) as an Excel workbook; `page_word` names its sheets
    /// ("Page 3"). A file with nothing in it is never made: the error says why.
    pub fn export_tables(&self, pages: &[usize], page_word: &str) -> Result<TablesExport, NoTables> {
        let mut chosen: Vec<usize> = pages.iter().copied().filter(|p| *p < self.info.pages.len()).collect();
        chosen.sort_unstable();
        chosen.dedup();
        let (read, truncated_pages) = self.export_chosen_pages(&chosen);
        let numbers: Vec<usize> = chosen.iter().map(|p| p.saturating_add(1)).collect();
        let title = self.info.title.clone().unwrap_or_else(|| self.name.trim_end_matches(".pdf").to_string());
        match pdfcraft_export::xlsx(&read, &numbers, &title, page_word) {
            Some(book) => Ok(TablesExport { bytes: book.bytes, sheets: book.sheets, cut_cells: book.cut_cells, truncated_pages }),
            None if read.iter().all(|p| p.blocks.is_empty()) => Err(NoTables::NoText),
            None => Err(NoTables::NoTable),
        }
    }
}
