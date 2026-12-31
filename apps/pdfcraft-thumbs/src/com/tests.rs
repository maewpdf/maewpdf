//! The handler driven the way Windows drives it: class factory, stream, bitmap.

use std::ffi::c_void;
use std::sync::Mutex;

use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, S_FALSE, S_OK};
use windows::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW, HBITMAP};
use windows::Win32::System::Com::{IClassFactory, IStream};
use windows::Win32::UI::Shell::PropertiesSystem::IInitializeWithStream;
use windows::Win32::UI::Shell::{IThumbnailProvider, SHCreateMemStream, WTS_ALPHATYPE, WTSAT_RGB};
use windows_core::{GUID, Interface};

use super::{CLSID, DllCanUnloadNow, DllGetClassObject};
use crate::thumb::tests::pdf;

/// The count of live objects is the library's, so these tests take turns.
pub(super) static TURN: Mutex<()> = Mutex::new(());

fn factory() -> IClassFactory {
    let mut raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid GUIDs and a place for the pointer, which then owns one reference.
    unsafe {
        DllGetClassObject(&CLSID, &IClassFactory::IID, &mut raw).ok().unwrap();
        IClassFactory::from_raw(raw)
    }
}

fn thumbnail(bytes: &[u8], side: u32) -> windows_core::Result<(BITMAP, Vec<u8>)> {
    let mut picture = HBITMAP::default();
    let mut alpha = WTS_ALPHATYPE::default();
    // SAFETY: COM calls with valid arguments; the bitmap is a DIB section, whose bits stay valid
    // until it is deleted after they are copied.
    unsafe {
        let provider: IThumbnailProvider = factory().CreateInstance(None)?;
        let stream: IStream = SHCreateMemStream(Some(bytes)).unwrap();
        let init: IInitializeWithStream = provider.cast()?;
        init.Initialize(&stream, 0)?;
        assert!(init.Initialize(&stream, 0).is_err(), "a second file is refused");
        provider.GetThumbnail(side, &mut picture, &mut alpha)?;
        assert_eq!(alpha, WTSAT_RGB);
        let mut info = BITMAP::default();
        assert_ne!(GetObjectW(picture.into(), size_of::<BITMAP>() as i32, Some((&raw mut info).cast())), 0);
        let bits = std::slice::from_raw_parts(info.bmBits.cast::<u8>(), (info.bmWidthBytes * info.bmHeight) as usize).to_vec();
        let _ = DeleteObject(picture.into());
        Ok((info, bits))
    }
}

#[test]
fn windows_gets_a_bitmap_of_the_first_page() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let (info, bits) = thumbnail(&pdf(200, 400, ""), 256).unwrap();
    assert_eq!((info.bmWidth, info.bmHeight, info.bmBitsPixel), (128, 256, 32));
    let at = (100 * info.bmWidth + 20) as usize * 4;
    assert_eq!(bits[at..at + 4], [0, 0, 255, 255]);
}

#[test]
fn a_file_longer_than_one_read_is_read_whole() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    // The page comes first and the cross-reference table after 900 KB of unused data.
    let mut p = pdfcraft_testkit::Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R >>");
    p = p.stream("", vec![b'x'; 900 << 10]).stream("", "0 0 1 rg 0 0 200 200 re f");
    let (_, bits) = thumbnail(&p.build(), 64).unwrap();
    assert_eq!(bits[(32 * 64 + 32) * 4..][..4], [255, 0, 0, 255]);
}

#[test]
fn unreadable_files_are_errors_and_nothing_stays_in_use() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    assert!(thumbnail(b"not a pdf", 256).is_err());
    assert!(thumbnail(b"", 256).is_err());
    let held = factory();
    assert_eq!(DllCanUnloadNow(), S_FALSE);
    drop(held);
    assert_eq!(DllCanUnloadNow(), S_OK);
}

#[test]
fn wrong_requests_are_refused() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let mut raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid or null pointers, which the function checks.
    unsafe {
        assert_eq!(DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut raw), CLASS_E_CLASSNOTAVAILABLE);
        assert!(raw.is_null());
        assert_eq!(DllGetClassObject(&CLSID, &IClassFactory::IID, std::ptr::null_mut()), E_POINTER);
        // No file given yet.
        let provider: IThumbnailProvider = factory().CreateInstance(None).unwrap();
        let (mut picture, mut alpha) = (HBITMAP::default(), WTS_ALPHATYPE::default());
        assert!(provider.GetThumbnail(256, &mut picture, &mut alpha).is_err());
        assert!(provider.GetThumbnail(256, std::ptr::null_mut(), &mut alpha).is_err());
    }
}
