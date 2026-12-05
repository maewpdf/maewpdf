//! Prepare a form ▸ Text field table: one undoable edit adding a [`FieldTable`]'s cells as text
//! fields. The table is laid out and named in `pdfcraft_forms::table`; this maps its cells from
//! view space onto the page and refuses, before anything is added, what `add_field` would refuse.

pub use pdfcraft_forms::table::*;

use pdfcraft_forms::MIN_FIELD_SIDE;
use pdfcraft_render::PageInfo;

use crate::{Edit, FormField, NewField};

/// The edit's name in the history ("Undo Add text field table"), one of [`crate::BATCH_LABELS`].
pub const LABEL: &str = "Add text field table";

/// The history entry for a grid of copies of one field (Copy into Grid).
pub const COPY_LABEL: &str = "Copy field into grid";

/// Whether widget `widget` of `field` can be copied into a grid: the test the copy itself makes
/// ([`pdfcraft_forms::copyable_widget`]), so a menu and the copy agree.
pub fn copyable(field: &FormField, widget: usize) -> bool {
    pdfcraft_forms::copyable_widget(field, widget).is_ok()
}

/// A grid of copies of widget `widget` of the field `source`, laid out and named as [`edit`] lays
/// out a table of new text fields, as one undoable edit. Each copy has the source's kind, look,
/// format and scripts, and no value (as Prepare a form's own copy and paste). Refused when the
/// source can't be copied, and for whatever [`edit`] refuses.
pub fn copy_edit(table: &FieldTable, page: usize, info: &PageInfo, form: &[FormField], source: &str, widget: usize) -> Result<Edit, TableError> {
    if !form.iter().find(|f| f.name == source).is_some_and(|f| copyable(f, widget)) {
        return Err(TableError::Uncopyable(source.to_owned()));
    }
    let Edit::Batch { edits, .. } = edit(table, page, info, form)? else { return Err(TableError::Uncopyable(source.to_owned())) };
    let edits = edits
        .into_iter()
        .filter_map(|e| match e {
            Edit::AddField { page, rect, name: Some(name), .. } => Some(Edit::CopyField { source: source.to_owned(), widget, page, rect, name }),
            _ => None,
        })
        .collect();
    Ok(Edit::Batch { label: COPY_LABEL.to_owned(), edits })
}

/// The edit adding `table`'s cells to `page` (0-based, shown as `info`) of a document whose
/// fields are `form`. Refused, with nothing added, when a cell would be too small on the page or
/// its name can't be used.
pub fn edit(table: &FieldTable, page: usize, info: &PageInfo, form: &[FormField]) -> Result<Edit, TableError> {
    let cells = table.cells_for(form.iter().map(|f| f.name.as_str()))?;
    // A page turned a quarter runs down the screen along user space's x.
    let sideways = matches!(info.rotation, 90 | 270);
    let mut edits = Vec::with_capacity(cells.len());
    for cell in cells {
        let [x0, y0, x1, y1] = cell.rect;
        let rect = info.view_rect_to_user([x0 as f32, y0 as f32, x1 as f32, y1 as f32]).map(f64::from);
        // A corner past `f32`'s range comes back infinite.
        if !rect.iter().all(|v| v.is_finite()) {
            return Err(TableError::Numbers);
        }
        // `add_field`'s own test, after the page's scale (`/UserUnit`) and rounding to `f32`.
        let (across, down) = if sideways { (rect[3] - rect[1], rect[2] - rect[0]) } else { (rect[2] - rect[0], rect[3] - rect[1]) };
        if down < MIN_FIELD_SIDE {
            return Err(TableError::RowsTooShort);
        }
        if across < MIN_FIELD_SIDE {
            return Err(TableError::ColumnTooNarrow);
        }
        edits.push(Edit::AddField { page, rect, kind: NewField::Text { multiline: false }, name: Some(cell.name) });
    }
    Ok(Edit::Batch { label: LABEL.to_owned(), edits })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    fn page(width: f32, height: f32, crop: [f32; 4], rotation: u16) -> PageInfo {
        PageInfo { width, height, label: "1".into(), crop, rotation }
    }

    fn grid(rect: [f64; 4], rows: usize, patterns: &[&str]) -> FieldTable {
        let mut t = FieldTable::new(rect, "unused");
        t.rows = rows;
        t.columns = patterns.iter().map(|p| TableColumn { pattern: (*p).to_owned(), width: 1.0 }).collect();
        t
    }

    /// Copy into Grid (upstream #6012): every cell is a copy of the source, with its kind, flags
    /// and look but none of its value, named as the table names it; one undo takes them all back.
    #[test]
    fn a_grid_of_field_copies_is_one_undoable_edit() {
        let mut s = Session::new();
        let bytes = s.create_blank(300.0, 400.0, 1).unwrap();
        let id = s.open("copies.pdf", None, bytes, None).unwrap();
        s.apply(
            id,
            Edit::AddField { page: 0, rect: [30.0, 330.0, 130.0, 350.0], kind: NewField::Text { multiline: true }, name: Some("source".into()) },
        )
        .unwrap();
        s.apply(id, Edit::SetFieldValue { name: "source".into(), value: pdfcraft_forms::FieldValue::Text("kept".into()) }).unwrap();
        let table = grid([30.0, 100.0, 230.0, 180.0], 2, &["a_N", "b_N"]);
        let doc = s.get(id).unwrap();
        let edit = copy_edit(&table, 0, &doc.info.pages[0], &doc.form, "source", 0).unwrap();
        s.apply(id, edit).unwrap();
        let form = &s.get(id).unwrap().form;
        assert_eq!(form.len(), 5);
        for name in ["a_1", "b_1", "a_2", "b_2"] {
            let f = form.iter().find(|f| f.name == name).unwrap();
            assert!(f.has(pdfcraft_forms::flags::MULTILINE), "{name} is multi-line like its source");
            assert!(f.value.is_empty(), "{name} starts empty, as a pasted copy does");
        }
        assert_eq!(s.undo(id).unwrap().to_string(), COPY_LABEL);
        assert_eq!(s.get(id).unwrap().form.len(), 1);
    }

    /// A field a copy can't be made of, or one that doesn't exist, is refused before anything is
    /// added.
    #[test]
    fn a_grid_of_an_uncopyable_field_is_refused() {
        let mut s = Session::new();
        let bytes = s.create_blank(300.0, 400.0, 1).unwrap();
        let id = s.open("copies.pdf", None, bytes, None).unwrap();
        s.apply(
            id,
            Edit::AddField {
                page: 0,
                rect: [30.0, 330.0, 50.0, 350.0],
                kind: NewField::Radio { group: Some("g".into()), export: "a".into() },
                name: None,
            },
        )
        .unwrap();
        let table = grid([30.0, 100.0, 230.0, 180.0], 2, &["a_N"]);
        let doc = s.get(id).unwrap();
        for source in ["g", "nope"] {
            assert_eq!(copy_edit(&table, 0, &doc.info.pages[0], &doc.form, source, 0), Err(TableError::Uncopyable(source.into())));
        }
    }

    #[test]
    fn a_table_is_added_and_undone_as_one_step() {
        let mut s = Session::new();
        let bytes = s.create_blank(300.0, 400.0, 1).unwrap();
        let id = s.open("t.pdf", None, bytes, None).unwrap();
        // 200 × 100 points from (50, 40) down the page as displayed: two rows of two.
        let table = grid([50.0, 40.0, 250.0, 140.0], 2, &["desc_N", "price_N"]);
        let add = |s: &Session| {
            let doc = s.get(id).unwrap();
            edit(&table, 0, &doc.info.pages[0], &doc.form)
        };
        s.apply(id, add(&s).unwrap()).unwrap();
        let doc = s.get(id).unwrap();
        let rect = |name: &str| doc.form.iter().find(|f| f.name == name).map(|f| f.widgets[0].rect);
        // User space has y up: the first row is the higher one.
        assert_eq!(rect("desc_1"), Some([50.0, 310.0, 150.0, 360.0]));
        assert_eq!(rect("price_1"), Some([150.0, 310.0, 250.0, 360.0]));
        assert_eq!(rect("desc_2"), Some([50.0, 260.0, 150.0, 310.0]));
        assert_eq!(rect("price_2"), Some([150.0, 260.0, 250.0, 310.0]));
        // Laid out again over the same names, it is refused before anything is added.
        assert_eq!(add(&s).err(), Some(TableError::Taken("desc_1".into())));
        assert_eq!(s.undo(id).unwrap().to_string(), LABEL);
        assert!(s.get(id).unwrap().form.is_empty(), "one undo takes the whole table back");
    }

    #[test]
    fn rows_run_down_a_turned_page_as_it_is_shown() {
        let mut s = Session::new();
        let bytes = s.create_blank(300.0, 400.0, 1).unwrap();
        let id = s.open("t.pdf", None, bytes, None).unwrap();
        s.apply(id, Edit::RotatePages { pages: vec![0], degrees: 90 }).unwrap();
        let doc = s.get(id).unwrap();
        let info = doc.info.pages[0].clone();
        assert_eq!((info.rotation, info.width, info.height), (90, 400.0, 300.0));
        let table = grid([40.0, 30.0, 240.0, 130.0], 2, &["a_N", "b_N"]);
        s.apply(id, edit(&table, 0, &info, &doc.form).unwrap()).unwrap();
        // Each field, taken back to the page as shown, is where its cell was laid out.
        let doc = s.get(id).unwrap();
        for cell in table.cells().unwrap() {
            let r = doc.form.iter().find(|f| f.name == cell.name).unwrap().widgets[0].rect;
            let (a, b) = (info.user_to_view(r[0] as f32, r[1] as f32), info.user_to_view(r[2] as f32, r[3] as f32));
            let shown = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])].map(f64::from);
            assert!(shown.iter().zip(cell.rect).all(|(s, c)| (s - c).abs() < 1e-3), "{}: {shown:?} vs {:?}", cell.name, cell.rect);
        }
    }

    #[test]
    fn a_cell_too_small_on_the_page_is_refused_along_the_right_side() {
        // Half a point of user space for each point shown across, a whole one down: a quarter
        // turn puts "across" on user space's y.
        let info = page(200.0, 100.0, [0.0, 0.0, 100.0, 100.0], 90);
        let narrow = grid([0.0, 0.0, 12.0, 12.0], 2, &["a_N", "b_N"]);
        assert!(narrow.cells().is_ok(), "6 × 6 shown");
        assert_eq!(edit(&narrow, 0, &info, &[]).err(), Some(TableError::ColumnTooNarrow));
        let unturned = page(100.0, 200.0, [0.0, 0.0, 100.0, 100.0], 0);
        assert_eq!(edit(&narrow, 0, &unturned, &[]).err(), Some(TableError::RowsTooShort));
        let roomy = page(100.0, 100.0, [0.0, 0.0, 100.0, 100.0], 90);
        assert!(edit(&narrow, 0, &roomy, &[]).is_ok());
    }

    /// A corner finite as an `f64` but past `f32`'s range lays out, then comes back from the page's
    /// `f32` mapping infinite: one such corner leaves a side infinite, not NaN, and the cell used to
    /// pass, for `add_field` to refuse it once the edit was applied.
    #[test]
    fn a_table_past_the_pages_number_range_is_refused_before_anything_is_added() {
        let huge = grid([0.0, 0.0, 1e39, 100.0], 2, &["a_N"]);
        assert!(huge.cells().is_ok(), "finite as laid out");
        for rotation in [0, 90] {
            let info = page(300.0, 400.0, [0.0, 0.0, 300.0, 400.0], rotation);
            assert_eq!(edit(&huge, 0, &info, &[]).err(), Some(TableError::Numbers), "/Rotate {rotation}");
        }
    }
}
