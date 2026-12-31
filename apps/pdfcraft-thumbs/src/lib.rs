//! First-page thumbnails of PDF files for Windows File Explorer.
//!
//! Windows has no PDF thumbnails of its own: the program that opens PDFs supplies them, and without
//! one File Explorer's Details pane and large icons show only the file type's icon. This library is
//! what the installer registers for MaewPDF's file type. Windows loads it into a separate host
//! process (`dllhost.exe`), not into File Explorer.
//!
//! `thumb` draws and holds every limit; `com` is the only place that talks to Windows, and the only
//! one with `unsafe`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(windows)]
mod com;
pub mod thumb;
