//! Which app has the focus.
//!
//! Every desktop tells it in its own way, and some don't tell at all. There are
//! no per-app profiles then, rather than ones that work half of the time.

mod kwin;
mod wlroots;
mod x11;

use tokio::sync::{mpsc, oneshot};

/// Takes the focused app's ID after every change, `None` when no window has the focus.
pub type Sender = mpsc::UnboundedSender<Option<String>>;

/// How this desktop says which window has the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    KWin,
    /// `wlr-foreign-toplevel`, which most compositors outside GNOME and KDE offer.
    Wlroots,
    X11,
}

impl Source {
    /// The source for this session, or why there is none. Connects briefly to
    /// the display server, so it can block for a moment.
    pub fn find() -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let desktop = var("XDG_CURRENT_DESKTOP");
        let source = pick(
            &desktop,
            !var("WAYLAND_DISPLAY").is_empty(),
            !var("DISPLAY").is_empty(),
        )?;
        match source {
            Self::KWin => {}
            Self::Wlroots => wlroots::check().map_err(|_| untold(&desktop))?,
            Self::X11 => x11::check()?,
        }
        Ok(source)
    }

    /// Reports the focus until that stops working, and returns the reason.
    pub async fn follow(self, focus: &Sender) -> String {
        match self {
            Self::KWin => kwin::follow(focus).await,
            Self::Wlroots => on_a_thread(wlroots::follow, focus).await,
            Self::X11 => on_a_thread(x11::follow, focus).await,
        }
    }
}

/// `desktop` is `XDG_CURRENT_DESKTOP`, such as `KDE` or `ubuntu:GNOME`.
fn pick(desktop: &str, wayland: bool, x11: bool) -> Result<Source, String> {
    if desktop.split(':').any(|name| name == "KDE") {
        return Ok(Source::KWin);
    }
    match (wayland, x11) {
        // Even with Xwayland around: its root window only knows about X11 apps.
        (true, _) => Ok(Source::Wlroots),
        (false, true) => Ok(Source::X11),
        (false, false) => Err("There is no desktop session to watch".into()),
    }
}

fn untold(desktop: &str) -> String {
    // The most general name comes last, as in `ubuntu:GNOME`.
    let name = desktop.rsplit(':').next().filter(|name| !name.is_empty());
    format!(
        "{} doesn't tell other apps which window has the focus",
        name.unwrap_or("This desktop")
    )
}

/// Runs a blocking source on a thread. Dropping the future ends the thread at
/// the next focus change.
async fn on_a_thread(follow: fn(&Sender) -> Result<(), String>, focus: &Sender) -> String {
    let (events, mut updates) = mpsc::unbounded_channel();
    let (done, reason) = oneshot::channel();
    let started = std::thread::Builder::new()
        .name("opensoni-focus".into())
        .spawn(move || {
            let _ = done.send(follow(&events));
        });
    if let Err(error) = started {
        return error.to_string();
    }
    while let Some(app) = updates.recv().await {
        let _ = focus.send(app);
    }
    match reason.await {
        Ok(Err(reason)) => reason,
        _ => "The desktop stopped reporting the focus".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_desktop_has_its_own_way() {
        // KWin's scripts work the same on Wayland and X11.
        assert_eq!(pick("KDE", true, true), Ok(Source::KWin));
        assert_eq!(pick("KDE", false, true), Ok(Source::KWin));
        assert_eq!(pick("sway", true, true), Ok(Source::Wlroots));
        assert_eq!(pick("", true, false), Ok(Source::Wlroots));
        assert_eq!(pick("XFCE", false, true), Ok(Source::X11));
        assert_eq!(pick("ubuntu:GNOME", false, true), Ok(Source::X11));
        assert!(pick("", false, false).is_err());
    }

    /// Xwayland's root window only knows about X11 apps, so a Wayland session
    /// never falls back to it.
    #[test]
    fn a_silent_wayland_desktop_is_named() {
        assert_eq!(pick("ubuntu:GNOME", true, true), Ok(Source::Wlroots));
        assert_eq!(
            untold("ubuntu:GNOME"),
            "GNOME doesn't tell other apps which window has the focus"
        );
        assert_eq!(
            untold("COSMIC"),
            "COSMIC doesn't tell other apps which window has the focus"
        );
        assert_eq!(
            untold(""),
            "This desktop doesn't tell other apps which window has the focus"
        );
    }
}
