//! PDF files in Windows File Explorer: first-page thumbnails, and the Preview pane's previewer.
//!
//! Windows has neither of its own for PDFs: the program that opens them supplies both, and without
//! one File Explorer's Details pane and large icons show only the file type's icon. This library is
//! what the installer registers for MaewPDF's file type. Windows loads it into a separate host
//! process (`dllhost.exe` for thumbnails, `prevhost.exe` for the previewer), not into File Explorer.
//!
//! `thumb` and `preview` draw and hold every limit; `com` is the only place that talks to Windows, and
//! the only one with `unsafe`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(windows)]
mod com;
pub mod preview;
pub mod thumb;
