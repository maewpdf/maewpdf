//! Excel workbook (.xlsx, Office Open XML SpreadsheetML; MaewPDF): a sheet per table the pages
//! hold. A table that runs on over the next page stays one sheet. Amounts are numbers Excel can
//! add up, shown as the page shows them; codes (identity cards, telephone numbers, anything with
//! a leading zero) stay text, so no digit is lost.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::Zip;
use super::aligned::aligned_tables;
use super::as_docx::hex;
use super::as_html::esc;
use super::bands::{bands, page_number};
use super::layout::{Cell, HAlign, Page, Table, family_name};
use super::ruled::{ruled_tables, shade};

pub(crate) mod number;
use number::{Value, read};

/// Excel's own limits: a file past one of them does not open.
const MAX_ROWS: usize = 1_048_576;
const MAX_COLS: usize = 16_384;
const MAX_CELL_CHARS: usize = 32_767;
const MAX_FONTS: usize = 500;
const MAX_FORMATS: usize = 200;
const MAX_STYLES: usize = 60_000;
/// Custom number formats start here; lower ids are Excel's own.
const FIRST_FORMAT: usize = 164;
/// The number format of a text cell (`@`), which keeps a code text when it is typed over.
const TEXT_FORMAT: usize = 49;

/// How far (points) a column's edge may move from one page to the next in one table.
const SAME_COLUMN: f64 = 3.0;
/// The same without a grid, where a column is as wide as what each page has in it.
const SAME_LOOSE_COLUMN: f64 = 14.0;

/// The width of one character of the workbook's default font, in points: the unit of a column's width.
const CHAR_PT: f64 = 5.25;

/// A workbook made by [`xlsx`].
#[derive(Clone, Debug, PartialEq)]
pub struct Workbook {
    pub bytes: Vec<u8>,
    /// How many tables it holds, one a sheet.
    pub sheets: usize,
    /// Cells whose text was cut to the 32,767 characters Excel allows in one.
    pub cut_cells: usize,
}

/// The tables of `pages` as a workbook, or `None` when they hold none. `numbers` are the pages'
/// numbers in the document (from 1), and `page_word` the word before them in a sheet's name.
pub fn xlsx(pages: &[Page], numbers: &[usize], title: &str, page_word: &str) -> Option<Workbook> {
    let sheets = sheets(pages, numbers);
    if sheets.is_empty() {
        return None;
    }
    let mut styles = Styles::new();
    let mut cut_cells = 0;
    let parts: Vec<String> = sheets.iter().map(|s| sheet_xml(s, &mut styles, &mut cut_cells)).collect();
    let bytes = package(&parts, &sheet_names(&sheets, page_word), &styles.xml(), title);
    Some(Workbook { bytes, sheets: sheets.len(), cut_cells })
}

/// One sheet: a table, with what it holds on the pages it runs on over.
struct Sheet {
    /// The number of the page it starts on.
    page: usize,
    /// Whether that page is wider than high.
    landscape: bool,
    cols: Vec<f64>,
    right: f64,
    rows: Vec<Row>,
}

struct Row {
    cells: Vec<Cell>,
    /// The height the page draws, for a ruled table.
    height: Option<f64>,
    border: Option<Border>,
}

/// The rules round a row's cells.
#[derive(Clone, Copy)]
struct Border {
    color: [f64; 3],
    width: f64,
    /// Which of the row's outer edges are ruled: top, left, bottom, right.
    outer: [bool; 4],
}

fn sheets(pages: &[Page], numbers: &[usize]) -> Vec<Sheet> {
    // Text at the same place on every page is its running header or footer. It stays in a table
    // it sits in (a column heading repeats just so), except the page number.
    let running = bands(pages);
    let mut out: Vec<Sheet> = Vec::new();
    // The page number of the last page, when nothing followed its last table.
    let mut open: Option<usize> = None;
    for (i, page) in pages.iter().enumerate() {
        let number = numbers.get(i).copied().unwrap_or(i + 1);
        let in_band = |b: usize| running.skip.get(i).and_then(|s| s.get(b)).copied().unwrap_or(false);
        let skip: Vec<bool> = page
            .blocks
            .iter()
            .enumerate()
            .map(|(b, block)| in_band(b) && page_number(&block.text) && block.text.chars().any(char::is_alphabetic))
            .collect();
        // Those the page draws a grid for, then those its white space keeps apart.
        let (mut tables, mut taken) = ruled_tables(&page.blocks, &page.shapes, &skip);
        tables.iter_mut().for_each(|t| shade(t, &page.shapes));
        taken.iter_mut().zip(&skip).for_each(|(t, s)| *t |= *s);
        for (table, blocks) in aligned_tables(page, &taken) {
            blocks.iter().for_each(|b| taken.get_mut(*b).into_iter().for_each(|t| *t = true));
            tables.push(table);
        }
        tables.retain(|t| t.rows.iter().flatten().any(|c| !c.text.trim().is_empty()));
        tables.sort_by(|a, b| b.rect[3].total_cmp(&a.rect[3]).then(a.rect[0].total_cmp(&b.rect[0])));
        // Text outside the tables, by its middle: it ends a table that would run on.
        let loose: Vec<f64> = page
            .blocks
            .iter()
            .enumerate()
            .filter(|(b, block)| !taken.get(*b).copied().unwrap_or(false) && !in_band(*b) && !block.text.trim().is_empty())
            .map(|(_, block)| (block.rect[1] + block.rect[3]) / 2.0)
            .collect();
        let first_is_first = tables.first().is_some_and(|t| loose.iter().all(|y| *y < t.rect[3]));
        let last_is_last = tables.last().is_some_and(|t| loose.iter().all(|y| *y > t.rect[1]));
        for (k, table) in tables.into_iter().enumerate() {
            let runs_on = k == 0 && first_is_first && open.is_some_and(|p| p.checked_add(1) == Some(number));
            match out.last_mut().filter(|s| runs_on && continues(s, &table)) {
                Some(sheet) => {
                    // The heading a table repeats on every page is there once.
                    let heading = |r: &[Cell]| r.iter().map(|c| c.text.trim().to_string()).collect::<Vec<_>>();
                    let repeated = sheet.rows.first().zip(table.rows.first()).is_some_and(|(a, b)| heading(&a.cells) == heading(b));
                    sheet.rows.extend(rows(table).into_iter().skip(usize::from(repeated)));
                }
                None => out.push(Sheet {
                    page: number,
                    landscape: page.width > page.height,
                    cols: table.cols.clone(),
                    right: table.rect[2],
                    rows: rows(table),
                }),
            }
        }
        open = last_is_last.then_some(number);
    }
    out
}

/// Whether `t`, at the top of a page, goes on with the sheet of the page before.
fn continues(s: &Sheet, t: &Table) -> bool {
    let near = if t.borders.is_some() { SAME_COLUMN } else { SAME_LOOSE_COLUMN };
    s.cols.len() == t.cols.len()
        && s.cols.iter().zip(&t.cols).all(|(a, b)| (a - b).abs() <= near)
        && s.rows.last().is_some_and(|r| r.border.is_some() == (t.borders.is_some() || t.ruled.is_some()))
        && s.rows.len().saturating_add(t.rows.len()) <= MAX_ROWS
}

fn rows(t: Table) -> Vec<Row> {
    let last = t.rows.len().saturating_sub(1);
    let look = t.borders.map(|b| (b.color, b.width)).or(t.ruled.map(|_| ([0.0; 3], 0.5)));
    let [top, left, bottom, right] = t.ruled.unwrap_or([true; 4]);
    t.rows
        .into_iter()
        .take(MAX_ROWS)
        .enumerate()
        .map(|(i, cells)| Row {
            cells,
            height: t.row_heights.get(i).copied().filter(|h| h.is_finite() && *h > 0.0),
            // Between two rows a ruled table is always ruled.
            border: look.map(|(color, width)| Border { color, width, outer: [top || i > 0, left, bottom || i < last, right] }),
        })
        .collect()
}

/// "Page 3", and "Page 3 (2)" for the second table that starts there: no two alike, and nothing
/// Excel refuses in a name.
fn sheet_names(sheets: &[Sheet], page_word: &str) -> Vec<String> {
    let word: String = page_word.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || !c.is_ascii()).take(10).collect();
    let word = if word.trim().is_empty() { "Page" } else { word.trim() };
    let mut on_page: HashMap<usize, usize> = HashMap::new();
    sheets
        .iter()
        .map(|s| {
            let n = on_page.entry(s.page).or_default();
            *n += 1;
            if *n == 1 { format!("{word} {}", s.page) } else { format!("{word} {} ({n})", s.page) }
        })
        .collect()
}

/// A column's letters: 0 is A, 26 is AA.
fn column(mut i: usize) -> String {
    let mut letters = Vec::new();
    loop {
        // The remainder is under 26, so it fits.
        letters.push(char::from(b'A' + (i % 26) as u8));
        match (i / 26).checked_sub(1) {
            Some(next) => i = next,
            None => break,
        }
    }
    letters.iter().rev().collect()
}

/// How wide `text` is at `size` points, about: Thai vowels and tone marks above and below a
/// letter take no room of their own.
fn text_width(text: &str, size: f64) -> f64 {
    let marks = |c: &char| matches!(c, '\u{0E31}' | '\u{0E34}'..='\u{0E3A}' | '\u{0E47}'..='\u{0E4E}' | '\u{0300}'..='\u{036F}');
    text.chars().filter(|c| !marks(c)).count() as f64 * size * 0.52
}

fn sheet_xml(sheet: &Sheet, styles: &mut Styles, cut_cells: &mut usize) -> String {
    let cols = sheet.cols.len().clamp(1, MAX_COLS);
    let mut edges = sheet.cols.clone();
    edges.push(sheet.right);
    let mut widths: Vec<f64> = edges.windows(2).take(cols).map(|w| (w[1] - w[0]).max(0.0)).collect();
    widths.resize(cols, 40.0);

    // Every cell with its first column and span, inside the grid.
    let placed = |row: &Row| -> Vec<(usize, usize, Cell)> {
        let mut at = 0usize;
        let mut out = Vec::with_capacity(cols);
        for cell in &row.cells {
            if at >= cols {
                break;
            }
            let span = cell.span.clamp(1, cols - at);
            out.push((at, span, cell.clone()));
            at += span;
        }
        out
    };
    // A column with a code in it ("0012", a 13-digit number) is a column of codes: its other whole
    // numbers stay text too, or they would sit and sort apart from it.
    let mut codes = vec![false; cols];
    // An amount that fills its cell touches both sides, and reads as set to the left: it is set
    // as the column's other amounts are.
    let mut right = vec![false; cols];
    for row in &sheet.rows {
        for (at, span, cell) in placed(row) {
            match read(&cell.text) {
                Value::Code => codes.get_mut(at).filter(|_| span == 1).into_iter().for_each(|c| *c = true),
                // A number that doesn't fit its column shows as ####.
                Value::Number(_) if span == 1 => {
                    if let Some(r) = right.get_mut(at) {
                        *r |= cell.align == Some(HAlign::Right);
                    }
                    if let Some(w) = widths.get_mut(at) {
                        *w = w.max(text_width(cell.text.trim(), sane_size(cell.size)) * 1.1 + 8.0);
                    }
                }
                _ => {}
            }
        }
    }

    let mut data = String::new();
    let mut merges = Vec::new();
    for (r, row) in sheet.rows.iter().enumerate() {
        let n = r + 1;
        let mut height = row.height.unwrap_or(0.0);
        let mut xml = String::new();
        for (at, span, mut cell) in placed(row) {
            let value = match read(&cell.text) {
                Value::Number(v) if v.whole && codes.get(at).copied().unwrap_or(false) => Value::Code,
                v => v,
            };
            if matches!(value, Value::Number(_)) && cell.align == Some(HAlign::Left) && right.get(at).copied().unwrap_or(false) {
                cell.align = Some(HAlign::Right);
            }
            let format = match &value {
                Value::Number(v) => styles.format(&v.format),
                _ if cell.text.is_empty() => 0,
                _ => TEXT_FORMAT,
            };
            let width: f64 = widths.iter().skip(at).take(span).sum();
            let size = sane_size(cell.size);
            let lines: f64 = cell.text.split('\n').map(|l| (text_width(l, size) / (width - 4.0).max(size)).ceil().max(1.0)).sum();
            height = height.max(lines * size * 1.35);
            let style = |styles: &mut Styles, c: usize| {
                let edge = |b: Border| [b.outer[0], c > 0 || b.outer[1], b.outer[2], c + 1 < cols || b.outer[3]];
                styles.cell(&cell, format, row.border.map(|b| (b, edge(b))))
            };
            let id = style(styles, at);
            let name = format!("{}{n}", column(at));
            match &value {
                Value::Number(v) => xml.push_str(&format!("<c r=\"{name}\" s=\"{id}\"><v>{}</v></c>", v.value)),
                _ if cell.text.trim().is_empty() => xml.push_str(&format!("<c r=\"{name}\" s=\"{id}\"/>")),
                _ => {
                    let (text, cut) = cell_text(&cell.text);
                    *cut_cells += usize::from(cut);
                    xml.push_str(&format!("<c r=\"{name}\" s=\"{id}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{text}</t></is></c>"));
                }
            }
            // The cells a merged one covers carry its border.
            for c in at + 1..at + span {
                let id = style(styles, c);
                xml.push_str(&format!("<c r=\"{}{n}\" s=\"{id}\"/>", column(c)));
            }
            if span > 1 {
                merges.push(format!("<mergeCell ref=\"{name}:{}{n}\"/>", column(at + span - 1)));
            }
        }
        // Only a ruled table's rows have a height of their own; Excel fits the others to their text.
        let ht = row.height.map(|_| format!(" ht=\"{:.2}\" customHeight=\"1\"", height.clamp(1.0, 409.0))).unwrap_or_default();
        data.push_str(&format!("<row r=\"{n}\"{ht}>{xml}</row>"));
    }

    let mut grid = String::new();
    for (i, w) in widths.iter().enumerate() {
        let i = i + 1;
        let chars = (w / CHAR_PT * 1.05 + 0.75).clamp(1.5, 255.0);
        grid.push_str(&format!("<col min=\"{i}\" max=\"{i}\" width=\"{chars:.2}\" customWidth=\"1\"/>"));
    }
    let merged = if merges.is_empty() { String::new() } else { format!("<mergeCells count=\"{}\">{}</mergeCells>", merges.len(), merges.concat()) };
    // It prints as wide as the paper at most, as on its page: a column over would print apart.
    let turned = if sheet.landscape { "landscape" } else { "portrait" };
    // A code kept as text is meant so: no green corner on every one of them.
    let area = format!("A1:{}{}", column(cols - 1), sheet.rows.len().max(1));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr><sheetFormatPr defaultRowHeight=\"15\"/><cols>{grid}</cols><sheetData>{data}</sheetData>{merged}\
<pageMargins left=\"0.5\" right=\"0.5\" top=\"0.5\" bottom=\"0.5\" header=\"0.3\" footer=\"0.3\"/><pageSetup orientation=\"{turned}\" fitToWidth=\"1\" fitToHeight=\"0\"/>\
<ignoredErrors><ignoredError sqref=\"{area}\" numberStoredAsText=\"1\"/></ignoredErrors></worksheet>"
    )
}

/// A cell's text as XML, and whether it had to be cut to what Excel allows.
fn cell_text(text: &str) -> (String, bool) {
    let mut units = 0usize;
    let mut end = text.len();
    for (i, c) in text.char_indices() {
        units += c.len_utf16();
        if units > MAX_CELL_CHARS {
            end = i;
            break;
        }
    }
    let kept = text.get(..end).unwrap_or(text);
    // Excel reads `_x0041_` in a cell as the character it numbers: its underscore is written so itself.
    (esc(kept).replace("_x", "_x005F_x"), end < text.len())
}

/// A font size Excel takes, to the half point.
fn sane_size(size: f64) -> f64 {
    if size.is_finite() { (size * 2.0).round().clamp(2.0, 818.0) / 2.0 } else { 11.0 }
}

/// Things a cell's style names by their place in a list, each kept once.
struct Pool {
    items: Vec<String>,
    index: HashMap<String, usize>,
    max: usize,
}

impl Pool {
    fn new(first: &[&str], max: usize) -> Self {
        Self {
            items: first.iter().map(|s| (*s).to_string()).collect(),
            index: first.iter().enumerate().map(|(i, s)| ((*s).to_string(), i)).collect(),
            max,
        }
    }

    /// `item`'s place; the first item's when the list is full.
    fn id(&mut self, item: String) -> usize {
        let next = self.items.len();
        match self.index.entry(item) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(_) if next >= self.max => 0,
            Entry::Vacant(e) => {
                self.items.push(e.key().clone());
                *e.insert(next)
            }
        }
    }
}

struct Styles {
    formats: Pool,
    fonts: Pool,
    fills: Pool,
    borders: Pool,
    cells: Pool,
}

impl Styles {
    fn new() -> Self {
        Self {
            formats: Pool::new(&["0"], MAX_FORMATS),
            fonts: Pool::new(&["<font><sz val=\"11\"/><name val=\"Calibri\"/></font>"], MAX_FONTS),
            // Excel keeps the first two for itself.
            fills: Pool::new(
                &["<fill><patternFill patternType=\"none\"/></fill>", "<fill><patternFill patternType=\"gray125\"/></fill>"],
                MAX_STYLES,
            ),
            borders: Pool::new(&["<border><left/><right/><top/><bottom/><diagonal/></border>"], MAX_STYLES),
            cells: Pool::new(&["<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>"], MAX_STYLES),
        }
    }

    fn format(&mut self, code: &str) -> usize {
        FIRST_FORMAT + self.formats.id(code.to_string())
    }

    /// The style of `cell`, its number format, and its rules: top, left, bottom, right.
    fn cell(&mut self, cell: &Cell, format: usize, border: Option<(Border, [bool; 4])>) -> usize {
        let argb = |c: [f64; 3]| format!("FF{}", hex(c).unwrap_or_else(|| "000000".into()));
        // White text whose dark box was not found would not show on the sheet.
        let unseen = cell.fill.is_none() && cell.color.iter().all(|v| *v > 0.9);
        let color = if unseen { [0.0; 3] } else { cell.color };
        let family: String = family_name(&cell.font).chars().take(31).collect();
        let font = self.fonts.id(format!(
            "<font>{}{}<sz val=\"{}\"/>{}<name val=\"{}\"/></font>",
            if cell.bold { "<b/>" } else { "" },
            if cell.italic { "<i/>" } else { "" },
            sane_size(cell.size),
            hex(color).map(|h| format!("<color rgb=\"FF{h}\"/>")).unwrap_or_default(),
            if family.is_empty() { "Calibri".to_string() } else { esc(&family) }
        ));
        let fill = cell.fill.map_or(0, |c| {
            self.fills
                .id(format!("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"{}\"/><bgColor indexed=\"64\"/></patternFill></fill>", argb(c)))
        });
        let ruled = border.map_or(0, |(b, [top, left, bottom, right])| {
            let kind = if b.width >= 1.5 { "medium" } else { "thin" };
            let edge = |name: &str, on: bool| {
                if on { format!("<{name} style=\"{kind}\"><color rgb=\"{}\"/></{name}>", argb(b.color)) } else { format!("<{name}/>") }
            };
            self.borders.id(format!(
                "<border>{}{}{}{}<diagonal/></border>",
                edge("left", left),
                edge("right", right),
                edge("top", top),
                edge("bottom", bottom)
            ))
        });
        let across = match cell.align {
            Some(HAlign::Left) => " horizontal=\"left\"",
            Some(HAlign::Center) => " horizontal=\"center\"",
            Some(HAlign::Right) => " horizontal=\"right\"",
            None => "",
        };
        // A number is one line; text wraps in its column as on the page.
        let wrap = if format < FIRST_FORMAT { " wrapText=\"1\"" } else { "" };
        let down = if border.is_some() { "center" } else { "top" };
        self.cells.id(format!(
            "<xf numFmtId=\"{format}\" fontId=\"{font}\" fillId=\"{fill}\" borderId=\"{ruled}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" \
applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\"><alignment{across} vertical=\"{down}\"{wrap}/></xf>"
        ))
    }

    fn xml(&self) -> String {
        let list = |name: &str, p: &Pool| format!("<{name} count=\"{}\">{}</{name}>", p.items.len(), p.items.concat());
        let formats: String = self
            .formats
            .items
            .iter()
            .enumerate()
            .map(|(i, f)| format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", FIRST_FORMAT + i, esc(f)))
            .collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<numFmts count=\"{}\">{formats}</numFmts>{}{}{}\
<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>{}\
<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>",
            self.formats.items.len(),
            list("fonts", &self.fonts),
            list("fills", &self.fills),
            list("borders", &self.borders),
            list("cellXfs", &self.cells),
        )
    }
}

/// The `.xlsx` file of the sheets' XML, their names and the styles.
fn package(sheets: &[String], names: &[String], styles: &str, title: &str) -> Vec<u8> {
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let mut types = format!(
        "{HEAD}<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
<Override PartName=\"/xl/workbook.xml\" ContentType=\"{TYPE}.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"{TYPE}.styles+xml\"/>"
    );
    let mut list = String::new();
    let mut rels = format!(
        "{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rIdStyles\" Type=\"{OFFICE}/styles\" Target=\"styles.xml\"/>"
    );
    for (i, name) in (1..=sheets.len()).zip(names) {
        types.push_str(&format!("<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"{TYPE}.worksheet+xml\"/>"));
        list.push_str(&format!("<sheet name=\"{}\" sheetId=\"{i}\" r:id=\"rId{i}\"/>", esc(name)));
        rels.push_str(&format!("<Relationship Id=\"rId{i}\" Type=\"{OFFICE}/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"));
    }
    types.push_str("</Types>");
    rels.push_str("</Relationships>");
    let workbook = format!(
        "{HEAD}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"{OFFICE}\"><sheets>{list}</sheets></workbook>"
    );
    let root = format!(
        "{HEAD}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/officeDocument\" Target=\"xl/workbook.xml\"/>\
<Relationship Id=\"rId2\" Type=\"{PACKAGE}/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>"
    );
    let core = format!(
        "{HEAD}<cp:coreProperties xmlns:cp=\"{PACKAGE}/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        esc(title)
    );
    let mut z = Zip::default();
    z.add("[Content_Types].xml", types.as_bytes(), true);
    z.add("_rels/.rels", root.as_bytes(), true);
    z.add("docProps/core.xml", core.as_bytes(), true);
    z.add("xl/workbook.xml", workbook.as_bytes(), true);
    z.add("xl/_rels/workbook.xml.rels", rels.as_bytes(), true);
    z.add("xl/styles.xml", styles.as_bytes(), true);
    for (i, sheet) in (1..).zip(sheets) {
        z.add(&format!("xl/worksheets/sheet{i}.xml"), sheet.as_bytes(), true);
    }
    z.finish()
}

#[cfg(test)]
mod tests;
