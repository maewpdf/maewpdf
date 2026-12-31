//! The library as Windows sees it. The previewer is in `preview`; the thumbnail handler is here, a
//! COM class with `IInitializeWithStream` (the file's
//! bytes, so it can run in Windows' isolated host) and `IThumbnailProvider` (the picture).
//!
//! With `preview`, the only module of the workspace's own code that may use `unsafe`: Windows calls these functions
//! with raw pointers, and there is no safe wrapper for writing a COM server. Every block says why it
//! is sound; drawing itself is in `thumb`, without any.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_OUTOFMEMORY, E_POINTER, E_UNEXPECTED, ERROR_ALREADY_INITIALIZED, S_FALSE, S_OK,
};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl, IStream, STATFLAG_NONAME, STATSTG};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithStream, IInitializeWithStream_Impl};
use windows::Win32::UI::Shell::{IThumbnailProvider, IThumbnailProvider_Impl, WTS_ALPHATYPE, WTSAT_RGB};
use windows_core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

use crate::thumb::{self, Outcome};

pub mod preview;

/// The class the installer registers (`packaging/windows/pdfcraft.wxs`).
pub const CLSID: GUID = GUID::from_u128(0xfd8d5e61_aab5_492d_8456_15cb4c05caf8);

/// Objects alive, plus drawings that outlived their time limit: the library stays loaded for them.
static IN_USE: AtomicUsize = AtomicUsize::new(0);

struct InUse;

impl InUse {
    fn new() -> Self {
        IN_USE.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        IN_USE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Runs what Windows called; a panic becomes an error, never an abort of the host.
fn guarded<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

#[implement(IInitializeWithStream, IThumbnailProvider)]
struct Provider {
    /// The file, from `Initialize` until it is drawn. A lock, as the class being registered as
    /// apartment threaded doesn't keep every host from calling on several threads.
    file: Mutex<Option<IStream>>,
    _in_use: InUse,
}

impl IInitializeWithStream_Impl for Provider_Impl {
    fn Initialize(&self, stream: Ref<IStream>, _mode: u32) -> Result<()> {
        let stream = stream.ok()?.clone();
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if file.is_some() {
            return Err(ERROR_ALREADY_INITIALIZED.into());
        }
        *file = Some(stream);
        Ok(())
    }
}

impl IThumbnailProvider_Impl for Provider_Impl {
    fn GetThumbnail(&self, side: u32, bitmap: *mut HBITMAP, alpha: *mut WTS_ALPHATYPE) -> Result<()> {
        if bitmap.is_null() || alpha.is_null() {
            return Err(E_POINTER.into());
        }
        let picture = guarded(|| {
            let stream = self.file.lock().unwrap_or_else(PoisonError::into_inner).take().ok_or(E_UNEXPECTED)?;
            match thumb::first_page_within(read_all(&stream)?, side, thumb::TIME_LIMIT) {
                Outcome::Drawn(picture) => to_bitmap(picture.width as usize, picture.height as usize, &picture.bgra),
                Outcome::NotDrawn => Err(E_FAIL.into()),
                Outcome::StillRunning => {
                    // Its thread runs this library's code until it ends: never unload under it.
                    std::mem::forget(InUse::new());
                    Err(E_FAIL.into())
                }
            }
        })?;
        // SAFETY: both checked for null above; the caller passes them as places for the results.
        unsafe {
            bitmap.write(picture);
            alpha.write(WTSAT_RGB);
        }
        Ok(())
    }
}

/// The whole file, if it is within `thumb::MAX_FILE`.
fn read_all(stream: &IStream) -> Result<Vec<u8>> {
    let mut stat = STATSTG::default();
    // SAFETY: `stat` is a valid place for the result; STATFLAG_NONAME asks for no allocated name.
    unsafe { stream.Stat(&mut stat, STATFLAG_NONAME)? };
    if stat.cbSize == 0 || stat.cbSize > thumb::MAX_FILE {
        return Err(E_FAIL.into());
    }
    let size = usize::try_from(stat.cbSize).map_err(|_| E_FAIL)?;
    let mut file = Vec::new();
    file.try_reserve_exact(size).map_err(|_| E_OUTOFMEMORY)?;
    let mut chunk = vec![0u8; 256 << 10];
    while file.len() < size {
        let mut got = 0u32;
        // SAFETY: `chunk` is writable for the length passed, and `got` receives how much was read.
        unsafe { stream.Read(chunk.as_mut_ptr().cast(), chunk.len() as u32, Some(&mut got)) }.ok()?;
        let Some(read) = chunk.get(..got as usize).filter(|r| !r.is_empty()) else { break };
        // A stream that holds more than it said is cut at what it said.
        let room = size - file.len();
        file.extend_from_slice(&read[..read.len().min(room)]);
    }
    Ok(file)
}

/// A bitmap of 32-bit pixels, given as bytes or as words, rows from the top.
fn to_bitmap<T: Copy>(width: usize, height: usize, pixels: &[T]) -> Result<HBITMAP> {
    // The bitmap below holds exactly this many bytes (32-bit rows have no padding).
    if width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(size_of_val(pixels)) {
        return Err(E_FAIL.into());
    }
    let (width, height) = (i32::try_from(width).map_err(|_| E_FAIL)?, i32::try_from(height).map_err(|_| E_FAIL)?);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative: rows from the top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: `info` describes a 32-bit bitmap without a colour table; `bits` receives its memory.
    let bitmap = unsafe { CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)? };
    if bits.is_null() {
        return Err(E_OUTOFMEMORY.into());
    }
    // SAFETY: `bits` is the new bitmap's own memory of width × height × 4 bytes, the length checked
    // above, and nothing else refers to it yet.
    unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr().cast::<u8>(), bits.cast::<u8>(), size_of_val(pixels)) };
    Ok(bitmap)
}

#[implement(IClassFactory)]
struct Factory {
    make: fn() -> IUnknown,
    _in_use: InUse,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked for null; COM passes a place for one pointer.
        unsafe { object.write(std::ptr::null_mut()) };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let object_made = (self.make)();
        // SAFETY: `iid` and `object` are valid as above; the object adds its own reference.
        unsafe { object_made.query(iid, object) }.ok()
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            IN_USE.fetch_add(1, Ordering::SeqCst);
        } else {
            IN_USE.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// Windows asks for the class here after loading the library.
///
/// # Safety
/// COM's contract: `class` and `iid` point to GUIDs and `object` to a place for one pointer. Null
/// ones are refused.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(class: *const GUID, iid: *const GUID, object: *mut *mut c_void) -> HRESULT {
    if class.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: not null, and valid by the contract above.
    unsafe {
        object.write(std::ptr::null_mut());
        let make: fn() -> IUnknown = match class.read() {
            CLSID => || Provider { file: Mutex::new(None), _in_use: InUse::new() }.into(),
            preview::CLSID => preview::make,
            _ => return CLASS_E_CLASSNOTAVAILABLE,
        };
        let factory: IUnknown = Factory { make, _in_use: InUse::new() }.into();
        factory.query(iid, object)
    }
}

/// Whether Windows may unload the library.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if IN_USE.load(Ordering::SeqCst) == 0 { S_OK } else { S_FALSE }
}

#[cfg(test)]
pub(crate) mod tests;
