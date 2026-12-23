//! Thai edition: the size and colour of the cursors over the window, from Preferences ▸ Appearance.
//! As it comes both follow Windows and the cursors are Windows' own; with a size or a colour the
//! user sets, `app::crosshair` draws every one of them (the owner's request, 2026-12-23).

use egui::{Color32, CursorIcon};

/// The colour of Windows' own cursors: Settings ▸ Accessibility ▸ Mouse pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SystemColour {
    /// Windows' usual white arrow; its I-beam and crosshair are lost on paper, so ours are black.
    #[default]
    White,
    /// Black, or the inverted cursor, which is black on paper.
    Black,
    Custom([u8; 3]),
}

impl SystemColour {
    /// From `CursorType` and `CursorColor` (a `COLORREF`, `0x00BBGGRR`) under
    /// `HKCU\Software\Microsoft\Accessibility`. A colour once picked stays there after white or
    /// black is chosen again, so the type decides.
    pub fn from_registry(kind: Option<u32>, colour: Option<u32>) -> Self {
        match (kind, colour) {
            (None | Some(0), _) => Self::White,
            (Some(1 | 2), _) => Self::Black,
            (Some(_), Some(colour)) => {
                let [r, g, b, _] = colour.to_le_bytes();
                Self::Custom([r, g, b])
            }
            (Some(_), None) => Self::White,
        }
    }

    fn of(self, icon: CursorIcon) -> [u8; 3] {
        match self {
            Self::Custom(colour) => colour,
            Self::White if !matches!(icon, CursorIcon::Text | CursorIcon::Crosshair) => [255; 3],
            Self::White | Self::Black => [0; 3],
        }
    }
}

/// The bar above the pages that tells someone who updates that the cursor can be set. The editing
/// tips say so too, but come up only once, long ago for them; a new user sees it there instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorNews {
    #[default]
    Due,
    /// Showing, until it is closed or a cursor is set; the next launch doesn't show it again.
    Open,
    Seen,
}

/// Preferences ▸ Appearance ▸ Cursor in MaewPDF.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct CursorStyle {
    /// Percent of the usual size; `None` follows Windows' cursor size.
    pub percent: Option<u16>,
    /// The cursor's colour; `None` follows Windows' cursor colour.
    pub colour: Option<[u8; 3]>,
}

impl CursorStyle {
    pub const MIN_PERCENT: u16 = 50;
    pub const MAX_PERCENT: u16 = 400;

    /// The colours Preferences offers beside a colour of the user's own, with their labels.
    pub const COLOURS: [([u8; 3], &'static str); 5] =
        [([0, 0, 0], "Black"), ([0xD9, 0x2D, 0x20], "Red"), ([0x1B, 0x63, 0xE0], "Blue"), ([0xE8, 0x59, 0x0C], "Orange"), ([255, 255, 255], "White")];

    /// `percent` within what can be chosen (a settings file can hold anything).
    pub fn in_range(self) -> Self {
        Self { percent: self.percent.map(|p| p.clamp(Self::MIN_PERCENT, Self::MAX_PERCENT)), ..self }
    }

    /// The size the user set, as a factor of the usual one.
    pub fn own_scale(self) -> Option<f32> {
        self.in_range().percent.map(|p| f32::from(p) / 100.0)
    }

    /// The colour `icon` is drawn in, where Windows' own cursors are `system`.
    pub fn ink(self, icon: CursorIcon, system: SystemColour) -> Color32 {
        let [r, g, b] = self.colour.unwrap_or_else(|| system.of(icon));
        Color32::from_rgb(r, g, b)
    }

    /// The edge round a cursor of colour `ink`, so no background hides it: white, or black round a colour too
    /// light to tell from white.
    pub fn edge(ink: Color32) -> Color32 {
        if crate::theme::contrast(ink, Color32::WHITE) >= 3.0 { Color32::WHITE } else { Color32::BLACK }
    }

    /// `system`, or a percentage such as `150`.
    pub fn parse_size(value: &str) -> Option<Option<u16>> {
        if value.eq_ignore_ascii_case("system") {
            return Some(None);
        }
        value.parse().ok().filter(|p| (Self::MIN_PERCENT..=Self::MAX_PERCENT).contains(p)).map(Some)
    }

    /// `system`, or `#RRGGBB`.
    pub fn parse_colour(value: &str) -> Option<Option<[u8; 3]>> {
        if value.eq_ignore_ascii_case("system") {
            return Some(None);
        }
        let hex = value.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        Some(Some([r, g, b]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_colours_are_read_and_kept_in_range() {
        assert_eq!(CursorStyle::parse_size("System"), Some(None));
        assert_eq!(CursorStyle::parse_size("150"), Some(Some(150)));
        for bad in ["49", "401", "-1", "big", ""] {
            assert_eq!(CursorStyle::parse_size(bad), None, "{bad}");
        }
        assert_eq!(CursorStyle::parse_colour("#1b63E0"), Some(Some([0x1B, 0x63, 0xE0])));
        assert_eq!(CursorStyle::parse_colour("System"), Some(None));
        for bad in ["1B63E0", "#1B63E", "#+1B63E", "#ไทย", "red"] {
            assert_eq!(CursorStyle::parse_colour(bad), None, "{bad}");
        }
        assert_eq!(CursorStyle { percent: Some(9000), ..Default::default() }.own_scale(), Some(4.0));
        assert_eq!(CursorStyle { percent: Some(0), ..Default::default() }.own_scale(), Some(0.5));
        assert_eq!(CursorStyle::default().own_scale(), None, "as it comes, Windows decides");
    }

    /// Whatever colour is chosen, it and its edge can't both vanish into one background.
    #[test]
    fn every_colour_stands_out_from_its_edge() {
        let steps = [0u8, 64, 128, 160, 192, 224, 255];
        for r in steps {
            for g in steps {
                for b in steps {
                    let ink = Color32::from_rgb(r, g, b);
                    assert!(crate::theme::contrast(ink, CursorStyle::edge(ink)) >= 3.0, "{ink:?}");
                }
            }
        }
        assert_eq!(CursorStyle::edge(Color32::BLACK), Color32::WHITE);
        assert_eq!(CursorStyle::edge(Color32::WHITE), Color32::BLACK);
    }

    /// The colour set in Windows is ours too, until the user picks one here (the owner's report,
    /// 2026-12-23: only the size followed).
    #[test]
    fn without_a_colour_of_its_own_the_cursor_takes_the_one_set_in_windows() {
        // As Windows 11 stores an orange pointer.
        let orange = SystemColour::from_registry(Some(6), Some(30706));
        assert_eq!(orange, SystemColour::Custom([242, 119, 0]));
        let (auto, red) = (CursorStyle::default(), CursorStyle { colour: Some([0xD9, 0x2D, 0x20]), percent: None });
        for icon in [CursorIcon::Default, CursorIcon::PointingHand, CursorIcon::Text, CursorIcon::Crosshair] {
            assert_eq!(auto.ink(icon, orange), Color32::from_rgb(242, 119, 0), "{icon:?}");
            assert_eq!(red.ink(icon, orange), Color32::from_rgb(0xD9, 0x2D, 0x20), "{icon:?}");
        }
        // White or black chosen again leaves the old colour in the registry.
        assert_eq!(SystemColour::from_registry(Some(0), Some(30706)), SystemColour::White);
        assert_eq!(SystemColour::from_registry(Some(1), Some(30706)), SystemColour::Black);
        assert_eq!(SystemColour::from_registry(None, None), SystemColour::White);
        // Windows' white arrow stays white; a white I-beam would vanish on paper.
        assert_eq!(auto.ink(CursorIcon::Default, SystemColour::White), Color32::WHITE);
        assert_eq!(auto.ink(CursorIcon::Text, SystemColour::White), Color32::BLACK);
        assert_eq!(auto.ink(CursorIcon::Default, SystemColour::Black), Color32::BLACK);
    }
}
