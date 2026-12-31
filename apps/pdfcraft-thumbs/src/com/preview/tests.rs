//! The previewer driven the way File Explorer drives it, in a parent window nobody sees.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::System::Com::{CoInitialize, IClassFactory};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowExW, IsWindow, PM_REMOVE, PeekMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SendMessageW, WM_NULL, WS_POPUP,
};

use super::*;
use crate::com::DllGetClassObject;
use crate::com::tests::TURN;
use crate::thumb::tests::{locked, pdf};

const PANE: RECT = RECT { left: 10, top: 20, right: 610, bottom: 720 };

struct Explorer {
    parent: HWND,
    handler: IPreviewHandler,
}

impl Explorer {
    fn new() -> Self {
        // SAFETY: COM and window calls with valid arguments, on this test's own thread.
        unsafe {
            let _ = CoInitialize(None);
            let mut raw = std::ptr::null_mut();
            DllGetClassObject(&CLSID, &IClassFactory::IID, &mut raw).ok().unwrap();
            let factory = IClassFactory::from_raw(raw);
            let parent = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("parent"), WS_POPUP, 0, 0, 900, 900, None, None, None, None).unwrap();
            Self { parent, handler: factory.CreateInstance(None).unwrap() }
        }
    }

    /// In the order seen from File Explorer.
    fn show(&self, file: &[u8]) -> HWND {
        // Windows of files before this one may still be closing.
        let before = self.windows();
        // SAFETY: as above.
        unsafe {
            let stream = SHCreateMemStream(Some(file)).unwrap();
            self.handler.cast::<IInitializeWithStream>().unwrap().Initialize(&stream, 0).unwrap();
            let site: IUnknown = SHCreateMemStream(None).unwrap().cast().unwrap();
            self.handler.cast::<IObjectWithSite>().unwrap().SetSite(&site).unwrap();
            self.handler.SetWindow(self.parent, &PANE).unwrap();
            self.handler.DoPreview().unwrap();
            self.handler.SetRect(&PANE).unwrap();
        }
        let new = |w: &HWND| {
            let mut area = RECT::default();
            // While it is being made it can be found already, but has no size yet.
            // SAFETY: `area` receives the size.
            let sized = unsafe { GetClientRect(*w, &mut area) }.is_ok() && area.right > 0 && area.bottom > 0;
            sized && !before.contains(w)
        };
        self.wait_until(|w| w.iter().any(new)).into_iter().find(|w| !before.contains(w)).unwrap()
    }

    fn hide(&self) {
        // SAFETY: as above.
        unsafe {
            self.handler.Unload().unwrap();
            self.handler.cast::<IObjectWithSite>().unwrap().SetSite(None).unwrap();
        }
    }

    /// The window comes and goes by itself, a moment after it is asked to.
    fn wait_until(&self, good: impl Fn(&[HWND]) -> bool) -> Vec<HWND> {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            handle_messages();
            let windows = self.windows();
            if good(&windows) {
                return windows;
            }
            assert!(Instant::now() < end, "{windows:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn windows(&self) -> Vec<HWND> {
        // SAFETY: as above; a window that goes away meanwhile ends the list.
        std::iter::successors(unsafe { FindWindowExW(Some(self.parent), None, WINDOW, None) }.ok(), |after| {
            unsafe { FindWindowExW(Some(self.parent), Some(*after), WINDOW, None) }.ok()
        })
        .collect()
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        // SAFETY: as above.
        let _ = unsafe { DestroyWindow(self.parent) };
    }
}

fn handle_messages() {
    let mut message = MSG::default();
    // SAFETY: `message` is a place for the message, then the message just received.
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        // SAFETY: as above.
        unsafe { DispatchMessageW(&message) };
    }
}

/// Handles messages until the picture is as asked, and returns it.
fn wait(window: HWND, good: impl Fn(&[u32]) -> bool) -> Vec<u32> {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        handle_messages();
        let (_, _, pixels) = picture(window);
        if good(&pixels) {
            return pixels;
        }
        assert!(Instant::now() < end, "never shown");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What the window draws, as `0x00RRGGBB`.
fn picture(window: HWND) -> (usize, usize, Vec<u32>) {
    let mut area = RECT::default();
    // SAFETY: the bitmap's memory is width × height words and lives until `bitmap` is dropped.
    unsafe {
        GetClientRect(window, &mut area).unwrap();
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: area.right,
                biHeight: -area.bottom,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = Owned::<HBITMAP>::new(CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap());
        let target = CreateCompatibleDC(None);
        let before = SelectObject(target, (*bitmap).into());
        SendMessageW(window, WM_PRINTCLIENT, Some(WPARAM(target.0 as usize)), Some(LPARAM(4)));
        let (w, h) = (area.right as usize, area.bottom as usize);
        let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), w * h).iter().map(|p| p & 0xFF_FFFF).collect();
        SelectObject(target, before);
        let _ = DeleteDC(target);
        (w, h, pixels)
    }
}

fn send(window: HWND, message: u32, w: usize, l: isize) {
    // SAFETY: the messages used carry numbers only.
    unsafe { SendMessageW(window, message, Some(WPARAM(w)), Some(LPARAM(l))) };
}

#[test]
fn a_file_is_shown_scrolled_zoomed_and_put_away() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let explorer = Explorer::new();
    let window = explorer.show(&pdf(200, 400, ""));
    // The page is red in the left half and white in the right.
    let red = |p: &[u32]| p[300 * 600 + 200] == 0xFF_0000;
    let pixels = wait(window, red);
    assert_eq!(pixels[300 * 600 + 400], 0xFF_FFFF);
    let top = pixels[600 * 5 + 200];
    assert_ne!(top, 0xFF_0000, "the gap above the page");
    send(window, WM_KEYDOWN, usize::from(VK_DOWN.0), 0);
    assert_eq!(picture(window).2[600 * 5 + 200], 0xFF_0000, "scrolled");
    // Three notches with Ctrl held, over the middle of the pane (in screen coordinates).
    send(window, WM_MOUSEWHEEL, (360 << 16) | 8, (370 << 16) | 310);
    wait(window, |p| p[300 * 600 + 5] == 0xFF_0000);
    explorer.hide();
    explorer.wait_until(|w| w.is_empty());
    // SAFETY: only asks.
    assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
}

/// Under `prevhost.exe` the calls come on threads that never handle messages. A window that belonged
/// to one of them would stay black and stop whoever sends it anything.
#[test]
fn the_window_answers_while_its_caller_handles_no_messages() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let explorer = Explorer::new();
    let window = explorer.show(&pdf(200, 400, ""));
    for _ in 0..20 {
        let mut answer = 0;
        // SAFETY: asks for an empty message to be handled within a second; `answer` is its place.
        let answered = std::thread::spawn({
            let window = window.0 as isize;
            move || unsafe { SendMessageTimeoutW(hwnd(window), WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, Some(&mut answer)) }.0
        })
        .join()
        .unwrap();
        assert_ne!(answered, 0);
        // This thread handles nothing meanwhile.
        std::thread::sleep(Duration::from_millis(5));
    }
    explorer.hide();
    explorer.wait_until(|w| w.is_empty());
}

#[test]
fn one_previewer_shows_one_file_after_another() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let explorer = Explorer::new();
    for _ in 0..3 {
        let window = explorer.show(&locked("secret"));
        wait(window, |p| p.contains(&0xF5_9E1B));
        explorer.hide();
        let window = explorer.show(&pdf(200, 400, ""));
        wait(window, |p| p.contains(&0xFF_0000));
        explorer.hide();
        // Put away before it is read, and never put away at all.
        explorer.show(&pdf(200, 400, ""));
        explorer.hide();
        explorer.show(b"not a pdf at all");
    }
}

#[test]
fn a_file_longer_than_one_piece_is_read_whole() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let file = pdfcraft_testkit::Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R >>")
        .stream("", vec![b'x'; PIECE * 5 / 2])
        .stream("", "0 0 1 rg 0 0 200 200 re f")
        .build();
    let explorer = Explorer::new();
    wait(explorer.show(&file), |p| p[100 * 600 + 300] == 0x00_00FF);
}

#[test]
fn wrong_calls_are_refused() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let explorer = Explorer::new();
    // SAFETY: null pointers are what is tested.
    unsafe {
        assert!(explorer.handler.DoPreview().is_err(), "no file yet");
        assert_eq!(explorer.handler.SetRect(std::ptr::null()).unwrap_err().code(), E_POINTER);
        assert!(explorer.handler.TranslateAccelerator(std::ptr::null()).is_err());
        explorer.handler.Unload().unwrap();
        explorer.handler.Unload().unwrap();
    }
}

/// Pictures for a person to look at: `MAEWPDF_PREVIEW_FILES` is a list of PDFs separated by `;`
/// (`locked` for a made-up one with a password), and the pictures go to `MAEWPDF_PREVIEW_OUT`.
#[test]
#[ignore = "writes pictures of the pane for a person to look at"]
fn pictures() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let out = std::path::PathBuf::from(std::env::var_os("MAEWPDF_PREVIEW_OUT").unwrap());
    let explorer = Explorer::new();
    for (i, file) in std::env::var("MAEWPDF_PREVIEW_FILES").unwrap().split(';').enumerate() {
        let window = explorer.show(&if file == "locked" { locked("secret") } else { std::fs::read(file).unwrap() });
        for (name, dark, thai, dpi, size) in [
            ("dark", true, true, 96, (620, 900)),
            ("light", false, true, 96, (620, 900)),
            ("english", false, false, 96, (900, 700)),
            ("narrow", true, true, 96, (240, 500)),
            ("dpi150", false, true, 144, (800, 1000)),
        ] {
            FORCED_LOOK.lock().unwrap().replace(Look { dark, thai, dpi });
            send(window, WM_DPICHANGED_AFTERPARENT, 0, 0);
            // SAFETY: our own window.
            unsafe { MoveWindow(window, 0, 0, size.0, size.1, false).unwrap() };
            let mut drawn = wait(window, |_| true);
            let end = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < end {
                drawn = wait(window, |_| true);
            }
            let bytes: Vec<u8> = drawn.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
            let mut png = png::Encoder::new(std::fs::File::create(out.join(format!("{i}-{name}.png"))).unwrap(), size.0 as u32, size.1 as u32);
            png.set_color(png::ColorType::Rgb);
            png.write_header().unwrap().write_image_data(&bytes).unwrap();
        }
        explorer.hide();
    }
}
