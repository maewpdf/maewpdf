use std::sync::Arc;
use std::time::Duration;

use pdfcraft_cos::{Document, NewEncryption, SaveOptions, write_full};
use pdfcraft_crypt::Algorithm;
use pdfcraft_testkit::Pdf;

use super::{MAX_SIDE, Outcome, first_page, first_page_within, within};

/// One page of `w` × `h` points, its left half red.
pub(crate) fn pdf(w: u32, h: u32, page_extra: &str) -> Vec<u8> {
    Pdf::new()
        .obj("<< /Type /Catalog /Pages 2 0 R >>")
        .obj("<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
        .obj(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents 4 0 R {page_extra} >>"))
        .stream("", format!("1 0 0 rg 0 0 {} {h} re f", w / 2))
        .build()
}

fn pixel(t: &super::Thumbnail, x: u32, y: u32) -> [u8; 4] {
    let at = (y * t.width + x) as usize * 4;
    t.bgra[at..at + 4].try_into().unwrap()
}

#[test]
fn the_first_page_fits_the_size_asked_for_in_windows_colour_order() {
    let t = first_page(pdf(200, 400, ""), 256).unwrap();
    assert_eq!((t.width, t.height), (128, 256));
    assert_eq!(t.bgra.len(), 128 * 256 * 4);
    assert_eq!(pixel(&t, 20, 100), [0, 0, 255, 255], "red, as blue-green-red");
    assert_eq!(pixel(&t, 100, 100), [255, 255, 255, 255], "blank paper is opaque white");
    assert_eq!(pixel(&t, 127, 255), [0xC4, 0xC4, 0xC4, 255], "the page's edge");
}

#[test]
fn a_turned_page_is_shown_turned() {
    let t = first_page(pdf(200, 400, "/Rotate 90"), 256).unwrap();
    assert_eq!((t.width, t.height), (256, 128));
}

#[test]
fn sizes_stay_within_their_limits() {
    for asked in [0, 1, 96, 100_000, u32::MAX] {
        let t = first_page(pdf(300, 200, ""), asked).unwrap();
        assert!(t.width <= MAX_SIDE && t.height <= MAX_SIDE && t.width >= 15, "{asked}: {}x{}", t.width, t.height);
    }
    // A page hundreds of times longer than it is wide still has a picture.
    let t = first_page(pdf(14_000, 20, ""), 256).unwrap();
    assert!(t.width == 256 && t.height >= 1, "{}x{}", t.width, t.height);
}

#[test]
fn files_that_cannot_be_drawn_have_no_thumbnail() {
    let good = pdf(200, 400, "");
    for (what, bytes) in
        [("empty", Vec::new()), ("not a PDF", b"hello".repeat(500)), ("only the start", good[..60].to_vec()), ("no page size", pdf(0, 0, ""))]
    {
        // A page without a usable box may fall back to a standard size; it must only not crash.
        let t = first_page(bytes, 256);
        assert!(what == "no page size" || t.is_none(), "{what}");
    }
    let no_pages = Pdf::new().obj("<< /Type /Catalog /Pages 2 0 R >>").obj("<< /Type /Pages /Kids [] /Count 0 >>").build();
    assert_eq!(first_page(no_pages, 256), None);
}

#[test]
fn damage_anywhere_in_the_file_never_panics() {
    let good = pdf(200, 400, "");
    for at in (0..good.len()).step_by(7) {
        let mut bad = good.clone();
        bad[at] ^= 0x55;
        let _ = first_page(bad, 32);
        let _ = first_page(good[..at].to_vec(), 32);
    }
}

#[test]
fn drawing_is_given_up_when_the_time_runs_out() {
    assert!(matches!(first_page_within(pdf(200, 400, ""), 64, Duration::from_secs(60)), Outcome::Drawn(_)));
    let slow = within(Duration::from_millis(20), || {
        std::thread::sleep(Duration::from_millis(400));
        None
    });
    assert_eq!(slow, Outcome::StillRunning);
    assert_eq!(within(Duration::from_secs(60), || panic!("a bug in drawing")), Outcome::NotDrawn);
}

#[test]
fn a_file_that_asks_for_a_password_keeps_its_icon() {
    assert_eq!(first_page(locked("secret"), 256), None);
    // One that only limits what may be done with it opens without asking, so it has a picture.
    assert!(first_page(locked(""), 256).is_some());
}

/// A page that opens with `user_password` (none asked for when it is empty).
pub(crate) fn locked(user_password: &str) -> Vec<u8> {
    let mut doc = Document::open(Arc::new(pdf(200, 400, ""))).unwrap();
    doc.set_encryption(&NewEncryption {
        algorithm: Algorithm::Aes256,
        user_password,
        owner_password: "owner",
        permissions: -1,
        encrypt_metadata: true,
        seed: [9; 32],
    })
    .unwrap();
    write_full(&doc, &SaveOptions::default()).unwrap()
}
