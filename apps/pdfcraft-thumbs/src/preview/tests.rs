use std::sync::mpsc::channel;
use std::time::Duration;

use super::{Event, Key, Look, MAX_PIXELS, Picture, Trouble, View, start};
use crate::thumb::tests::{locked, pdf};

const LOOK: Look = Look { dark: false, thai: true, dpi: 96 };

/// Ten A4 pages in a 614 × 800 pane: 600 beside the bar, 576 for the page.
fn ten() -> View {
    let mut v = View::new(LOOK);
    v.resize(614, 800);
    v.take(Event::Opened(vec![(595.0, 842.0); 10]));
    v
}

fn page_width(v: &View) -> i32 {
    let area = v.page_box(0).unwrap();
    area[2] - area[0]
}

#[test]
fn pages_fill_the_width_and_scroll_from_the_first_to_the_last() {
    let mut v = ten();
    assert_eq!(page_width(&v), 576);
    assert!(v.bars().0.is_none() && v.bars().1.unwrap().thumb[1] == 0);
    v.wheel(-1.0, false, false, (10, 10));
    assert_eq!(v.scroll.1, 120.0);
    v.wheel(5.0, false, false, (10, 10));
    assert_eq!(v.scroll.1, 0.0, "no further than the top");
    v.key(Key::End);
    assert_eq!(v.bars().1.unwrap().thumb[3], 800);
    assert_eq!(v.in_sight().end, 10);
    v.key(Key::Home);
    assert_eq!(v.in_sight().start, 0);
}

#[test]
fn one_wide_page_does_not_make_the_others_small() {
    let mut v = View::new(LOOK);
    v.resize(614, 800);
    let mut sizes = vec![(595.0, 842.0); 9];
    sizes.insert(2, (842.0, 595.0));
    v.take(Event::Opened(sizes));
    let area = v.page_box(0).unwrap();
    assert!((area[0] - 12).abs() <= 1 && (area[2] - 588).abs() <= 1, "{area:?}");
    assert!(v.bars().0.is_some(), "the wide one is reached by scrolling across");
    let mut v = View::new(LOOK);
    v.resize(614, 800);
    v.take(Event::Opened(vec![(595.0, 842.0), (595.0, 842.0), (612.0, 792.0)]));
    assert!(v.bars().0.is_none(), "about the same width: all fit");
}

#[test]
fn zooming_keeps_what_is_under_the_pointer() {
    let mut v = ten();
    v.wheel(-12.0, false, false, (0, 0));
    let at = (300, 500);
    let before = v.anchor((300.0, 500.0)).unwrap();
    v.wheel(2.0, false, true, at);
    let after = v.anchor((300.0, 500.0)).unwrap();
    assert_eq!(before.0, after.0);
    assert!((before.2 - after.2).abs() < 0.005, "{before:?} {after:?}");
    assert!(v.bars().0.is_some(), "wider than the pane: it scrolls across too");
    v.key(Key::Fit);
    assert_eq!(page_width(&v), 576);
    assert!(v.bars().0.is_none());
}

#[test]
fn zoom_has_limits_and_a_page_is_never_drawn_too_large() {
    let mut v = ten();
    v.wheel(1000.0, false, true, (5, 5));
    assert!((v.scale / v.real() - 5.0).abs() < 1e-6);
    let list = v.wanted().unwrap();
    for (_, scale) in list {
        let pixels = 595.0 * 842.0 * f64::from(scale).powi(2);
        assert!(pixels <= MAX_PIXELS * 1.001, "{pixels}");
    }
    for _ in 0..3 {
        v.wheel(-1000.0, false, true, (5, 5));
    }
    assert!((v.scale / v.real() - 0.1).abs() < 1e-6);
    v.wheel(f64::NAN, false, true, (5, 5));
    assert!(v.scale.is_finite());
}

#[test]
fn the_page_in_sight_is_asked_for_first_and_only_once() {
    let mut v = ten();
    v.key(Key::PageDown);
    v.key(Key::PageDown);
    v.key(Key::PageDown);
    let sight = v.in_sight();
    let list = v.wanted().unwrap();
    assert_eq!(list[0].0, sight.start);
    assert!(list.iter().any(|p| p.0 == sight.end) && list.len() <= 5);
    assert_eq!(v.wanted(), None, "already asked");
    for &(page, scale) in &list {
        v.take(Event::Page { page, scale, picture: Some(Picture { width: 1, height: 1, pixels: vec![0xFF_0000] }) });
    }
    assert_eq!(v.wanted(), None, "nothing left to draw");
    v.key(Key::End);
    v.wanted();
    assert!(v.drawn.len() <= 4 && !v.drawn.contains_key(&sight.start), "pages far away are let go");
}

#[test]
fn the_bar_over_the_pages_zooms_and_the_page_can_be_dragged() {
    let mut v = ten();
    let press = |v: &mut View, i: usize| {
        let area = v.tools().unwrap().1[i].0;
        v.press((area[0] + 4, area[1] + 4));
        v.release();
    };
    press(&mut v, 3);
    assert!(page_width(&v) > 576);
    press(&mut v, 4);
    assert_eq!(page_width(&v), 576);
    press(&mut v, 1);
    assert!(page_width(&v) < 576);
    press(&mut v, 0);
    assert!(v.held.is_none(), "the page number is not the page");
    v.press((300, 300));
    assert!(v.point(Some((300, 200))));
    v.release();
    assert_eq!(v.scroll.1, 100.0);
    v.point(Some((300, 100)));
    assert_eq!(v.scroll.1, 100.0, "let go");
}

#[test]
fn the_scroll_bar_follows_its_thumb_and_pages_beside_it() {
    let mut v = ten();
    let thumb = v.bars().1.unwrap().thumb;
    v.press((607, thumb[1] + 5));
    v.point(Some((607, 5000)));
    v.release();
    assert_eq!(v.bars().1.unwrap().thumb[3], 800, "dragged to the end");
    v.press((607, 2));
    v.release();
    assert_eq!(v.in_sight().end, 10);
    assert!(v.bars().1.unwrap().thumb[3] < 800, "one screen up");
    v.wheel(5.0, false, true, (0, 0));
    let across = v.bars().0.unwrap();
    v.press((across.thumb[0] + 2, across.track[1] + 5));
    v.point(Some((5000, across.track[1] + 5)));
    v.release();
    assert_eq!(v.bars().0.unwrap().thumb[2], 600);
}

#[test]
fn panes_of_any_size_can_be_painted() {
    for (w, h) in [(0, 0), (1, 1), (40, 900), (160, 160), (300, 60), (2500, 1400), (-5, -5)] {
        for event in [None, Some(Trouble::Password), Some(Trouble::Damaged), Some(Trouble::TooLarge)] {
            let mut v = View::new(LOOK);
            v.resize(w, h);
            v.take(event.map_or(Event::Opened(vec![(595.0, 842.0), (14_000.0, 3.0), (1.0, 14_000.0)]), Event::Failed));
            for key in [Key::PageDown, Key::End, Key::ZoomIn, Key::ZoomOut, Key::Fit, Key::Left, Key::Right, Key::Up, Key::Down, Key::PageUp] {
                v.key(key);
                v.wanted();
            }
            for at in [(0, 0), (w - 2, 5), (w / 2, h - 30), (5, h - 2)] {
                v.press(at);
                v.point(Some((i32::MAX, i32::MIN)));
                v.release();
            }
            let (width, height) = (w.max(0) as usize, h.max(0) as usize);
            assert_eq!(v.paint(width, height).0.pixels.len(), width * height);
        }
    }
}

#[test]
fn a_locked_file_says_so_beside_the_cat_in_both_languages() {
    for (thai, title) in [(true, "ไฟล์นี้ล็อกไว้ด้วยรหัสผ่าน"), (false, "This file is locked with a password")]
    {
        let mut v = View::new(Look { thai, ..LOOK });
        v.resize(700, 760);
        v.take(Event::Failed(Trouble::Password));
        let (picture, lines) = v.paint(700, 760);
        assert_eq!(lines[0].runs[0].text, title);
        assert!(lines.iter().any(|l| l.runs.iter().any(|r| r.text == "MaewPDF")));
        assert!(picture.pixels.contains(&0xF5_9E1B), "the amber padlock");
        assert!(v.bars().1.is_none() && v.wanted().is_none());
    }
}

/// What the drawing thread tells about a file, with its pages drawn at one scale.
fn told(file: Vec<u8>) -> Vec<Event> {
    let (tell, news) = channel();
    let want = start(file, move |e| tell.send(e).unwrap()).unwrap();
    let mut out = vec![news.recv_timeout(Duration::from_secs(60)).unwrap()];
    if matches!(out[0], Event::Opened(_)) {
        want.send(vec![(0, 0.5)]).unwrap();
        out.push(news.recv_timeout(Duration::from_secs(60)).unwrap());
    }
    drop(want);
    assert!(news.recv_timeout(Duration::from_secs(60)).is_err(), "the thread ends");
    out
}

#[test]
fn the_drawing_thread_opens_draws_and_ends() {
    let news = told(pdf(200, 400, ""));
    assert!(matches!(&news[0], Event::Opened(s) if *s == [(200.0, 400.0)]));
    let Event::Page { page: 0, picture: Some(p), .. } = &news[1] else { panic!("{news:?}") };
    assert_eq!((p.width, p.height), (100, 200));
    assert_eq!((p.pixels[50 * 100 + 10], p.pixels[50 * 100 + 90]), (0xFF_0000, 0xFF_FFFF));
}

#[test]
fn a_locked_file_is_told_from_a_damaged_one() {
    assert!(matches!(told(locked("secret"))[0], Event::Failed(Trouble::Password)));
    assert!(matches!(told(locked(""))[0], Event::Opened(_)));
    for bad in [Vec::new(), b"hello".repeat(500), pdf(200, 400, "")[..60].to_vec()] {
        assert!(matches!(told(bad)[0], Event::Failed(Trouble::Damaged)));
    }
}
