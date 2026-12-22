//! Which of the four designs to draw for the window's current size.
//!
//! - **Compact** (narrow, like the tray popover): one column with the
//!   everyday controls and a button to open the full window.
//! - **Split** (medium): the compact column on the left, tabs on the right.
//! - **Sidebar** (wide, the default 1120 × 700 window): navigation on the
//!   left, one section at a time on the right.
//! - **Dashboard** (large, e.g. maximised): every group as a tile.

use crate::assets::Icon;

/// The size "Compact view" shrinks the window to.
pub const COMPACT_SIZE: (f32, f32) = (360.0, 640.0);
/// The size the window opens at, and "Open full window" grows it to.
pub const FULL_SIZE: (f32, f32) = (1120.0, 700.0);

const SPLIT_MIN_WIDTH: f32 = 720.0;
const SIDEBAR_MIN_WIDTH: f32 = 1040.0;
const DASHBOARD_MIN_WIDTH: f32 = 1400.0;
const DASHBOARD_MIN_HEIGHT: f32 = 760.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Compact,
    Split,
    Sidebar,
    Dashboard,
}

impl Layout {
    pub fn for_size(width: f32, height: f32) -> Self {
        if width < SPLIT_MIN_WIDTH {
            Layout::Compact
        } else if width < SIDEBAR_MIN_WIDTH {
            Layout::Split
        } else if width >= DASHBOARD_MIN_WIDTH && height >= DASHBOARD_MIN_HEIGHT {
            Layout::Dashboard
        } else {
            Layout::Sidebar
        }
    }
}

/// A page of the sidebar and split layouts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Noise,
    Sound,
    Behaviour,
    Devices,
    About,
    /// Credits and licences, opened from About; not in the navigation.
    Credits,
    /// Per-app profiles, opened from About; not in the navigation.
    #[cfg(target_os = "linux")]
    Profiles,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Noise,
        Section::Sound,
        Section::Behaviour,
        Section::Devices,
        Section::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Noise => "Noise control",
            Section::Sound => "Sound",
            Section::Behaviour => "Behaviour",
            Section::Devices => "Devices",
            Section::About => "About",
            Section::Credits => "Credits",
            #[cfg(target_os = "linux")]
            Section::Profiles => "App profiles",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Section::Noise => "Choose how much of the outside world you hear.",
            Section::Sound => "Pick a preset or shape your own. Changes apply instantly.",
            Section::Behaviour => "How the headphones react to you.",
            Section::Devices => "What the headphones are connected to.",
            Section::About => "Your headphones and this app.",
            Section::Credits => "The work OpenSoni builds on, and its licences.",
            #[cfg(target_os = "linux")]
            Section::Profiles => "Different settings while a certain app is in front.",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Section::Noise => Icon::Noise,
            Section::Sound => Icon::Sound,
            Section::Behaviour => Icon::Behaviour,
            Section::Devices => Icon::Devices,
            Section::About | Section::Credits => Icon::About,
            #[cfg(target_os = "linux")]
            Section::Profiles => Icon::Window,
        }
    }

    /// The navigation entry that shows as selected for this page.
    pub fn nav(self) -> Section {
        match self {
            Section::Credits => Section::About,
            #[cfg(target_os = "linux")]
            Section::Profiles => Section::About,
            other => other,
        }
    }

    /// "01 — NOISE CONTROL" style label above the page title.
    pub fn eyebrow(self) -> String {
        let number = Section::ALL
            .iter()
            .position(|section| *section == self.nav())
            .map_or(0, |index| index + 1);
        match self {
            page if page != page.nav() => {
                format!("{number:02} — {} · {}", page.nav().title(), page.title())
            }
            _ => format!("{number:02} — {}", self.title()),
        }
    }

    /// The split layout's tabs: noise control lives in its left column.
    pub fn in_split(self) -> Section {
        match self {
            Section::Noise => Section::Sound,
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_layout_by_size() {
        assert_eq!(
            Layout::for_size(COMPACT_SIZE.0, COMPACT_SIZE.1),
            Layout::Compact
        );
        assert_eq!(Layout::for_size(960.0, 720.0), Layout::Split);
        assert_eq!(Layout::for_size(FULL_SIZE.0, FULL_SIZE.1), Layout::Sidebar);
        assert_eq!(Layout::for_size(1920.0, 1040.0), Layout::Dashboard);
        // Wide but short stays a sidebar: tiles need height.
        assert_eq!(Layout::for_size(1600.0, 700.0), Layout::Sidebar);
        assert_eq!(Layout::for_size(719.0, 1200.0), Layout::Compact);
        assert_eq!(Layout::for_size(720.0, 400.0), Layout::Split);
    }

    #[test]
    fn numbers_sections_and_moves_noise_out_of_split_tabs() {
        assert_eq!(Section::Noise.eyebrow(), "01 — Noise control");
        assert_eq!(Section::About.eyebrow(), "05 — About");
        assert_eq!(Section::Credits.eyebrow(), "05 — About · Credits");
        assert_eq!(Section::Credits.nav(), Section::About);
        assert!(!Section::ALL.contains(&Section::Credits));
        #[cfg(target_os = "linux")]
        assert_eq!(Section::Profiles.eyebrow(), "05 — About · App profiles");
        assert_eq!(Section::Noise.in_split(), Section::Sound);
        assert_eq!(Section::Devices.in_split(), Section::Devices);
    }
}
