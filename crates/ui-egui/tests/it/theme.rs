//! Theme preferences stay in sync across both menus, OS changes and saved settings.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_ui_egui::PdfCraftApp;
use pdfcraft_ui_egui::theme::{ThemeKind, ThemePreference, Tokens};

fn harness() -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 800.0)).build_eframe(|_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app
    });
    h.input_mut().system_theme = Some(egui::Theme::Dark);
    h.run_steps(4);
    h
}

fn assert_theme(h: &Harness<'static, PdfCraftApp>, preference: ThemePreference, kind: ThemeKind) {
    assert_eq!(h.state().theme_preference, preference);
    assert_eq!(h.state().theme, kind);
    assert_eq!(Tokens::get(&h.ctx).kind, kind);
    assert_eq!(h.ctx.global_style().visuals.dark_mode, kind.dark());
    assert_eq!(h.ctx.options(|o| o.theme_preference), egui::ThemePreference::System);
    for branch in [egui::Theme::Light, egui::Theme::Dark] {
        let style = h.ctx.style_of(branch);
        assert_eq!(style.visuals.dark_mode, kind.dark());
        assert_eq!(style.visuals.panel_fill, Tokens::for_kind(kind).panel);
    }
}

/// The title bar's theme button names the theme and opens the list of them; Esc puts it away.
fn pick_from_toolbar(h: &mut Harness<'static, PdfCraftApp>, shown: &str, pick: &str) {
    h.get_by_label(&format!("Display theme: {shown}")).click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::RadioButton, pick).click();
    h.run_steps(3);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Appearance settings…").is_none());
}

fn open_view_menu(h: &mut Harness<'static, PdfCraftApp>) {
    crate::support::open_menu(h, "View");
    assert!(h.query_by_label("Switch light / dark theme").is_none());
    crate::support::menu_row(h, "Display theme").hover();
    h.run_steps(3);
    for choice in ["Use system setting", "Light gray", "Dark gray"] {
        h.get_by_label(choice);
    }
}

/// A fresh install follows the desktop's appearance (#1248): dark on a dark desktop, light where
/// the desktop says nothing; a saved choice still wins.
#[test]
fn a_fresh_install_follows_the_system_theme() {
    let h = harness();
    assert_theme(&h, ThemePreference::System, ThemeKind::Dark);
    let mut quiet = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).build_eframe(|_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app
    });
    quiet.run_steps(4);
    assert_theme(&quiet, ThemePreference::System, ThemeKind::Light);
    let mut app = PdfCraftApp::new();
    app.restore(r#"{"theme":"Light"}"#);
    assert_eq!(app.theme_preference, ThemePreference::Light, "a saved choice wins over the default");
}

#[test]
fn toolbar_and_view_menu_share_three_state_preferences() {
    let mut h = harness();
    // Fresh, on a dark desktop: System, shown dark. An explicit light wins even on a dark desktop,
    // including egui's popup style.
    assert_theme(&h, ThemePreference::System, ThemeKind::Dark);
    pick_from_toolbar(&mut h, "Use system setting", "Light gray");
    assert_theme(&h, ThemePreference::Light, ThemeKind::Light);
    pick_from_toolbar(&mut h, "Light gray", "Dark gray");
    assert_theme(&h, ThemePreference::Dark, ThemeKind::Dark);
    pick_from_toolbar(&mut h, "Dark gray", "Use system setting");
    assert_theme(&h, ThemePreference::System, ThemeKind::Dark);

    open_view_menu(&mut h);
    h.get_by_label("Light gray").click();
    h.run_steps(3);
    assert_theme(&h, ThemePreference::Light, ThemeKind::Light);
    pick_from_toolbar(&mut h, "Light gray", "Dark gray");
    assert_theme(&h, ThemePreference::Dark, ThemeKind::Dark);

    open_view_menu(&mut h);
    h.get_by_label("Use system setting").click();
    h.run_steps(3);
    assert_theme(&h, ThemePreference::System, ThemeKind::Dark);
    h.input_mut().system_theme = Some(egui::Theme::Light);
    h.run_steps(3);
    assert_theme(&h, ThemePreference::System, ThemeKind::Light);
    pick_from_toolbar(&mut h, "Use system setting", "Dark gray");
    // A manual choice exits system mode and survives subsequent OS changes.
    h.input_mut().system_theme = Some(egui::Theme::Dark);
    h.run_steps(2);
    h.input_mut().system_theme = Some(egui::Theme::Light);
    h.run_steps(2);
    assert_theme(&h, ThemePreference::Dark, ThemeKind::Dark);
}

#[test]
fn saved_preferences_restore_with_legacy_light_dark_settings() {
    for (value, preference) in [("light", ThemePreference::Light), ("dark", ThemePreference::Dark), ("system", ThemePreference::System)] {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.set_option("theme", value).unwrap();
        let saved = app.persist();
        let mut restored = PdfCraftApp::new();
        restored.set_option("language", "en").unwrap();
        restored.restore(&saved);
        assert_eq!(restored.theme_preference, preference);
    }
    for choice in &pdfcraft_ui_egui::theme::THEME_CHOICES {
        let mut app = PdfCraftApp::new();
        assert!(app.execute(choice.command), "{}", choice.command);
        assert_eq!(app.theme_preference, choice.preference);
        app.set_option("theme", "system").unwrap();
        app.set_option("theme", choice.option).unwrap();
        let mut restored = PdfCraftApp::new();
        restored.restore(&app.persist());
        assert_eq!(restored.theme_preference, choice.preference);
    }
    let mut app = PdfCraftApp::new();
    app.set_option("language", "en").unwrap();
    app.restore(r#"{"theme":"Dark"}"#);
    assert_eq!(app.theme_preference, ThemePreference::Dark);
    assert_eq!(app.theme, ThemeKind::Dark);
    app.restore(r#"{"theme":"Light"}"#);
    assert_eq!(app.theme_preference, ThemePreference::Light);
    assert_eq!(app.theme, ThemeKind::Light);
    app.restore(r#"{"theme":"System"}"#);
    app.restore(r#"{"theme":"Purple"}"#);
    assert_eq!(app.theme_preference, ThemePreference::System);
}

#[test]
fn commands_and_options_apply_before_the_first_frame() {
    let mut app = PdfCraftApp::new();
    app.set_option("language", "en").unwrap();
    app.run_command("view.theme.dark");
    assert_eq!(app.theme_preference, ThemePreference::Dark);
    assert_eq!(app.theme, ThemeKind::Dark);
    app.run_command("view.theme.system");
    assert_eq!(app.theme_preference, ThemePreference::System);
    assert_eq!(app.theme, ThemeKind::Light);
    // The existing palette/control toggle also goes through the preference setter.
    app.run_command("view.theme");
    assert_eq!(app.theme_preference, ThemePreference::Dark);
    assert_eq!(app.theme, ThemeKind::Dark);
    app.run_command("view.theme.light");
    app.set_option("theme", "dark").unwrap();
    assert!(app.set_option("theme", "purple").unwrap_err().contains("light, dark, or system"));
    assert_eq!(app.theme_preference, ThemePreference::Dark);
    assert_eq!(app.theme, ThemeKind::Dark);
}

#[test]
fn restored_system_tracks_native_input_without_rewriting_saved_preference() {
    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 800.0)).build_eframe(|_cc| {
        let mut app = PdfCraftApp::new();
        app.set_option("language", "en").unwrap();
        app.restore(r#"{"theme":"System"}"#);
        app
    });
    for (input, expected) in [
        (Some(egui::Theme::Dark), ThemeKind::Dark),
        (Some(egui::Theme::Light), ThemeKind::Light),
        (None, ThemeKind::Light),
        (Some(egui::Theme::Dark), ThemeKind::Dark),
    ] {
        h.input_mut().system_theme = input;
        h.run_steps(3);
        assert_theme(&h, ThemePreference::System, expected);
        assert_eq!(serde_json::from_str::<serde_json::Value>(&h.state().persist()).unwrap()["theme"], "System");
    }
    for (manual, expected) in [(ThemePreference::Light, ThemeKind::Light), (ThemePreference::Dark, ThemeKind::Dark)] {
        h.state_mut().set_theme_preference(manual);
        for input in [Some(egui::Theme::Dark), Some(egui::Theme::Light), None] {
            h.input_mut().system_theme = input;
            h.run_steps(3);
            assert_theme(&h, manual, expected);
        }
    }
}

#[test]
fn unknown_system_uses_light_after_a_manual_dark_choice() {
    let mut app = PdfCraftApp::new();
    app.set_theme_preference(ThemePreference::Dark);
    app.set_theme_preference(ThemePreference::System);
    assert_eq!(app.theme, ThemeKind::Light);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&app.persist()).unwrap()["theme"], "System");
}

#[test]
fn native_appearance_remains_inherited_for_every_saved_choice() {
    #[derive(Clone)]
    struct NativeCommands(std::sync::Arc<std::sync::Mutex<Vec<egui::SystemTheme>>>);
    impl egui::Plugin for NativeCommands {
        fn debug_name(&self) -> &'static str {
            "theme-command-proof"
        }
        fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
            for command in output.viewport_output.values().flat_map(|v| &v.commands) {
                if let egui::ViewportCommand::SetTheme(theme) = command {
                    self.0.lock().unwrap().push(*theme);
                }
            }
        }
    }
    for preference in [ThemePreference::System, ThemePreference::Light, ThemePreference::Dark] {
        let commands = NativeCommands(Default::default());
        let observed = commands.clone();
        let mut h = Harness::builder().with_size(egui::vec2(1100.0, 800.0)).build_eframe(move |cc| {
            cc.egui_ctx.add_plugin(commands);
            let mut app = PdfCraftApp::new();
            app.set_option("language", "en").unwrap();
            app.set_theme_preference(preference);
            app
        });
        h.input_mut().system_theme = Some(egui::Theme::Light);
        h.run_steps(3);
        h.input_mut().system_theme = Some(egui::Theme::Dark);
        h.run_steps(3);
        // Observe the actual app's startup and later viewport output. This proves
        // native window intent, not operating-system ThemeChanged delivery.
        let commands = observed.0.lock().unwrap();
        assert!(!commands.is_empty());
        assert!(commands.iter().all(|theme| *theme == egui::SystemTheme::SystemDefault), "{commands:?}");
        assert_eq!(h.ctx.options(|o| o.theme_preference), egui::ThemePreference::System);
    }
}

/// Preferences ▸ Appearance: a theme card is a manual choice that the mode combo box shows and
/// OS changes leave alone; Use system setting afterwards follows the OS again.
#[test]
fn preferences_theme_cards_and_use_system_setting_stay_in_sync() {
    use egui::accesskit::Role;
    fn mode_shown(h: &Harness<'static, PdfCraftApp>) -> String {
        let combo =
            h.get_by(|n| n.role() == Role::ComboBox && n.value().is_some_and(|v| ["Use system setting", "Light", "Dark"].contains(&v.as_str())));
        combo.value().unwrap_or_default()
    }
    let mut h = harness();
    h.get_by_label("Display theme: Use system setting").click_secondary();
    h.run_steps(4);
    h.get_by_label("Appearance settings…").click();
    h.run_steps(10);
    // A fresh install follows the OS (#1248), which is dark here.
    assert_theme(&h, ThemePreference::System, ThemeKind::Dark);
    assert_eq!(mode_shown(&h), "Use system setting");

    // The OS is dark: the Dark card picks Dark, and the combo box says so.
    // The cards sit below the fold of the Preferences scroll area at this window size.
    h.get_by_label("Dark theme").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Dark theme").click();
    h.run_steps(3);
    assert_theme(&h, ThemePreference::Dark, ThemeKind::Dark);
    assert_eq!(mode_shown(&h), "Dark");
    // The Light card itself, not its radio row, picks Light, and a dark OS doesn't undo it.
    h.get_by_label("Light theme").click();
    h.run_steps(3);
    h.input_mut().system_theme = Some(egui::Theme::Light);
    h.run_steps(2);
    h.input_mut().system_theme = Some(egui::Theme::Dark);
    h.run_steps(2);
    assert_theme(&h, ThemePreference::Light, ThemeKind::Light);
    assert_eq!(mode_shown(&h), "Light");

    // Use system setting follows the OS both ways after a card choice.
    h.get_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Light")).scroll_to_me();
    h.run_steps(3);
    h.get_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Light")).click();
    h.run_steps(3);
    // Motion has a "Use system setting" radio of its own; this is the combo box's item.
    h.get_by_role_and_label(Role::Button, "Use system setting").click();
    h.run_steps(3);
    assert_theme(&h, ThemePreference::System, ThemeKind::Dark);
    assert_eq!(mode_shown(&h), "Use system setting");
    h.input_mut().system_theme = Some(egui::Theme::Light);
    h.run_steps(3);
    assert_theme(&h, ThemePreference::System, ThemeKind::Light);
    // Only the Light card is marked Active while the OS is light.
    assert_eq!(h.query_all_by_label("Active").count(), 1);

    // A card click leaves system mode again.
    h.get_by_label("Dark theme").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Dark theme").click();
    h.run_steps(3);
    assert_theme(&h, ThemePreference::Dark, ThemeKind::Dark);
    assert_eq!(mode_shown(&h), "Dark");
}

/// Every coloured theme reaches the whole interface from its card, its base style light or dark
/// as its surfaces are, and the light/dark switch leaves it for the other side.
#[test]
fn a_coloured_theme_is_picked_from_its_card() {
    for (title, preference, kind) in
        [("Amber cream", ThemePreference::Cream, ThemeKind::Cream), ("Midnight blue", ThemePreference::Midnight, ThemeKind::Midnight)]
    {
        let mut h = harness();
        h.state_mut().run_command("app.preferences");
        h.run_steps(10);
        h.get_by_label(title).scroll_to_me();
        h.run_steps(3);
        h.get_by_label(title).click();
        h.run_steps(3);
        assert_theme(&h, preference, kind);
        assert_eq!(h.query_all_by_label("Active").count(), 1);
        h.state_mut().run_command("view.theme");
        assert_eq!(h.state().theme, if kind.dark() { ThemeKind::Light } else { ThemeKind::Dark });
    }
}

/// The cat pattern is one choice for all the coloured themes, in the theme button's list and in
/// View > Display theme's command, and Light and Dark are there without it.
#[test]
fn the_cat_pattern_is_turned_off_from_the_theme_list() {
    let mut h = harness();
    pick_from_toolbar(&mut h, "Use system setting", "Ginger cat");
    assert_theme(&h, ThemePreference::Ginger, ThemeKind::Ginger);
    assert!(h.state().cat_pattern);
    h.get_by_label("Display theme: Ginger cat").click();
    h.run_steps(3);
    h.get_by_label("Cat pattern in the coloured themes").click();
    h.run_steps(3);
    assert!(!h.state().cat_pattern);
    h.get_by_label("Cat pattern in the coloured themes");
    assert_theme(&h, ThemePreference::Ginger, ThemeKind::Ginger);
    h.state_mut().run_command("view.cat_pattern");
    assert!(h.state().cat_pattern);
}

/// The list of themes stays open while one after another is tried; a click elsewhere closes it.
#[test]
fn the_theme_list_stays_open_until_a_click_elsewhere() {
    use egui::accesskit::Role::RadioButton;
    let mut h = harness();
    h.get_by_label("Display theme: Use system setting").click();
    h.run_steps(3);
    for (pick, preference, kind) in
        [("Ginger cat", ThemePreference::Ginger, ThemeKind::Ginger), ("Dark gray", ThemePreference::Dark, ThemeKind::Dark)]
    {
        h.get_by_role_and_label(RadioButton, pick).click();
        h.run_steps(3);
        assert_theme(&h, preference, kind);
        h.get_by_role_and_label(RadioButton, pick);
    }
    let outside = egui::pos2(500.0, 780.0);
    h.hover_at(outside);
    h.run_steps(1);
    h.drag_at(outside);
    h.run_steps(1);
    h.drop_at(outside);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(RadioButton, "Dark gray").is_none());
    assert_theme(&h, ThemePreference::Dark, ThemeKind::Dark);
}

/// In a low window the list of themes scrolls, and the choices below it stay on screen.
#[test]
fn the_theme_list_fits_a_low_window() {
    let mut h = harness();
    h.set_size(egui::vec2(1100.0, 460.0));
    h.run_steps(4);
    h.get_by_label("Display theme: Use system setting").click();
    h.run_steps(4);
    for label in ["Cat pattern in the coloured themes", "Appearance settings…"] {
        let rect = h.get_by_label(label).rect();
        assert!(rect.top() >= 0.0 && rect.bottom() <= 460.0, "{label}: {rect:?}");
    }
}
