//! The title bar's theme button: a click, or a right-click, opens the list of themes with the
//! appearance settings below it (Thai edition: there are too many themes to cycle).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_ui_egui::PdfCraftApp;

fn harness() -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_eframe(|_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app
    });
    h.run_steps(6);
    h
}

fn preference(h: &Harness<'static, PdfCraftApp>) -> String {
    format!("{:?}", h.state().theme_preference)
}

#[test]
fn preferences_gear_is_right_of_theme_and_opens_preferences() {
    let mut h = harness();
    let theme = h.get_by_label("Display theme: Use system setting").rect();
    let gear = h.get_by_label("Preferences").rect();
    assert!(gear.left() >= theme.right());
    h.get_by_label("Preferences").click();
    h.run_steps(6);
    assert!(h.query_by_label("Appearance mode").is_some());
    assert!(h.query_by_label("Light theme").is_some());
    assert!(h.query_by_label("Dark theme").is_some());
    assert_eq!(preference(&h), "System");
}

#[test]
fn a_click_lists_the_themes_and_a_right_click_does_too() {
    let mut h = harness();
    assert_eq!(preference(&h), "System", "a fresh install follows the desktop (#1248)");
    for (shown, pick, next) in
        [("Use system setting", "Light gray", "Light"), ("Light gray", "Grape", "Grape"), ("Grape", "Use system setting", "System")]
    {
        h.get_by_label(&format!("Display theme: {shown}")).click();
        h.run_steps(4);
        assert!(h.query_by_label("Appearance settings…").is_some(), "the settings are in the same menu");
        h.get_by_role_and_label(egui::accesskit::Role::RadioButton, pick).click();
        h.run_steps(4);
        assert_eq!(preference(&h), next);
        assert!(h.query_by_label("Appearance settings…").is_some(), "the menu stays open for trying another");
        h.get_by_label(&format!("Display theme: {pick}")).click();
        h.run_steps(4);
        assert!(h.query_by_label("Appearance settings…").is_none(), "the button closes it");
    }

    h.get_by_label("Display theme: Use system setting").click_secondary();
    h.run_steps(4);
    h.get_by_label("Appearance settings…").click();
    h.run_steps(10);
    assert!(h.query_by_label("Light theme").is_some(), "Preferences opens on Appearance");
}
