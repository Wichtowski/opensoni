//! Sway, Hyprland and other Wayland compositors with `wlr-foreign-toplevel`.

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use wayland_client::backend::ObjectId;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self, State, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self, EVT_TOPLEVEL_OPCODE, ZwlrForeignToplevelManagerV1,
};

use super::Sender;

/// Whether the compositor lists its windows.
pub fn check() -> Result<(), String> {
    list_windows(connect()?).map(drop)
}

pub fn follow(focus: &Sender) -> Result<(), String> {
    follow_on(connect()?, focus)
}

/// A connection of our own, apart from the window toolkit's.
fn connect() -> Result<UnixStream, String> {
    let display = std::env::var_os("WAYLAND_DISPLAY").ok_or("There is no Wayland session")?;
    // An absolute WAYLAND_DISPLAY replaces the runtime directory.
    let path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(display);
    UnixStream::connect(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn list_windows(stream: UnixStream) -> Result<EventQueue<Windows>, String> {
    let connection = Connection::from_socket(stream).map_err(text)?;
    let (globals, queue) = registry_queue_init::<Windows>(&connection).map_err(text)?;
    globals
        .bind::<ZwlrForeignToplevelManagerV1, _, _>(&queue.handle(), 1..=1, ())
        .map_err(|_| "This compositor doesn't list its windows")?;
    Ok(queue)
}

fn follow_on(stream: UnixStream, focus: &Sender) -> Result<(), String> {
    let mut queue = list_windows(stream)?;
    let mut windows = Windows::default();
    let mut reported = None;
    queue.roundtrip(&mut windows).map_err(text)?;
    while !windows.finished {
        let app = windows.focused();
        if reported.as_ref() != Some(&app) {
            if focus.send(app.clone()).is_err() {
                return Ok(());
            }
            reported = Some(app);
        }
        queue.blocking_dispatch(&mut windows).map_err(text)?;
    }
    Err("The compositor stopped listing its windows".into())
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Default)]
struct Windows {
    open: HashMap<ObjectId, Window>,
    finished: bool,
}

#[derive(Default)]
struct Window {
    app: String,
    activated: bool,
}

impl Windows {
    fn focused(&self) -> Option<String> {
        self.open
            .values()
            .find(|window| window.activated)
            .map(|window| window.app.clone())
            .filter(|app| !app.is_empty())
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Windows {
    fn event(
        windows: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Finished = event {
            windows.finished = true;
        }
    }

    event_created_child!(Windows, ZwlrForeignToplevelManagerV1, [
        EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Windows {
    fn event(
        windows: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        match event {
            Event::AppId { app_id } => windows.open.entry(handle.id()).or_default().app = app_id,
            Event::State { state } => {
                windows.open.entry(handle.id()).or_default().activated = activated(&state);
            }
            Event::Closed => {
                windows.open.remove(&handle.id());
                handle.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Windows {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// `state` is an array of 32-bit values in the machine's byte order.
fn activated(state: &[u8]) -> bool {
    let (states, _) = state.as_chunks::<4>();
    states
        .iter()
        .any(|bytes| u32::from_ne_bytes(*bytes) == State::Activated as u32)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;
    use wayland_protocols_wlr::foreign_toplevel::v1::server::zwlr_foreign_toplevel_handle_v1::{
        self, ZwlrForeignToplevelHandleV1,
    };
    use wayland_protocols_wlr::foreign_toplevel::v1::server::zwlr_foreign_toplevel_manager_v1::{
        self, ZwlrForeignToplevelManagerV1,
    };
    use wayland_server::backend::{ClientData, ClientId, DisconnectReason};
    use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New};

    use super::*;

    /// A compositor that only knows the window list.
    #[derive(Default)]
    struct Compositor {
        watcher: Option<(Client, ZwlrForeignToplevelManagerV1)>,
    }

    struct Quiet;
    impl ClientData for Quiet {
        fn initialized(&self, _: ClientId) {}
        fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
    }

    impl GlobalDispatch<ZwlrForeignToplevelManagerV1, ()> for Compositor {
        fn bind(
            state: &mut Self,
            _: &DisplayHandle,
            client: &Client,
            manager: New<ZwlrForeignToplevelManagerV1>,
            _: &(),
            init: &mut DataInit<'_, Self>,
        ) {
            state.watcher = Some((client.clone(), init.init(manager, ())));
        }
    }

    impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Compositor {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &ZwlrForeignToplevelManagerV1,
            _: zwlr_foreign_toplevel_manager_v1::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Compositor {
        fn request(
            _: &mut Self,
            _: &Client,
            _: &ZwlrForeignToplevelHandleV1,
            _: zwlr_foreign_toplevel_handle_v1::Request,
            _: &(),
            _: &DisplayHandle,
            _: &mut DataInit<'_, Self>,
        ) {
        }
    }

    struct Bench {
        display: Display<Compositor>,
        compositor: Compositor,
        focus: mpsc::UnboundedReceiver<Option<String>>,
    }

    impl Bench {
        fn new(lists_windows: bool) -> (Self, std::thread::JoinHandle<Result<(), String>>) {
            let display = Display::<Compositor>::new().unwrap();
            let mut handle = display.handle();
            if lists_windows {
                handle.create_global::<Compositor, ZwlrForeignToplevelManagerV1, ()>(3, ());
            }
            let (ours, theirs) = UnixStream::pair().unwrap();
            handle.insert_client(theirs, Arc::new(Quiet)).unwrap();
            let (events, focus) = mpsc::unbounded_channel();
            let follower = std::thread::spawn(move || follow_on(ours, &events));
            let bench = Self {
                display,
                compositor: Compositor::default(),
                focus,
            };
            (bench, follower)
        }

        /// Runs the compositor until `done`, or fails after a few seconds.
        fn run_until<T>(&mut self, mut done: impl FnMut(&mut Self) -> Option<T>) -> T {
            let give_up = Instant::now() + Duration::from_secs(5);
            loop {
                self.display.dispatch_clients(&mut self.compositor).unwrap();
                self.display.flush_clients().unwrap();
                if let Some(value) = done(self) {
                    return value;
                }
                assert!(Instant::now() < give_up, "nothing happened");
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        fn next_focus(&mut self) -> Option<String> {
            self.run_until(|bench| bench.focus.try_recv().ok())
        }

        fn open(&mut self, app: &str, activated: bool) -> ZwlrForeignToplevelHandleV1 {
            let (client, manager) = self.run_until(|bench| bench.compositor.watcher.clone());
            let window = client
                .create_resource::<ZwlrForeignToplevelHandleV1, (), Compositor>(
                    &self.display.handle(),
                    1,
                    (),
                )
                .unwrap();
            manager.toplevel(&window);
            window.title("A window".into());
            window.app_id(app.into());
            set_activated(&window, activated);
            window
        }
    }

    /// Maximised (0) comes along to show that states are told apart.
    fn set_activated(window: &ZwlrForeignToplevelHandleV1, activated: bool) {
        let states: &[u32] = if activated { &[0, 2] } else { &[0] };
        window.state(states.iter().flat_map(|s| s.to_ne_bytes()).collect());
        window.done();
    }

    #[test]
    fn follows_the_focus_between_windows() {
        let (mut bench, follower) = Bench::new(true);
        let terminal = bench.open("foot", true);
        let browser = bench.open("firefox", false);
        // Whatever was reported before the windows arrived, this is where it ends.
        while bench.next_focus().as_deref() != Some("foot") {}

        set_activated(&terminal, false);
        set_activated(&browser, true);
        while bench.next_focus().as_deref() != Some("firefox") {}

        browser.closed();
        assert_eq!(bench.next_focus(), None);

        // Without anyone listening, the next change ends the thread.
        bench.focus.close();
        set_activated(&terminal, true);
        bench.run_until(|_| follower.is_finished().then_some(()));
        assert_eq!(follower.join().unwrap(), Ok(()));
    }

    /// Compositors leave the ID out when a program doesn't give one.
    #[test]
    fn a_window_without_an_app_id_belongs_to_no_app() {
        let window = |app: &str| Window {
            app: app.into(),
            activated: true,
        };
        let windows = |window| Windows {
            open: HashMap::from([(ObjectId::null(), window)]),
            finished: false,
        };
        assert_eq!(windows(window("")).focused(), None);
        assert_eq!(windows(window("foot")).focused().as_deref(), Some("foot"));
    }

    #[test]
    fn says_so_when_the_compositor_does_not_list_windows() {
        let (mut bench, follower) = Bench::new(false);
        bench.run_until(|_| follower.is_finished().then_some(()));
        let reason = follower.join().unwrap().unwrap_err();
        assert!(reason.contains("list"), "{reason}");
    }
}
