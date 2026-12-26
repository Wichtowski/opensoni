//! KDE Plasma: a small script inside KWin reports the active window over D-Bus.

use std::path::Path;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use zbus::message::Header;
use zbus::{Connection, Proxy};

use super::Sender;

/// The name KWin knows the script by.
const NAME: &str = "opensoni-foreground";
const SCRIPT: &str = include_str!("kwin.js");
const KWIN: &str = "org.kde.KWin";

pub async fn follow(focus: &Sender) -> String {
    let watch = async {
        // The socket's directory: private to the user, and gone after logout.
        let socket = opensoni_ipc::unix::socket_path().ok_or("There is no runtime directory")?;
        let dir = socket.parent().ok_or("There is no runtime directory")?;
        opensoni_ipc::unix::prepare_dir(dir).map_err(|error| error.to_string())?;
        let connection = crate::bus::session().await?;
        follow_on(&connection, dir, focus).await
    };
    match watch.await {
        Ok(()) => "The D-Bus session ended".into(),
        Err(reason) => reason,
    }
}

async fn follow_on(connection: &Connection, dir: &Path, focus: &Sender) -> Result<(), String> {
    let service = connection
        .unique_name()
        .ok_or("The D-Bus session has no name for OpenSoni")?;
    let file = dir.join("foreground.js");
    std::fs::write(&file, SCRIPT.replace("@SERVICE@", service.as_str()))
        .map_err(|error| format!("{}: {error}", file.display()))?;

    let (reports, mut reported) = mpsc::unbounded_channel();
    connection
        .object_server()
        .at("/io/github/opensoni/Foreground", Foreground(reports))
        .await
        .map_err(text)?;
    let scripting = Proxy::new(connection, KWIN, "/Scripting", "org.kde.kwin.Scripting")
        .await
        .map_err(text)?;
    let mut owners = scripting.receive_owner_changed().await.map_err(text)?;
    let mut kwin = owner(connection).await.ok_or("KWin isn't running")?;
    let _unload = Unload(connection.clone());
    load(&scripting, &file).await.map_err(text)?;
    loop {
        tokio::select! {
            report = reported.recv() => {
                let Some((sender, app)) = report else { return Ok(()) };
                // Any program can call us, but only KWin knows the active window.
                if sender.as_deref() == Some(kwin.as_str()) {
                    let _ = focus.send(Some(app).filter(|app| !app.is_empty()));
                }
            }
            change = owners.next() => {
                // KWin restarts after a crash, without our script.
                let Some(change) = change else { return Ok(()) };
                if let Some(owner) = change {
                    kwin = owner.to_string();
                    load(&scripting, &file).await.map_err(text)?;
                }
            }
        }
    }
}

async fn owner(connection: &Connection) -> Option<String> {
    let bus = zbus::fdo::DBusProxy::new(connection).await.ok()?;
    let owner = bus.get_name_owner(KWIN.try_into().ok()?).await.ok()?;
    Some(owner.to_string())
}

async fn load(scripting: &Proxy<'_>, file: &Path) -> zbus::Result<()> {
    // One may be left over from an OpenSoni that crashed.
    unload(scripting).await?;
    let id: i32 = scripting
        .call("loadScript", &(file.to_string_lossy().as_ref(), NAME))
        .await?;
    // Plasma 6 and Plasma 5 put the script at different paths.
    let mut result = Ok(());
    for path in [format!("/Scripting/Script{id}"), format!("/{id}")] {
        let script = Proxy::new(scripting.connection(), KWIN, path, "org.kde.kwin.Script").await?;
        result = script.call::<_, _, ()>("run", &()).await;
        if result.is_ok() {
            break;
        }
    }
    result
}

async fn unload(scripting: &Proxy<'_>) -> zbus::Result<bool> {
    scripting.call("unloadScript", &(NAME)).await
}

/// Takes the script out of KWin again, whatever ends the watching.
struct Unload(Connection);

impl Drop for Unload {
    fn drop(&mut self) {
        let connection = self.0.clone();
        let _ = zbus::block_on(async move {
            let scripting =
                Proxy::new(&connection, KWIN, "/Scripting", "org.kde.kwin.Scripting").await?;
            unload(&scripting).await
        });
    }
}

/// Where the script reports to: who called, and the active window's app.
struct Foreground(mpsc::UnboundedSender<(Option<String>, String)>);

#[zbus::interface(name = "io.github.opensoni.Foreground")]
impl Foreground {
    fn focused(&self, app: String, #[zbus(header)] header: Header<'_>) {
        let sender = header.sender().map(|sender| sender.to_string());
        let _ = self.0.send((sender, app));
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::mpsc;

    use super::*;
    use crate::private_bus::PrivateBus;

    /// The part of KWin that runs scripts. `loaded` holds each script's text and name.
    #[derive(Clone, Default)]
    struct Scripting {
        loaded: Arc<Mutex<Vec<(String, String)>>>,
        ran: Arc<Mutex<u32>>,
    }

    #[zbus::interface(name = "org.kde.kwin.Scripting")]
    impl Scripting {
        #[zbus(name = "loadScript")]
        fn load_script(&self, path: String, name: String) -> i32 {
            let text = std::fs::read_to_string(path).unwrap();
            self.loaded.lock().unwrap().push((text, name));
            7
        }

        #[zbus(name = "unloadScript")]
        fn unload_script(&self, name: String) -> bool {
            let mut loaded = self.loaded.lock().unwrap();
            let before = loaded.len();
            loaded.retain(|(_, known)| *known != name);
            loaded.len() != before
        }
    }

    struct Script(Arc<Mutex<u32>>);

    #[zbus::interface(name = "org.kde.kwin.Script")]
    impl Script {
        #[zbus(name = "run")]
        fn run(&self) {
            *self.0.lock().unwrap() += 1;
        }
    }

    /// Starts a fake KWin that keeps its scripts at `path`, as Plasma 5 or 6 does.
    async fn start_kwin(bus: &PrivateBus, path: &str) -> (zbus::Connection, Scripting) {
        let kwin = bus.connect().await;
        let scripting = Scripting::default();
        let server = kwin.object_server();
        server.at("/Scripting", scripting.clone()).await.unwrap();
        server
            .at(path, Script(scripting.ran.clone()))
            .await
            .unwrap();
        kwin.request_name("org.kde.KWin").await.unwrap();
        (kwin, scripting)
    }

    /// Waits for the script and returns the service it reports to.
    async fn loaded_service(scripting: &Scripting) -> String {
        for _ in 0..500 {
            if *scripting.ran.lock().unwrap() > 0
                && let Some((text, name)) = scripting.loaded.lock().unwrap().first()
            {
                assert_eq!(name, NAME);
                let service = text.split("callDBus(\n        \"").nth(1).unwrap();
                return service.split('"').next().unwrap().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("KWin never got the script");
    }

    /// Calls OpenSoni the way the script's `callDBus` does.
    async fn report(from: &zbus::Connection, service: &str, app: &str) {
        let _ = from
            .call_method(
                Some(service),
                "/io/github/opensoni/Foreground",
                Some("io.github.opensoni.Foreground"),
                "Focused",
                &(app),
            )
            .await;
    }

    async fn next(focus: &mut mpsc::UnboundedReceiver<Option<String>>) -> Option<String> {
        tokio::time::timeout(Duration::from_secs(5), focus.recv())
            .await
            .expect("no focus change")
            .unwrap()
    }

    /// Runs the script the way KWin would, gives one window after another the
    /// focus and returns the apps it reports. `windows` is JavaScript that
    /// returns them. `None` when Node.js isn't installed.
    fn reported(windows: &str) -> Option<Vec<String>> {
        let script = serde_json::to_string(SCRIPT).unwrap();
        let program = format!(
            r#"
            const vm = require("vm");
            function run(activated, active) {{
                const apps = [];
                const timers = new Set();
                let tell;
                const workspace = {{
                    [active]: null,
                    [activated]: {{ connect: (listener) => (tell = listener) }},
                }};
                class QTimer {{
                    timeout = {{ connect: (listener) => (this.work = listener) }};
                    start() {{
                        if (!this.singleShot || this.interval !== 0) throw "a timer that goes on";
                        timers.add(this);
                    }}
                }}
                function focus(window) {{
                    // Up to some Plasma 6 version, no window has the focus on the way.
                    for (const step of [null, window]) {{
                        workspace[active] = step;
                        tell(step);
                    }}
                    for (const timer of timers) {{
                        timers.delete(timer);
                        timer.work();
                    }}
                }}
                const windows = (() => {{ {windows} }})();
                const start = () => {{ apps.length = 0; windows.forEach(focus); }};
                const callDBus = (...call) => apps.push(call.at(-1));
                const kwin = vm.createContext({{ workspace, QTimer, callDBus, start }});
                vm.runInContext({script} + ";start()", kwin, {{ timeout: 5000 }});
                return apps;
            }}
            const plasma6 = run("windowActivated", "activeWindow");
            const plasma5 = run("clientActivated", "activeClient");
            console.log(JSON.stringify([plasma6, plasma5]));
            "#
        );
        let node = std::process::Command::new("node")
            .args(["-e", &program])
            .output();
        let Ok(output) = node else {
            eprintln!("skipped: Node.js isn't installed");
            return None;
        };
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        let [plasma6, plasma5]: [Vec<String>; 2] = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(plasma6, plasma5);
        Some(plasma6)
    }

    /// A file picker is another program's window. And on Wayland, KWin calls
    /// every dialog a normal window.
    #[test]
    fn a_dialog_counts_as_the_app_it_was_opened_from() {
        let Some(apps) = reported(
            r#"
            const portal = "org.freedesktop.impl.portal.desktop.kde";
            const app = { normalWindow: true, desktopFileName: "org.gimp.GIMP" };
            const picker = { normalWindow: true, desktopFileName: portal, transientFor: app };
            const question = { dialog: true, desktopFileName: portal, transientFor: picker };
            return [app, picker, question];
            "#,
        ) else {
            return;
        };
        assert_eq!(apps, ["org.gimp.GIMP"; 3]);
    }

    /// The script runs inside the compositor, so a loop would freeze the desktop.
    /// Two programs can make their windows belong to each other.
    #[test]
    fn windows_that_belong_to_each_other_dont_freeze_kwin() {
        let Some(apps) = reported(
            r#"
            const one = { normalWindow: true, desktopFileName: "one" };
            const other = { normalWindow: true, desktopFileName: "other", transientFor: one };
            one.transientFor = other;
            return [one, other];
            "#,
        ) else {
            return;
        };
        assert_eq!(apps.len(), 2);
    }

    #[test]
    fn a_panel_or_menu_leaves_the_app_in_front() {
        let Some(apps) = reported(
            r#"
            const shell = "org.kde.plasmashell";
            const app = { normalWindow: true, desktopFileName: "", resourceClass: "kate" };
            const panel = { dock: true, desktopFileName: shell };
            const menu = { appletPopup: true, desktopFileName: shell };
            // KRunner's window is a normal one that Alt+Tab leaves out.
            const search = { normalWindow: true, skipSwitcher: true, resourceClass: "krunner" };
            const desktop = { desktopWindow: true, desktopFileName: shell };
            return [app, panel, menu, search, desktop, app, null];
            "#,
        ) else {
            return;
        };
        // The bare desktop is no app either, but it does end a profile.
        assert_eq!(apps, ["kate", "", "kate", ""]);
    }

    #[tokio::test]
    async fn only_kwin_reports_and_the_script_goes_away_afterwards() {
        let Some(bus) = PrivateBus::start("kwin") else {
            return;
        };
        for path in ["/Scripting/Script7", "/7"] {
            let (kwin, scripting) = start_kwin(&bus, path).await;
            let (events, mut focus) = mpsc::unbounded_channel();
            let us = bus.connect().await;
            let dir = bus.dir.0.clone();
            let follower = tokio::spawn(async move { follow_on(&us, &dir, &events).await });

            let service = loaded_service(&scripting).await;
            report(&kwin, &service, "org.kde.konsole").await;
            assert_eq!(next(&mut focus).await.as_deref(), Some("org.kde.konsole"));
            // Any other program on the bus could claim to be the active window.
            let other = bus.connect().await;
            report(&other, &service, "evil").await;
            report(&kwin, &service, "").await;
            assert_eq!(next(&mut focus).await, None);

            follower.abort();
            let _ = follower.await;
            assert_eq!(scripting.loaded.lock().unwrap().len(), 0);
            kwin.release_name("org.kde.KWin").await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_restarted_kwin_gets_the_script_again() {
        let Some(bus) = PrivateBus::start("kwin-restart") else {
            return;
        };
        let (kwin, scripting) = start_kwin(&bus, "/Scripting/Script7").await;
        let (events, mut focus) = mpsc::unbounded_channel();
        let us = bus.connect().await;
        let dir = bus.dir.0.clone();
        let follower = tokio::spawn(async move { follow_on(&us, &dir, &events).await });
        loaded_service(&scripting).await;
        drop(kwin);

        let (kwin, scripting) = start_kwin(&bus, "/Scripting/Script7").await;
        let service = loaded_service(&scripting).await;
        report(&kwin, &service, "firefox").await;
        assert_eq!(next(&mut focus).await.as_deref(), Some("firefox"));
        follower.abort();
    }

    #[tokio::test]
    async fn a_missing_kwin_is_an_error() {
        let Some(bus) = PrivateBus::start("kwin-missing") else {
            return;
        };
        let (events, _focus) = mpsc::unbounded_channel();
        let us = bus.connect().await;
        let reason = follow_on(&us, &bus.dir.0, &events).await.unwrap_err();
        assert!(reason.contains("KWin"), "{reason}");
    }
}
