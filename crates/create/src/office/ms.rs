//! Office documents to PDF through the Microsoft Office installed on this PC (MaewPDF): Word,
//! Excel or PowerPoint is started hidden through its automation interface, opens a temporary copy
//! read-only and exports it. The document the user chose is never opened or written.
//!
//! The calls run on a thread of their own, because an Office program that waits for an answer
//! nobody can see (a first-run or sign-in window) never returns from one. Past the time limit the
//! Office process this conversion started is stopped; one the user already had open never is.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use winsafe::{self as w, AnyResult, IDispatch, Variant, co, prelude::*};

use super::native::WorkDir;

/// The Office program that opens a kind of document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Program {
    Word,
    Excel,
    PowerPoint,
}

impl Program {
    /// The program for a file with extension `ext` (lower case, one of `OFFICE_EXTENSIONS`).
    pub(super) fn of(ext: &str) -> Self {
        match ext {
            "xls" | "xlsx" | "xlsm" | "xlt" | "xltx" | "xltm" | "ods" | "ots" | "csv" => Self::Excel,
            "ppt" | "pptx" | "pptm" | "pot" | "potx" | "potm" | "pps" | "ppsx" | "ppsm" | "odp" | "otp" => Self::PowerPoint,
            _ => Self::Word,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Word => "Microsoft Word",
            Self::Excel => "Microsoft Excel",
            Self::PowerPoint => "Microsoft PowerPoint",
        }
    }

    fn prog_id(self) -> &'static str {
        match self {
            Self::Word => "Word.Application",
            Self::Excel => "Excel.Application",
            Self::PowerPoint => "PowerPoint.Application",
        }
    }

    fn exe(self) -> &'static str {
        match self {
            Self::Word => "WINWORD.EXE",
            Self::Excel => "EXCEL.EXE",
            Self::PowerPoint => "POWERPNT.EXE",
        }
    }

    /// Its collection of open documents.
    fn documents(self) -> &'static str {
        match self {
            Self::Word => "Documents",
            Self::Excel => "Workbooks",
            Self::PowerPoint => "Presentations",
        }
    }

    /// Whether it is installed here.
    pub(super) fn installed(self) -> bool {
        w::CLSIDFromProgID(self.prog_id()).is_ok()
    }
}

/// One conversion at a time: the process a conversion started is told by comparing the processes
/// before and after starting it.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The Office process the running conversion started, for [`close`] and the time limit.
static STARTED: Mutex<Option<u32>> = Mutex::new(None);

/// Whether an Office program is being started: it has a process already, but which one is ours is
/// not known yet.
static STARTING: AtomicBool = AtomicBool::new(false);

/// Whether the app is closing: no further Office program is started.
static CLOSING: AtomicBool = AtomicBool::new(false);

/// How long [`close`] waits for a program that is being started, so that it can be stopped. The
/// app's window is gone by then.
const START_LIMIT: Duration = Duration::from_secs(10);

fn started() -> std::sync::MutexGuard<'static, Option<u32>> {
    STARTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The app is closing: stop the hidden Office program a conversion is still using, if any, so none
/// is left running without a window, and start no other.
pub(super) fn close() {
    CLOSING.store(true, Ordering::SeqCst);
    let since = Instant::now();
    while STARTING.load(Ordering::SeqCst) && since.elapsed() < START_LIMIT {
        std::thread::sleep(Duration::from_millis(20));
    }
    stop_running();
}

fn stop_running() {
    if let Some(pid) = started().take() {
        stop(pid);
    }
}

fn stop(pid: u32) {
    if let Ok(process) = w::HPROCESS::OpenProcess(co::PROCESS::TERMINATE, false, pid) {
        let _ = process.TerminateProcess(1);
    }
}

/// The ids of the running processes of `exe`.
fn running(exe: &str) -> Vec<u32> {
    let Ok(mut list) = w::HPROCESSLIST::CreateToolhelp32Snapshot(co::TH32CS::SNAPPROCESS, None) else { return Vec::new() };
    list.iter_processes().filter_map(Result::ok).filter(|p| p.szExeFile().eq_ignore_ascii_case(exe)).map(|p| p.th32ProcessID).collect()
}

/// Why a conversion made no PDF.
#[derive(Debug)]
pub(super) enum Failure {
    /// It took longer than the limit and was stopped.
    TimedOut,
    /// The program said no, in its own words.
    Refused(String),
}

/// Convert `input`, in `work`, to `output` beside it.
pub(super) fn convert(program: Program, work: WorkDir, input: PathBuf, output: PathBuf, timeout: Duration) -> Result<WorkDir, Failure> {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (done, finished) = mpsc::channel();
    let thread = std::thread::Builder::new().name("office-to-pdf".into()).spawn(move || {
        // winsafe panics on a value type it doesn't know; here that is a failed conversion.
        let result = std::panic::catch_unwind(|| export(program, &input, &output).map_err(|e| e.to_string()))
            .unwrap_or_else(|_| Err("it gave an answer that couldn't be read".into()));
        // The folder goes back with the result; when nobody waits any more it is removed here.
        let _ = done.send((work, result));
    });
    if let Err(e) = thread {
        return Err(Failure::Refused(e.to_string()));
    }
    let (work, result) = match finished.recv_timeout(timeout) {
        Ok(answer) => answer,
        Err(_) => {
            stop_running();
            return Err(Failure::TimedOut);
        }
    };
    *started() = None;
    result.map(|()| work).map_err(Failure::Refused)
}

/// [`STARTING`] for as long as it lives, however the start ends.
struct Starting;

impl Starting {
    fn begin() -> Self {
        STARTING.store(true, Ordering::SeqCst);
        Self
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        STARTING.store(false, Ordering::SeqCst);
    }
}

fn export(program: Program, input: &Path, output: &Path) -> AnyResult<()> {
    let _com = w::CoInitializeEx(co::COINIT::APARTMENTTHREADED | co::COINIT::DISABLE_OLE1DDE)?;
    let starting = Starting::begin();
    if CLOSING.load(Ordering::SeqCst) {
        return Err("the app is closing".into());
    }
    let before = running(program.exe());
    let app = w::CoCreateInstance::<IDispatch>(&w::CLSIDFromProgID(program.prog_id())?, None::<&w::IUnknown>, co::CLSCTX::LOCAL_SERVER)?;
    // Started for automation it has no window. One with a window is the user's own (PowerPoint has
    // one process for everything): never closed, never stopped. Two new processes can't be told
    // apart (the user opened one at this very moment): neither is stopped.
    let ours = !is_visible(&app);
    let new: Vec<u32> = running(program.exe()).into_iter().filter(|pid| !before.contains(pid)).collect();
    if ours && let [pid] = new.as_slice() {
        *started() = Some(*pid);
    }
    drop(starting);
    let result = match program {
        Program::Word => word(&app, input, output),
        Program::Excel => excel(&app, input, output),
        Program::PowerPoint => powerpoint(&app, input, output),
    };
    if ours {
        quit(program, &app);
    }
    result
}

/// Close the hidden program, unless a document the user opened meanwhile landed in it, as Windows
/// may do with one double-clicked during a conversion: then it is shown and left to the user.
fn quit(program: Program, app: &IDispatch) {
    let others = object(app, program.documents()).and_then(|docs| number(&docs, "Count")).unwrap_or(0.0);
    if others > 0.0 {
        *started() = None;
        let _ = app.invoke_put("Visible", &if program == Program::PowerPoint { Variant::I4(-1) } else { YES });
        return;
    }
    // PowerPoint's Quit takes no argument; Word's and Excel's documents are closed already.
    let _ = app.invoke_method("Quit", &[]);
}

/// PowerPoint answers with a number (`MsoTriState`), the others with a yes or no.
fn is_visible(app: &IDispatch) -> bool {
    match app.invoke_get("Visible", &[]) {
        Ok(Variant::Bool(visible)) => visible,
        _ => number(app, "Visible").is_ok_and(|n| n != 0.0),
    }
}

fn text(path: &Path) -> Variant {
    Variant::from_str(path.to_string_lossy())
}

/// A property or method result that is an object.
fn dispatch(value: Variant) -> AnyResult<IDispatch> {
    match value {
        Variant::Dispatch(d) => Ok(d),
        _ => Err("it gave no object back".into()),
    }
}

fn object(of: &IDispatch, name: &str) -> AnyResult<IDispatch> {
    dispatch(of.invoke_get(name, &[])?)
}

fn number(of: &IDispatch, name: &str) -> AnyResult<f64> {
    match of.invoke_get(name, &[])? {
        Variant::I2(n) => Ok(n.into()),
        Variant::I4(n) => Ok(n.into()),
        Variant::R4(n) => Ok(n.into()),
        Variant::R8(n) => Ok(n),
        _ => Err("it gave no number back".into()),
    }
}

const NO: Variant = Variant::Bool(false);
const YES: Variant = Variant::Bool(true);

/// Given for a password the document may ask for: a wrong one is refused at once, where none at
/// all opens a question in a window nobody sees.
fn no_password() -> Variant {
    Variant::from_str("maewpdf-none")
}

/// Macros never run (`msoAutomationSecurityForceDisable`): a document that can't be opened without
/// that isn't opened.
fn without_macros(app: &IDispatch) -> AnyResult<()> {
    app.invoke_put("AutomationSecurity", &Variant::I4(3))?;
    Ok(())
}

fn word(app: &IDispatch, input: &Path, output: &Path) -> AnyResult<()> {
    without_macros(app)?;
    app.invoke_put("DisplayAlerts", &Variant::I4(0))?;
    let doc = dispatch(object(app, "Documents")?.invoke_method(
        "Open",
        // FileName, ConfirmConversions, ReadOnly, AddToRecentFiles, PasswordDocument, PasswordTemplate, Revert, WritePasswordDocument
        &[&text(input), &NO, &YES, &NO, &no_password(), &no_password(), &NO, &no_password()],
    )?)?;
    // wdExportFormatPDF
    let made = doc.invoke_method("ExportAsFixedFormat", &[&text(output), &Variant::I4(17), &NO]);
    // wdDoNotSaveChanges
    let _ = doc.invoke_method("Close", &[&Variant::I4(0)]);
    made.map(|_| ())
}

fn excel(app: &IDispatch, input: &Path, output: &Path) -> AnyResult<()> {
    without_macros(app)?;
    app.invoke_put("DisplayAlerts", &NO)?;
    let book = dispatch(object(app, "Workbooks")?.invoke_method(
        "Open",
        // Filename, UpdateLinks (never), ReadOnly, Format (nothing), Password, WriteResPassword, IgnoreReadOnlyRecommended
        &[&text(input), &Variant::I4(0), &YES, &Variant::I4(5), &no_password(), &no_password(), &YES],
    )?)?;
    let from_csv = input.extension().is_some_and(|e| e == super::csv::EXTENSION);
    // A sheet whose page setup can't be read or set (no printer) is printed as it is.
    if let Ok(sheets) = object(&book, "Worksheets") {
        let count = number(&sheets, "Count").unwrap_or(0.0) as i32;
        for i in 1..=count {
            let Ok(sheet) = sheets.invoke_get("Item", &[&Variant::I4(i)]).and_then(dispatch) else { continue };
            if from_csv && let Ok(columns) = object(&sheet, "UsedRange").and_then(|r| object(&r, "Columns")) {
                let _ = columns.invoke_method("AutoFit", &[]);
            }
            let _ = fit_width(&sheet);
        }
    }
    // xlTypePDF
    let made = book.invoke_method("ExportAsFixedFormat", &[&Variant::I4(0), &text(output)]);
    let _ = book.invoke_method("Close", &[&NO]);
    made.map(|_| ())
}

/// The smallest scale a sheet is shrunk to for its width: below it the text is too small to read,
/// and the columns go on to further pages as the workbook has them.
const SMALLEST: f64 = 0.35;

/// Put a sheet's columns on one page across, unless whoever made the workbook set its scale, its
/// pages or its page breaks.
fn fit_width(sheet: &IDispatch) -> AnyResult<()> {
    let setup = object(sheet, "PageSetup")?;
    // `Zoom` is False when the sheet already has a number of pages to fit.
    if number(&setup, "Zoom")? != 100.0 || has_own_breaks(sheet) {
        return Ok(());
    }
    let used = object(sheet, "UsedRange")?;
    let width = number(&used, "Left")? + number(&used, "Width")?;
    // xlLandscape is 2. A4's sides in points: near enough to Letter's for this.
    let paper = if number(&setup, "Orientation")? == 2.0 { 842.0 } else { 595.0 };
    let room = paper - number(&setup, "LeftMargin")? - number(&setup, "RightMargin")?;
    if width > 0.0 && room / width < SMALLEST {
        return Ok(());
    }
    setup.invoke_put("Zoom", &NO)?;
    setup.invoke_put("FitToPagesWide", &Variant::I4(1))?;
    setup.invoke_put("FitToPagesTall", &NO)?;
    Ok(())
}

/// Whether the sheet has page breaks put in by hand, which fitting would ignore.
fn has_own_breaks(sheet: &IDispatch) -> bool {
    ["VPageBreaks", "HPageBreaks"].iter().any(|name| {
        let Ok(breaks) = object(sheet, name) else { return false };
        let count = (number(&breaks, "Count").unwrap_or(0.0) as i32).min(100);
        // xlPageBreakManual
        (1..=count).any(|i| {
            breaks.invoke_get("Item", &[&Variant::I4(i)]).and_then(dispatch).and_then(|b| number(&b, "Type")).is_ok_and(|kind| kind == -4135.0)
        })
    })
}

fn powerpoint(app: &IDispatch, input: &Path, output: &Path) -> AnyResult<()> {
    // The user's own PowerPoint may be the one answering: its settings are put back.
    let macros = number(app, "AutomationSecurity").ok();
    let alerts = number(app, "DisplayAlerts").ok();
    without_macros(app)?;
    // ppAlertsNone
    let _ = app.invoke_put("DisplayAlerts", &Variant::I4(1));
    let made = object(app, "Presentations")
        // FileName, ReadOnly, Untitled, WithWindow (MsoTriState)
        .and_then(|all| dispatch(all.invoke_method("Open", &[&text(input), &Variant::I4(-1), &Variant::I4(0), &Variant::I4(0)])?))
        .and_then(|deck| {
            // ppSaveAsPDF
            let made = deck.invoke_method("SaveAs", &[&text(output), &Variant::I4(32)]);
            let _ = deck.invoke_method("Close", &[]);
            made.map(|_| ())
        });
    for (name, value) in [("AutomationSecurity", macros), ("DisplayAlerts", alerts)] {
        if let Some(value) = value {
            let _ = app.invoke_put(name, &Variant::I4(value as i32));
        }
    }
    made
}
