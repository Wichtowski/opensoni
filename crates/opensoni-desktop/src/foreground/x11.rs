//! X11 sessions: the window manager keeps `_NET_ACTIVE_WINDOW` on the root window.

use x11rb::connection::Connection;
use x11rb::errors::{ReplyError, ReplyOrIdError};
use x11rb::properties::WmClass;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window,
};
use x11rb::rust_connection::RustConnection;

use super::Sender;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_SUPPORTED,
    }
}

/// Whether the window manager says which window is active.
pub fn check() -> Result<(), String> {
    connect(None).map(drop)
}

pub fn follow(focus: &Sender) -> Result<(), String> {
    follow_on(None, focus)
}

fn follow_on(display: Option<&str>, focus: &Sender) -> Result<(), String> {
    let (connection, root, atoms) = connect(display)?;
    watch(&connection, root, &atoms, focus).map_err(|error| format!("The X11 session: {error}"))
}

fn connect(display: Option<&str>) -> Result<(RustConnection, Window, Atoms), String> {
    let (connection, screen) =
        x11rb::connect(display).map_err(|error| format!("The X11 session: {error}"))?;
    let root = connection.setup().roots[screen].root;
    let look = || -> Result<_, ReplyError> {
        let atoms = Atoms::new(&connection)?.reply()?;
        let supported = connection
            .get_property(false, root, atoms._NET_SUPPORTED, AtomEnum::ATOM, 0, 1024)?
            .reply()?;
        let active = supported
            .value32()
            .is_some_and(|mut hints| hints.any(|hint| hint == atoms._NET_ACTIVE_WINDOW));
        Ok(active.then_some(atoms))
    };
    match look() {
        Ok(Some(atoms)) => Ok((connection, root, atoms)),
        Ok(None) => Err("This window manager doesn't say which window has the focus".into()),
        Err(error) => Err(format!("The X11 session: {error}")),
    }
}

fn watch(
    connection: &RustConnection,
    root: Window,
    atoms: &Atoms,
    focus: &Sender,
) -> Result<(), ReplyOrIdError> {
    let changes = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    connection
        .change_window_attributes(root, &changes)?
        .check()?;
    let mut reported = None;
    loop {
        let app = focused(connection, root, atoms)?;
        if reported.as_ref() != Some(&app) {
            if focus.send(app.clone()).is_err() {
                return Ok(());
            }
            reported = Some(app);
        }
        loop {
            if let Event::PropertyNotify(change) = connection.wait_for_event()?
                && change.atom == atoms._NET_ACTIVE_WINDOW
            {
                break;
            }
        }
    }
}

/// The class of the active window, which stands in for an app ID on X11.
fn focused(
    connection: &RustConnection,
    root: Window,
    atoms: &Atoms,
) -> Result<Option<String>, ReplyError> {
    let active = connection
        .get_property(
            false,
            root,
            atoms._NET_ACTIVE_WINDOW,
            AtomEnum::WINDOW,
            0,
            1,
        )?
        .reply()?
        .value32()
        .and_then(|mut windows| windows.next())
        .filter(|window| *window != 0);
    let Some(window) = active else {
        return Ok(None);
    };
    match WmClass::get(connection, window)?.reply() {
        Ok(class) => Ok(class
            .map(|class| String::from_utf8_lossy(class.class()).into_owned())
            .filter(|class| !class.is_empty())),
        // The window closed in the meantime; the next change is on its way.
        Err(ReplyError::X11Error(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use tokio::sync::mpsc;
    use x11rb::protocol::xproto::{CreateWindowAux, PropMode, WindowClass};
    use x11rb::wrapper::ConnectionExt as _;

    use super::*;

    /// An X server without a screen, on a display number it picks itself.
    struct Xvfb(Child, String);

    impl Xvfb {
        /// `None` when Xvfb isn't installed.
        fn start() -> Option<Self> {
            let mut server = Command::new("Xvfb")
                .args([
                    "-displayfd",
                    "1",
                    "-nolisten",
                    "tcp",
                    "-screen",
                    "0",
                    "64x64x24",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()?;
            let mut number = String::new();
            BufReader::new(server.stdout.take()?)
                .read_line(&mut number)
                .ok()?;
            Some(Self(server, format!(":{}", number.trim())))
        }
    }

    impl Drop for Xvfb {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Plays the window manager's part.
    struct WindowManager {
        connection: RustConnection,
        root: u32,
    }

    impl WindowManager {
        fn atom(&self, name: &str) -> u32 {
            let cookie = self.connection.intern_atom(false, name.as_bytes());
            cookie.unwrap().reply().unwrap().atom
        }

        fn open(&self, class: &[u8]) -> u32 {
            let window = self.connection.generate_id().unwrap();
            self.connection
                .create_window(
                    0,
                    window,
                    self.root,
                    0,
                    0,
                    1,
                    1,
                    0,
                    WindowClass::INPUT_OUTPUT,
                    0,
                    &CreateWindowAux::new(),
                )
                .unwrap();
            self.connection
                .change_property8(
                    PropMode::REPLACE,
                    window,
                    AtomEnum::WM_CLASS,
                    AtomEnum::STRING,
                    class,
                )
                .unwrap()
                .check()
                .unwrap();
            window
        }

        fn activate(&self, window: u32) {
            self.connection
                .change_property32(
                    PropMode::REPLACE,
                    self.root,
                    self.atom("_NET_ACTIVE_WINDOW"),
                    AtomEnum::WINDOW,
                    &[window],
                )
                .unwrap()
                .check()
                .unwrap();
        }
    }

    #[tokio::test]
    async fn follows_the_active_window() {
        let Some(server) = Xvfb::start() else {
            eprintln!("skipped: Xvfb isn't installed");
            return;
        };
        let (connection, screen) = x11rb::connect(Some(&server.1)).unwrap();
        let root = connection.setup().roots[screen].root;
        let manager = WindowManager { connection, root };

        // Without a window manager there's nothing to follow.
        let (events, mut focus) = mpsc::unbounded_channel();
        let reason = follow_on(Some(&server.1), &events).unwrap_err();
        assert!(reason.contains("window manager"), "{reason}");

        manager
            .connection
            .change_property32(
                PropMode::REPLACE,
                root,
                manager.atom("_NET_SUPPORTED"),
                AtomEnum::ATOM,
                &[manager.atom("_NET_ACTIVE_WINDOW")],
            )
            .unwrap()
            .check()
            .unwrap();
        let browser = manager.open(b"Navigator\0firefox\0");
        let game = manager.open(b"steam_app_620\0steam_app_620\0");
        manager.activate(browser);

        let display = server.1.clone();
        let follower = std::thread::spawn(move || follow_on(Some(&display), &events));
        let mut next = async || {
            tokio::time::timeout(Duration::from_secs(5), focus.recv())
                .await
                .expect("no focus change")
                .unwrap()
        };
        assert_eq!(next().await.as_deref(), Some("firefox"));
        manager.activate(game);
        assert_eq!(next().await.as_deref(), Some("steam_app_620"));
        manager.activate(0);
        assert_eq!(next().await, None);

        drop(server);
        let reason = follower.join().unwrap().unwrap_err();
        assert!(reason.contains("X11"), "{reason}");
    }
}
