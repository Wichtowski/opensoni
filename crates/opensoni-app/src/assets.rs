//! Line icons from the design and the headphone renders, served to GPUI from memory.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Headphones,
    Noise,
    Sound,
    Behaviour,
    Devices,
    Automation,
    About,
    Phone,
    Window,
    Laptop,
    Chevron,
}

impl Icon {
    const ALL: [Icon; 11] = [
        Icon::Headphones,
        Icon::Noise,
        Icon::Sound,
        Icon::Behaviour,
        Icon::Devices,
        Icon::Automation,
        Icon::About,
        Icon::Phone,
        Icon::Window,
        Icon::Laptop,
        Icon::Chevron,
    ];

    pub fn path(self) -> &'static str {
        match self {
            Icon::Headphones => "icons/headphones.svg",
            Icon::Noise => "icons/noise.svg",
            Icon::Sound => "icons/sound.svg",
            Icon::Behaviour => "icons/behaviour.svg",
            Icon::Devices => "icons/devices.svg",
            Icon::Automation => "icons/automation.svg",
            Icon::About => "icons/about.svg",
            Icon::Phone => "icons/phone.svg",
            Icon::Window => "icons/window.svg",
            Icon::Laptop => "icons/laptop.svg",
            Icon::Chevron => "icons/chevron.svg",
        }
    }

    /// The shapes inside a 24 × 24 stroked SVG.
    fn shapes(self) -> &'static str {
        match self {
            Icon::Headphones => {
                r#"<path d="M4 15v-3a8 8 0 0 1 16 0v3"/><rect x="3" y="14" width="4" height="7" rx="2"/><rect x="17" y="14" width="4" height="7" rx="2"/>"#
            }
            Icon::Noise => r#"<path d="M3 12h2M7 8v8M11 5v14M15 8v8M19 11v2"/>"#,
            Icon::Sound => {
                r#"<path d="M5 20V10M5 6V4M12 20v-4M12 12V4M19 20v-8M19 8V4M3 10h4M10 12h4M17 8h4"/>"#
            }
            Icon::Behaviour => {
                r#"<path d="M21 12a8 8 0 0 1-11.6 7.1L4 20l1-4.6A8 8 0 1 1 21 12z"/>"#
            }
            Icon::Devices => {
                r#"<rect x="3" y="4" width="13" height="10" rx="2"/><rect x="15" y="9" width="6" height="11" rx="1.5"/><path d="M7 18h5"/>"#
            }
            Icon::Automation => r#"<path d="M13 3 5 14h6l-1 7 8-11h-6z"/>"#,
            Icon::About => r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.5"/>"#,
            Icon::Phone => r#"<rect x="7" y="3" width="10" height="18" rx="2"/>"#,
            Icon::Window => {
                r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M9 5v14"/>"#
            }
            Icon::Laptop => {
                r#"<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8"/>"#
            }
            Icon::Chevron => r#"<path d="M9 6l6 6-6 6"/>"#,
        }
    }

    fn svg(self) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="white" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
            self.shapes()
        )
    }
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = crate::picture::FILES.iter().find(|(file, _)| *file == path) {
            return Ok(Some(Cow::Borrowed(*bytes)));
        }
        Ok(Icon::ALL
            .into_iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Owned(icon.svg().into_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .into_iter()
            .map(Icon::path)
            .chain(crate::picture::FILES.iter().map(|(file, _)| *file))
            .filter(|file| file.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_every_icon() {
        for icon in Icon::ALL {
            let Ok(Some(bytes)) = Assets.load(icon.path()) else {
                panic!("{icon:?} is missing");
            };
            assert!(bytes.starts_with(b"<svg"));
        }
        assert!(matches!(Assets.load("icons/missing.svg"), Ok(None)));
        assert_eq!(
            Assets.list("icons/").map(|icons| icons.len()).ok(),
            Some(11)
        );
        assert_eq!(
            Assets.list("headphones/").map(|files| files.len()).ok(),
            Some(4)
        );
        assert!(matches!(
            Assets.load("headphones/wh-1000xm5-black.png"),
            Ok(Some(bytes)) if bytes.starts_with(b"\x89PNG")
        ));
    }
}
