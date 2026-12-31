//! The previewer as Windows sees it: a COM class that puts one window into File Explorer's Preview
//! pane, and that window. What it shows and how it scrolls is in `crate::preview`, without `unsafe`.
//!
//! Windows runs it in a process of its own (`prevhost.exe` under our own AppID, see
//! `packaging/windows/pdfcraft.wxs`). The calls arrive there on threads that never handle window
//! messages, whatever the registered threading model, so the window has a thread of its own and the
//! calls only leave it word: none of them waits for it. On that thread nothing waits either: the
//! file is read a piece at a time from posted messages, and pages are drawn on a third thread that
//! posts when one is ready.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};

use windows::Win32::Foundation::{COLORREF, E_FAIL, E_NOTIMPL, E_POINTER, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, S_FALSE, S_OK, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH, DeleteDC, EndPaint,
    GetTextExtentPoint32W, HDC, HFONT, InvalidateRect, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, TRANSPARENT, TextOutW, UpdateWindow,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IStream, STATFLAG_NONAME, STATSTG};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl, IOleWindow, IOleWindow_Impl};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_MULTI_SZ, RegGetValueW};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_0, VK_ADD, VK_DOWN, VK_END,
    VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_NUMPAD0, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_UP,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithStream, IInitializeWithStream_Impl};
use windows::Win32::UI::Shell::{IPreviewHandler, IPreviewHandler_Impl, IPreviewHandlerFrame};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GUITHREADINFO, GetClientRect, GetGUIThreadInfo, GetMessageW, GetParent,
    GetWindowThreadProcessId, IDC_ARROW, LoadCursorW, MA_ACTIVATE, MSG, MoveWindow, PostMessageW, PostQuitMessage, RegisterClassW, SetParent,
    WINDOW_EX_STYLE, WM_APP, WM_CAPTURECHANGED, WM_DPICHANGED_AFTERPARENT, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_PRINTCLIENT, WM_SIZE, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
};
use windows_core::{AgileReference, BOOL, GUID, HRESULT, IUnknown, Interface, Owned, PCWSTR, Ref, Result, implement, w};

use super::{InUse, guarded, to_bitmap};
use crate::preview::{Event, Key, Line, Look, Trouble, View, Wanted, start};
use crate::thumb::MAX_FILE;

/// The class the installer registers for the Preview pane.
pub const CLSID: GUID = GUID::from_u128(0xc9190cf0_77d1_4e58_bd18_1a50a10aa900);

const WINDOW: PCWSTR = w!("MaewPDF.Preview");
/// Read the next piece of the file.
const READ: u32 = WM_APP + 1;
/// The drawing thread has news.
const NEWS: u32 = WM_APP + 2;
/// What `Remote` leaves for the window: go where you belong, take the focus, close.
const PLACE: u32 = WM_APP + 3;
const FOCUS: u32 = WM_APP + 4;
const CLOSE: u32 = WM_APP + 5;
/// How much of the file is read at once, between other messages.
const PIECE: usize = 1 << 20;

pub(super) fn make() -> IUnknown {
    Previewer { state: Mutex::default(), _in_use: InUse::new() }.into()
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One object shows many files, one after the other: `Initialize` … `Unload`, and again. Any thread
/// may call, so what belongs to Explorer is kept in agile references, and no lock is held while
/// anything outside is called.
#[implement(IPreviewHandler, IInitializeWithStream, IObjectWithSite, IOleWindow)]
struct Previewer {
    state: Mutex<State>,
    _in_use: InUse,
}

#[derive(Default)]
struct State {
    file: Option<AgileReference<IStream>>,
    site: Option<AgileReference<IUnknown>>,
    place: Place,
    shown: Option<Arc<Remote>>,
}

/// The window we are shown in (a window's number means the same on every thread), and where in it.
#[derive(Clone, Copy, Default)]
struct Place {
    parent: isize,
    area: RECT,
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut c_void)
}

impl Previewer {
    fn close(&self) {
        let shown = lock(&self.state).shown.take();
        if let Some(remote) = shown {
            remote.close();
        }
    }

    fn put(&self, change: impl FnOnce(&mut Place)) {
        let mut state = lock(&self.state);
        change(&mut state.place);
        if let Some(remote) = &state.shown {
            *lock(&remote.place) = state.place;
            remote.tell(PLACE);
        }
    }
}

impl Drop for Previewer {
    fn drop(&mut self) {
        self.close();
    }
}

fn width(r: RECT) -> i32 {
    r.right.saturating_sub(r.left).max(0)
}

fn height(r: RECT) -> i32 {
    r.bottom.saturating_sub(r.top).max(0)
}

/// # Safety
/// A pointer that isn't null points to a rectangle.
unsafe fn read(area: *const RECT) -> Result<RECT> {
    // SAFETY: not null, so valid by the contract above.
    if area.is_null() { Err(E_POINTER.into()) } else { Ok(unsafe { area.read() }) }
}

impl IInitializeWithStream_Impl for Previewer_Impl {
    fn Initialize(&self, stream: Ref<IStream>, _mode: u32) -> Result<()> {
        let stream = AgileReference::new(stream.ok()?)?;
        let old = lock(&self.state).file.replace(stream);
        drop(old);
        Ok(())
    }
}

impl IPreviewHandler_Impl for Previewer_Impl {
    fn SetWindow(&self, parent: HWND, area: *const RECT) -> Result<()> {
        // SAFETY: COM passes a rectangle or null.
        let area = unsafe { read(area)? };
        self.put(|p| *p = Place { parent: parent.0 as isize, area });
        Ok(())
    }

    fn SetRect(&self, area: *const RECT) -> Result<()> {
        // SAFETY: COM passes a rectangle or null.
        let area = unsafe { read(area)? };
        self.put(|p| p.area = area);
        Ok(())
    }

    fn DoPreview(&self) -> Result<()> {
        guarded(|| {
            self.close();
            let mut state = lock(&self.state);
            let file = state.file.take().ok_or(E_FAIL)?;
            let site = state.site.clone();
            let remote = Arc::new(Remote { place: Mutex::new(state.place), ..Default::default() });
            state.shown = Some(remote.clone());
            drop(state);
            let run = move || {
                // Nothing is left to tell if this fails: the pane stays empty.
                let _ = catch_unwind(AssertUnwindSafe(|| live(&remote, file, site)));
            };
            std::thread::Builder::new().name("maewpdf-window".into()).spawn(run).map_err(|_| E_FAIL)?;
            Ok(())
        })
    }

    fn Unload(&self) -> Result<()> {
        guarded(|| {
            self.close();
            let file = lock(&self.state).file.take();
            drop(file);
            Ok(())
        })
    }

    fn SetFocus(&self) -> Result<()> {
        if let Some(remote) = &lock(&self.state).shown {
            remote.tell(FOCUS);
        }
        Ok(())
    }

    fn QueryFocus(&self) -> Result<HWND> {
        let window = lock(&self.state).shown.as_ref().map_or(0, |r| lock(&r.window).number);
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        // SAFETY: `info` is a place for the answer; a window that is gone has thread 0.
        let thread = unsafe { GetWindowThreadProcessId(hwnd(window), None) };
        if thread == 0 {
            return Err(E_FAIL.into());
        }
        // SAFETY: as above.
        unsafe { GetGUIThreadInfo(thread, &mut info)? };
        if info.hwndFocus.is_invalid() { Err(E_FAIL.into()) } else { Ok(info.hwndFocus) }
    }

    fn TranslateAccelerator(&self, message: *const MSG) -> Result<()> {
        if message.is_null() {
            return Err(E_POINTER.into());
        }
        // Keys reach our window's own thread, which passes on what isn't for us (`live`).
        Err(S_FALSE.into())
    }
}

impl IOleWindow_Impl for Previewer_Impl {
    fn GetWindow(&self) -> Result<HWND> {
        Ok(hwnd(lock(&self.state).place.parent))
    }

    fn ContextSensitiveHelp(&self, _enter: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IObjectWithSite_Impl for Previewer_Impl {
    fn SetSite(&self, site: Ref<IUnknown>) -> Result<()> {
        let site = site.as_ref().map(AgileReference::new).transpose()?;
        let old = std::mem::replace(&mut lock(&self.state).site, site);
        drop(old);
        Ok(())
    }

    fn GetSite(&self, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked for null; COM passes a place for one pointer.
        unsafe { object.write(std::ptr::null_mut()) };
        let site = lock(&self.state).site.clone().ok_or(E_FAIL)?.resolve()?;
        // SAFETY: as above; the site adds its own reference.
        unsafe { site.query(iid, object) }.ok()
    }
}

/// The file while it is being read.
struct Reading {
    stream: IStream,
    size: usize,
    bytes: Vec<u8>,
}

/// What other threads know of the window, and how they leave word for it. Posting never waits.
#[derive(Default)]
struct Remote {
    news: Mutex<Vec<Event>>,
    place: Mutex<Place>,
    window: Mutex<Window>,
}

#[derive(Default)]
struct Window {
    /// 0 before it is made and once it is gone.
    number: isize,
    closed: bool,
}

impl Remote {
    fn tell(&self, message: u32) {
        // Held while posting, so the window can't be gone and its number given to another.
        let window = lock(&self.window);
        if window.number != 0 {
            // SAFETY: posting never waits, and these messages carry nothing.
            let _ = unsafe { PostMessageW(Some(hwnd(window.number)), message, WPARAM(0), LPARAM(0)) };
        }
    }

    fn post(&self, event: Event) {
        lock(&self.news).push(event);
        self.tell(NEWS);
    }

    fn close(&self) {
        lock(&self.window).closed = true;
        self.tell(CLOSE);
    }
}

/// The window's thread, from its opening to its end.
fn live(remote: &Arc<Remote>, file: AgileReference<IStream>, site: Option<AgileReference<IUnknown>>) {
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: matches the initialisation below, on the same thread.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: a new thread, not initialised yet.
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        return;
    }
    let _com = Com;
    let stream = file.resolve();
    drop(file);
    if open(remote, stream).is_err() {
        return;
    }
    let mut message = MSG::default();
    // SAFETY: `message` is a place for the message; the loop ends at WM_QUIT (0) or an error (-1).
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.message == WM_KEYDOWN && key(message.wParam).is_none() && passed_on(site.as_ref(), &message) {
            continue;
        }
        // SAFETY: the message just received.
        unsafe { DispatchMessageW(&message) };
    }
}

/// Offers a key that isn't ours to File Explorer (Tab and F6 leave the pane). Whether it took it.
fn passed_on(site: Option<&AgileReference<IUnknown>>, message: &MSG) -> bool {
    let Some(frame) = site.and_then(|s| s.resolve().ok()?.cast::<IPreviewHandlerFrame>().ok()) else { return false };
    // SAFETY: a live interface and message. Called by its table, as `Result` can't tell S_OK (taken)
    // from S_FALSE.
    let answer: HRESULT = unsafe { (Interface::vtable(&frame).TranslateAccelerator)(frame.as_raw(), message) };
    answer == S_OK
}

/// The state of one window. No borrow is held across a call that can let other messages in.
struct Pane {
    view: RefCell<View>,
    reading: RefCell<Option<Reading>>,
    want: RefCell<Option<Sender<Wanted>>>,
    remote: Arc<Remote>,
}

thread_local! {
    static PANES: RefCell<HashMap<isize, Rc<Pane>>> = RefCell::default();
}

fn pane(window: HWND) -> Option<Rc<Pane>> {
    PANES.try_with(|p| p.try_borrow().ok()?.get(&(window.0 as isize)).cloned()).ok().flatten()
}

/// Opens the window for a file; it reads and draws it by itself from then on.
fn open(remote: &Arc<Remote>, stream: Result<IStream>) -> Result<()> {
    let module = register();
    let Place { parent, area } = *lock(&remote.place);
    // SAFETY: the class is registered, and there is no creation parameter. The thread takes the
    // parent's way of counting pixels first, so both mean the same by a rectangle.
    let window = unsafe {
        SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd(parent)));
        let style = WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS;
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            WINDOW,
            w!("MaewPDF"),
            style,
            area.left,
            area.top,
            width(area),
            height(area),
            Some(hwnd(parent)),
            None,
            Some(module.into()),
            None,
        )?
    };
    let pane =
        Rc::new(Pane { view: RefCell::new(View::new(look(window))), reading: RefCell::default(), want: RefCell::default(), remote: remote.clone() });
    PANES.with(|p| p.borrow_mut().insert(window.0 as isize, pane.clone()));
    pane.view.borrow_mut().resize(width(area), height(area));
    pane.begin(window, stream);
    let mut known = lock(&remote.window);
    known.number = window.0 as isize;
    let closed = known.closed;
    drop(known);
    // What was said before there was a window to say it to.
    remote.tell(if closed { CLOSE } else { PLACE });
    // SAFETY: our own window; shows it before the file is read.
    let _ = unsafe { UpdateWindow(window) };
    Ok(())
}

/// The window's class, once. The library then stays loaded for as long as the process runs: the class
/// points into it, and a drawing thread may end after its window did.
fn register() -> HMODULE {
    static ONCE: Once = Once::new();
    let mut module = HMODULE::default();
    // SAFETY: the address is one of this library's own functions, and `module` receives the handle.
    let _ = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(on_message as *const () as *const u16),
            &mut module,
        )
    };
    ONCE.call_once(|| {
        // SAFETY: a system cursor.
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        let class =
            WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: module.into(), hCursor: cursor, lpszClassName: WINDOW, ..Default::default() };
        // SAFETY: `class` is complete, and its name and procedure live as long as the library.
        unsafe { RegisterClassW(&class) };
    });
    module
}

/// For the test that takes pictures of every look.
#[cfg(test)]
static FORCED_LOOK: Mutex<Option<Look>> = Mutex::new(None);

fn look(window: HWND) -> Look {
    #[cfg(test)]
    if let Some(look) = *lock(&FORCED_LOOK) {
        return look;
    }
    // SAFETY: plain call; 0 for a window that is gone.
    let dpi = unsafe { GetDpiForWindow(window) };
    Look { dark: !light(), thai: thai(), dpi: if dpi == 0 { 96 } else { dpi } }
}

/// Windows' own light or dark setting for apps.
fn light() -> bool {
    let (mut value, mut size) = (1u32, 4u32);
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    // SAFETY: `value` is a place for the 4 bytes that `size` says.
    let found = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut value).cast()), Some(&mut size))
    };
    found.is_err() || value != 0
}

/// Whether Thai is among the languages the user set up in Windows; English otherwise.
fn thai() -> bool {
    let mut names = [0u16; 512];
    let mut size = size_of_val(&names) as u32;
    // SAFETY: `names` is writable for the bytes that `size` says.
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\International\\User Profile"),
            w!("Languages"),
            RRF_RT_REG_MULTI_SZ,
            None,
            Some(names.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // Not told (a very old profile): this is the Thai edition.
    found.is_err() || String::from_utf16_lossy(&names).split('\0').any(|n| n == "th" || n.starts_with("th-"))
}

/// The keys the previewer uses, by what is held down with them.
fn key(pressed: WPARAM) -> Option<Key> {
    // SAFETY: plain call.
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(k.0)) } < 0;
    if down(VK_MENU) {
        return None;
    }
    let pressed = VIRTUAL_KEY(u16::try_from(pressed.0).ok()?);
    Some(match pressed {
        VK_ADD | VK_OEM_PLUS => Key::ZoomIn,
        VK_SUBTRACT | VK_OEM_MINUS => Key::ZoomOut,
        VK_0 | VK_NUMPAD0 => Key::Fit,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_PRIOR => Key::PageUp,
        VK_SPACE if down(VK_SHIFT) => Key::PageUp,
        VK_NEXT | VK_SPACE => Key::PageDown,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        _ => return None,
    })
}

extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let done = catch_unwind(AssertUnwindSafe(|| pane(window).and_then(|p| p.handle(window, message, w, l))));
    match done {
        Ok(Some(result)) => result,
        // SAFETY: passes on what this window was sent.
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

/// The two signed 16-bit halves of a message's number: the lower, the upper.
fn halves(v: isize) -> (i32, i32) {
    (i32::from(v as u16 as i16), i32::from((v as usize >> 16) as u16 as i16))
}

impl Pane {
    /// Starts reading the file, or says why not.
    fn begin(&self, window: HWND, stream: Result<IStream>) {
        let mut stat = STATSTG::default();
        // SAFETY: `stat` is a valid place for the result; STATFLAG_NONAME asks for no allocated name.
        let stream = stream.and_then(|s| unsafe { s.Stat(&mut stat, STATFLAG_NONAME) }.map(|()| s));
        let trouble = match stream {
            Ok(_) if stat.cbSize > MAX_FILE => Trouble::TooLarge,
            Ok(stream) if stat.cbSize > 0 => {
                let size = usize::try_from(stat.cbSize).unwrap_or(0);
                self.reading.replace(Some(Reading { stream, size, bytes: Vec::new() }));
                // SAFETY: posting to our own window.
                if unsafe { PostMessageW(Some(window), READ, WPARAM(0), LPARAM(0)) }.is_ok() {
                    return;
                }
                Trouble::Damaged
            }
            _ => Trouble::Damaged,
        };
        self.view.borrow_mut().take(Event::Failed(trouble));
    }

    /// `None`: Windows does what it always does with the message.
    fn handle(&self, window: HWND, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let changed = match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                // SAFETY: between BeginPaint and EndPaint the device context is ours.
                unsafe {
                    let target = BeginPaint(window, &mut paint);
                    let _ = self.paint(window, target);
                    let _ = EndPaint(window, &paint);
                }
                false
            }
            WM_PRINTCLIENT => {
                let _ = self.paint(window, HDC(w.0 as *mut c_void));
                false
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_SIZE => {
                let (width, height) = halves(l.0);
                self.view.borrow_mut().resize(width, height);
                true
            }
            WM_DPICHANGED_AFTERPARENT => {
                self.view.borrow_mut().set_look(look(window));
                true
            }
            READ => {
                self.read_on(window);
                true
            }
            NEWS => {
                let news = std::mem::take(&mut *lock(&self.remote.news));
                let mut view = self.view.borrow_mut();
                news.into_iter().for_each(|e| view.take(e));
                true
            }
            PLACE => {
                let Place { parent, area } = *lock(&self.remote.place);
                // SAFETY: plain calls; Windows refuses windows that are gone.
                unsafe {
                    if GetParent(window).unwrap_or_default() != hwnd(parent) {
                        let _ = SetParent(window, Some(hwnd(parent)));
                    }
                    let _ = MoveWindow(window, area.left, area.top, width(area), height(area), true);
                }
                false
            }
            FOCUS => {
                // SAFETY: plain call on our own window.
                let _ = unsafe { SetFocus(Some(window)) };
                false
            }
            CLOSE => {
                // SAFETY: our own window, on its own thread.
                let _ = unsafe { DestroyWindow(window) };
                false
            }
            WM_KEYDOWN => {
                self.view.borrow_mut().key(key(w)?);
                true
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                self.wheel(window, message == WM_MOUSEHWHEEL, w, l);
                true
            }
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_ACTIVATE as isize)),
            WM_LBUTTONDOWN => {
                // SAFETY: plain calls on our own window.
                unsafe {
                    let _ = SetFocus(Some(window));
                    SetCapture(window);
                }
                self.view.borrow_mut().press(halves(l.0));
                true
            }
            WM_LBUTTONUP => {
                self.view.borrow_mut().release();
                // SAFETY: plain call.
                let _ = unsafe { ReleaseCapture() };
                false
            }
            WM_CAPTURECHANGED => {
                self.view.borrow_mut().release();
                false
            }
            WM_MOUSEMOVE => {
                let mut leave =
                    TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                // SAFETY: `leave` is complete.
                let _ = unsafe { TrackMouseEvent(&mut leave) };
                self.view.borrow_mut().point(Some(halves(l.0)))
            }
            WM_MOUSELEAVE => self.view.borrow_mut().point(None),
            WM_NCDESTROY => {
                lock(&self.remote.window).number = 0;
                self.want.replace(None);
                let reading = self.reading.take();
                let gone = PANES.with(|p| p.borrow_mut().remove(&(window.0 as isize)));
                drop((reading, gone));
                // The window was all this thread was for.
                // SAFETY: plain call.
                unsafe { PostQuitMessage(0) };
                return None;
            }
            _ => return None,
        };
        if changed {
            self.ask();
            // SAFETY: our own window; asks for a WM_PAINT later.
            let _ = unsafe { InvalidateRect(Some(window), None, false) };
        }
        Some(LRESULT(0))
    }

    fn wheel(&self, window: HWND, sideways: bool, w: WPARAM, l: LPARAM) {
        let (held, turned) = halves(w.0 as isize);
        let (x, y) = halves(l.0);
        let mut at = POINT { x, y };
        // SAFETY: `at` is a point to change in place.
        let _ = unsafe { ScreenToClient(window, &mut at) };
        // MK_SHIFT is 4 and MK_CONTROL 8.
        let (shift, control) = (held & 4 != 0, held & 8 != 0);
        let notches = f64::from(turned) / 120.0;
        // Shift turns the wheel up into left; a wheel pushed right says so with a positive number.
        let notches = if shift && !sideways { -notches } else { notches };
        self.view.borrow_mut().wheel(notches, sideways || shift, control && !sideways, (at.x, at.y));
    }

    /// Tells the drawing thread what to draw now.
    fn ask(&self) {
        let list = self.view.borrow_mut().wanted();
        if let (Some(list), Some(want)) = (list, &*self.want.borrow()) {
            // It ended: nothing more comes.
            let _ = want.send(list);
        }
    }

    /// Reads one more piece of the file, and hands it to the drawing thread when it is whole.
    fn read_on(&self, window: HWND) {
        let Some(stream) = self.reading.borrow().as_ref().map(|r| r.stream.clone()) else { return };
        let mut piece = vec![0u8; PIECE];
        let mut got = 0u32;
        // SAFETY: `piece` is writable for the length passed, and `got` receives how much was read.
        // The stream lives in File Explorer: other messages may come in here, even the last one.
        let read = unsafe { stream.Read(piece.as_mut_ptr().cast(), PIECE as u32, Some(&mut got)) };
        let mut slot = self.reading.borrow_mut();
        let Some(reading) = slot.as_mut() else { return };
        let room = reading.size - reading.bytes.len();
        let piece = piece.get(..(got as usize).min(room)).unwrap_or_default();
        let whole = piece.is_empty() || piece.len() == room;
        if read.is_err() || reading.bytes.try_reserve(piece.len()).is_err() {
            let failed = slot.take();
            drop(slot);
            drop(failed);
            return self.view.borrow_mut().take(Event::Failed(Trouble::Damaged));
        }
        reading.bytes.extend_from_slice(piece);
        if !whole {
            // SAFETY: posting to our own window.
            let _ = unsafe { PostMessageW(Some(window), READ, WPARAM(0), LPARAM(0)) };
            return;
        }
        let read = slot.take();
        drop(slot);
        let Some(Reading { stream, bytes, .. }) = read else { return };
        // Given back as soon as it is read, so the file can be renamed or deleted meanwhile.
        drop(stream);
        let remote = self.remote.clone();
        let want = start(bytes, move |event| remote.post(event));
        if want.is_none() {
            self.view.borrow_mut().take(Event::Failed(Trouble::Damaged));
        }
        self.want.replace(want);
    }

    fn paint(&self, window: HWND, target: HDC) -> Result<()> {
        let mut area = RECT::default();
        // SAFETY: `area` receives the size.
        unsafe { GetClientRect(window, &mut area)? };
        let (width, height) = (area.right.max(0), area.bottom.max(0));
        if width == 0 || height == 0 {
            return Ok(());
        }
        let (picture, lines) = self.view.borrow().paint(width as usize, height as usize);
        // SAFETY: the bitmap is ours alone, and let go of after the context it is selected into.
        let bitmap = unsafe { Owned::new(to_bitmap(picture.width, picture.height, &picture.pixels)?) };
        // SAFETY: a memory context of our own, deleted below after what it held is put back.
        unsafe {
            let memory = CreateCompatibleDC(Some(target));
            let before = SelectObject(memory, (*bitmap).into());
            SetBkMode(memory, TRANSPARENT);
            lines.iter().for_each(|l| write(memory, l));
            let copied = BitBlt(target, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
            SelectObject(memory, before);
            let _ = DeleteDC(memory);
            copied
        }
    }
}

/// Writes a line in Windows' own Thai font, its pieces side by side and centred.
fn write(target: HDC, line: &Line) {
    let font = |bold: bool| {
        let weight = if bold { 700 } else { 400 };
        // SAFETY: the name is a constant; the font is ours to delete.
        unsafe {
            Owned::<HFONT>::new(CreateFontW(
                -line.height,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                u32::from(DEFAULT_PITCH.0),
                w!("Leelawadee UI"),
            ))
        }
    };
    let pieces: Vec<_> = line.runs.iter().map(|r| (font(r.bold), r.text.encode_utf16().collect::<Vec<u16>>(), r.color)).collect();
    // SAFETY: `target` is a memory context of the caller; each font is put back before it is deleted.
    unsafe {
        let sizes: Vec<SIZE> = pieces
            .iter()
            .map(|(font, text, _)| {
                let mut size = SIZE::default();
                let before = SelectObject(target, (**font).into());
                let _ = GetTextExtentPoint32W(target, text, &mut size);
                SelectObject(target, before);
                size
            })
            .collect();
        let whole: i32 = sizes.iter().map(|s| s.cx).sum();
        let tall = sizes.iter().map(|s| s.cy).max().unwrap_or(0);
        let mut x = (line.area[0] + line.area[2] - whole) / 2;
        let y = (line.area[1] + line.area[3] - tall) / 2;
        for ((font, text, color), size) in pieces.iter().zip(&sizes) {
            let before = SelectObject(target, (**font).into());
            // GDI's colours are blue, green, red.
            SetTextColor(target, COLORREF(color.swap_bytes() >> 8));
            let _ = TextOutW(target, x, y, text);
            SelectObject(target, before);
            x += size.cx;
        }
    }
}

#[cfg(test)]
mod tests;
