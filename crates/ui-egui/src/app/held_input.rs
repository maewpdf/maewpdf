//! Thai edition: a click lands where the button went down, even after a slow frame.
//!
//! While a frame takes long, the system's events wait and reach egui together, and egui decides
//! what a press is on from where the pointer is at the end of the batch. A click on Bold with the
//! pointer moving on to Italic during the wait picked Italic (owner's report). Here a batch is
//! cut after each button event: what follows waits for the next frame, so each press and release
//! is seen with the pointer where it really was.

/// Events held back for the next frame.
#[derive(Default)]
pub(crate) struct HeldInput {
    held: Vec<egui::Event>,
    /// What the last frame was given. A pass that runs the app's logic only (eframe does when a
    /// redraw is overdue) consumes no input, and eframe gives the same events again in front of
    /// the new ones: the held ones go after them, or a release would come before its press and
    /// the button stay down for the page. Cleared once a pass consumes them ([`Self::consumed`]):
    /// a double-click's second click is the same press and release as the first, and taken for
    /// the first given again, it came after the held release, out of order, and the double-click
    /// moved the box instead of opening it (owner's report).
    passed: Vec<egui::Event>,
}

/// Whether `e` moves the pointer or presses one of its buttons.
fn pointer_event(e: &egui::Event) -> bool {
    matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } | egui::Event::PointerGone | egui::Event::Touch { .. })
}

impl HeldInput {
    /// A full pass ran on the last frame's events: none of them will be given again.
    pub(crate) fn consumed(&mut self) {
        self.passed.clear();
    }

    /// This frame's events: any given again from the last, those held from it, then the new, up
    /// to and including the first button event when pointer events follow it; the rest are held.
    /// `true`: some are held, and a frame is needed for them.
    pub(crate) fn split(&mut self, events: &mut Vec<egui::Event>) -> bool {
        let mut incoming = std::mem::take(events);
        let again = if !self.passed.is_empty() && incoming.starts_with(&self.passed) { self.passed.len() } else { 0 };
        let new = incoming.split_off(again);
        let mut all = incoming;
        all.append(&mut self.held);
        all.extend(new);
        let cut = all
            .iter()
            .position(|e| matches!(e, egui::Event::PointerButton { .. }))
            .map(|i| i + 1)
            .filter(|&i| all.get(i..).is_some_and(|rest| rest.iter().any(pointer_event)));
        if let Some(i) = cut {
            self.held = all.split_off(i);
        }
        self.passed.clone_from(&all);
        *events = all;
        !self.held.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, pos2};

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    /// Two buttons side by side; which one a frame's events click, and where the two are.
    fn frame(ctx: &egui::Context, events: Vec<Event>) -> (Option<&'static str>, Vec<egui::Rect>) {
        let mut hit = None;
        let mut rects = vec![];
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            ui.horizontal(|ui| {
                for name in ["Bold", "Italic"] {
                    let resp = ui.add_sized([60.0, 30.0], egui::Button::new(name));
                    rects.push(resp.rect);
                    if resp.clicked() {
                        hit = Some(name);
                    }
                }
            });
        })
        .drop_without_applying_deltas();
        (hit, rects)
    }

    fn clicked(ctx: &egui::Context, events: Vec<Event>) -> Option<&'static str> {
        frame(ctx, events).0
    }

    /// Where the two buttons' middles are on screen.
    fn places(ctx: &egui::Context) -> (Pos2, Pos2) {
        let _ = frame(ctx, vec![]);
        let (_, rects) = frame(ctx, vec![]);
        let at = |i: usize| rects.get(i).map_or(Pos2::ZERO, |r| r.center());
        (at(0), at(1))
    }

    /// The owner's report: clicked on Bold during a slow frame, the pointer moving on to Italic
    /// before the app looked; Bold is what was clicked.
    #[test]
    fn a_click_during_a_slow_frame_lands_where_it_was_made() {
        let ctx = egui::Context::default();
        let (bold, italic) = places(&ctx);
        let mut held = HeldInput::default();
        let mut events = vec![Event::PointerMoved(bold), button(bold, true), button(bold, false), Event::PointerMoved(italic)];
        let mut hits = vec![];
        loop {
            let more = held.split(&mut events);
            hits.extend(clicked(&ctx, std::mem::take(&mut events)));
            if !more {
                break;
            }
        }
        assert_eq!(hits, ["Bold"]);
    }

    /// Without the cut, the same events click Italic: what the test above guards against.
    #[test]
    fn egui_alone_clicks_where_the_pointer_ends_up() {
        let ctx = egui::Context::default();
        let (bold, italic) = places(&ctx);
        let hit = clicked(&ctx, vec![Event::PointerMoved(bold), button(bold, true), button(bold, false), Event::PointerMoved(italic)]);
        assert_eq!(hit, Some("Italic"), "egui clicks where the pointer ends up");
    }

    #[test]
    fn events_without_a_button_pass_in_one_frame() {
        let mut held = HeldInput::default();
        let mut events = vec![Event::PointerMoved(pos2(1.0, 1.0)), Event::PointerMoved(pos2(2.0, 2.0)), Event::Text("a".into())];
        assert!(!held.split(&mut events));
        assert_eq!(events.len(), 3);
    }

    #[test]
    fn a_button_with_only_keys_after_it_is_not_cut() {
        let mut held = HeldInput::default();
        let mut events = vec![button(pos2(1.0, 1.0), true), Event::Text("a".into())];
        assert!(!held.split(&mut events));
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn held_events_come_first_next_frame() {
        let mut held = HeldInput::default();
        let (a, b) = (pos2(1.0, 1.0), pos2(9.0, 9.0));
        let mut events = vec![button(a, true), button(a, false), Event::PointerMoved(b)];
        assert!(held.split(&mut events));
        assert_eq!(events, vec![button(a, true)]);
        let mut next = vec![Event::PointerMoved(pos2(5.0, 5.0))];
        assert!(held.split(&mut next));
        assert_eq!(next, vec![button(a, false)]);
        let mut last = vec![];
        assert!(!held.split(&mut last));
        assert_eq!(last, vec![Event::PointerMoved(b), Event::PointerMoved(pos2(5.0, 5.0))]);
    }

    /// eframe ran the app's logic only (a redraw was overdue), so the frame's events come again,
    /// in front of the new ones: the press stays before its release (in the installed app the
    /// release came first, the button stayed down, and clicks on the page did nothing).
    #[test]
    fn events_given_again_keep_their_place_before_the_held_ones() {
        let mut held = HeldInput::default();
        let (a, b) = (pos2(1.0, 1.0), pos2(9.0, 9.0));
        let mut events = vec![Event::PointerMoved(a), button(a, true), button(a, false), Event::PointerMoved(b)];
        assert!(held.split(&mut events));
        let first = events.clone();
        assert_eq!(first, vec![Event::PointerMoved(a), button(a, true)]);
        // Not consumed: given again, twice.
        for _ in 0..2 {
            let mut again = first.clone();
            assert!(held.split(&mut again));
            assert_eq!(again, first);
        }
        let mut next = vec![];
        assert!(held.split(&mut next));
        assert_eq!(next, vec![button(a, false)]);
        let mut last = vec![];
        assert!(!held.split(&mut last));
        assert_eq!(last, vec![Event::PointerMoved(b)]);
    }

    /// A double-click: its first click in one frame, the release held, and its second click,
    /// the same events, coming in the next: every press and release reaches egui in the order
    /// made (the second click was taken for the first given again, and its press came after the
    /// held release).
    #[test]
    fn a_double_click_keeps_its_order() {
        let mut held = HeldInput::default();
        let a = pos2(1.0, 1.0);
        let click = || vec![button(a, true), button(a, false)];
        let mut seen = vec![];
        let mut events = click();
        held.split(&mut events);
        seen.append(&mut events);
        held.consumed();
        let mut events = click();
        loop {
            let more = held.split(&mut events);
            seen.append(&mut events);
            held.consumed();
            if !more {
                break;
            }
        }
        assert_eq!(seen, vec![button(a, true), button(a, false), button(a, true), button(a, false)]);
    }

    /// The same press given in a later frame, not again, is new input.
    #[test]
    fn a_press_after_an_empty_frame_is_new() {
        let mut held = HeldInput::default();
        let a = pos2(1.0, 1.0);
        let mut events = vec![button(a, true)];
        assert!(!held.split(&mut events));
        let mut empty = vec![];
        assert!(!held.split(&mut empty));
        let mut again = vec![button(a, true)];
        assert!(!held.split(&mut again));
        assert_eq!(again, vec![button(a, true)]);
    }
}
