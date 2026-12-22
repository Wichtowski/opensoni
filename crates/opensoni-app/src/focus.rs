//! Which app is in front, for [`crate::profiles`].
//!
//! Wayland doesn't tell apps about each other, so this needs the compositor's
//! help. On KDE Plasma a small KWin script reports the active window's desktop
//! ID over the session bus. It never sends window titles. Other desktops
//! aren't supported yet and say so.

use std::path::PathBuf;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::{mpsc, oneshot};
use zbus::fdo::DBusProxy;
use zbus::names::{BusName, OwnedUniqueName};

const KWIN: &str = "org.kde.KWin";
const SCRIPTING: &str = "org.kde.kwin.Scripting";
/// The script's name inside KWin, for unloading it.
const SCRIPT: &str = "opensoni-focus";
const PATH: &str = "/io/github/opensoni/Focus";

/// How long an app has to stay in front before it counts, so switching past
/// windows doesn't write to the headphones.
const SETTLE: Duration = Duration::from_secs(1);

/// The app in front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// Desktop ID, e.g. `org.mozilla.firefox`.
    pub id: String,
    pub name: String,
}

#[derive(Debug)]
pub enum Event {
    /// Watching works.
    Ready,
    /// This app has settled in front. `None` is the bare desktop.
    Focused(Option<App>),
    /// Watching stopped or isn't possible here.
    Unavailable(String),
}

/// Keeps watching until dropped.
pub struct Watch {
    stop: oneshot::Sender<()>,
    stopped: oneshot::Receiver<()>,
}

impl Watch {
    /// Stops and waits until the script is out of KWin again.
    pub async fn stop(self) {
        drop(self.stop);
        let _ = self.stopped.await;
    }
}

pub fn start() -> (Watch, mpsc::UnboundedReceiver<Event>) {
    let (stop, stopping) = oneshot::channel();
    let (done, stopped) = oneshot::channel();
    let (events, updates) = mpsc::unbounded_channel();
    let worker_events = events.clone();
    let worker = std::thread::Builder::new()
        .name("opensoni-focus".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
                .and_then(|runtime| runtime.block_on(watch(stopping, &worker_events)));
            if let Err(message) = result {
                let _ = worker_events.send(Event::Unavailable(message));
            }
            let _ = done.send(());
        });
    if let Err(error) = worker {
        let _ = events.send(Event::Unavailable(error.to_string()));
    }
    (Watch { stop, stopped }, updates)
}

async fn watch(
    mut stop: oneshot::Receiver<()>,
    events: &mpsc::UnboundedSender<Event>,
) -> Result<(), String> {
    let failed = |error: zbus::Error| format!("Could not follow the active app: {error}");
    let connection = zbus::Connection::session().await.map_err(failed)?;
    let bus = DBusProxy::new(&connection).await.map_err(failed)?;
    let mut owners = bus
        .receive_name_owner_changed_with_args(&[(0, KWIN)])
        .await
        .map_err(failed)?;
    let mut kwin = owner(&bus).await;
    if kwin.is_none() {
        return Err("Following the active app only works on KDE Plasma for now".into());
    }

    let (raw, mut settling) = mpsc::unbounded_channel();
    let settled = events.clone();
    tokio::spawn(async move {
        while let Some(id) = settle(&mut settling, SETTLE).await {
            let app = (!id.is_empty()).then(|| App {
                name: app_name(&id).unwrap_or_else(|| id.clone()),
                id,
            });
            if settled.send(Event::Focused(app)).is_err() {
                return;
            }
        }
    });

    loop {
        if let Some(sender) = kwin.take() {
            let reports = Reports {
                kwin: sender,
                raw: raw.clone(),
            };
            let server = connection.object_server();
            let _ = server.remove::<Reports, _>(PATH).await;
            server.at(PATH, reports).await.map_err(failed)?;
            load(&connection).await.map_err(|error| {
                format!("KWin didn't accept the script that reports the active app: {error}")
            })?;
            let _ = events.send(Event::Ready);
        }
        tokio::select! {
            _ = &mut stop => break,
            changed = owners.next() => {
                if changed.is_none() {
                    return Err("The session bus went away".into());
                }
                // KWin restarted: its scripts are gone, so load ours again.
                kwin = owner(&bus).await;
            }
        }
    }
    unload(&connection).await;
    Ok(())
}

async fn owner(bus: &DBusProxy<'_>) -> Option<OwnedUniqueName> {
    bus.get_name_owner(BusName::try_from(KWIN).ok()?).await.ok()
}

/// Waits until reports stop coming for `delay`, then returns the last one.
async fn settle(reports: &mut mpsc::UnboundedReceiver<String>, delay: Duration) -> Option<String> {
    let mut latest = reports.recv().await?;
    while let Ok(Some(next)) = tokio::time::timeout(delay, reports.recv()).await {
        latest = next;
    }
    Some(latest)
}

/// The object the KWin script calls.
struct Reports {
    /// Only KWin may report: any program can reach the session bus.
    kwin: OwnedUniqueName,
    raw: mpsc::UnboundedSender<String>,
}

#[zbus::interface(name = "io.github.opensoni.Focus")]
impl Reports {
    fn changed(&self, app: String, #[zbus(header)] header: zbus::message::Header<'_>) {
        if header.sender() != Some(&*self.kwin) {
            return;
        }
        // Coming to OpenSoni to adjust a profile shouldn't end that profile.
        if app != crate::APP_ID && valid_id(&app) {
            let _ = self.raw.send(app);
        }
    }
}

/// Desktop IDs name files, so refuse anything that could leave the directory.
fn valid_id(id: &str) -> bool {
    id.len() <= 255 && !id.contains('/') && !id.chars().any(char::is_control)
}

/// Dialogs, menus and panels don't count as leaving the app; the bare desktop does.
fn script(service: &str) -> String {
    format!(
        r#"function report(window) {{
    let app = "";
    if (window && !window.desktopWindow) {{
        if (!window.normalWindow) return;
        app = String(window.desktopFileName || window.resourceClass || "");
        if (!app) return;
    }}
    callDBus("{service}", "{PATH}", "io.github.opensoni.Focus", "Changed", app);
}}
workspace.windowActivated.connect(report);
report(workspace.activeWindow);
"#
    )
}

fn script_file() -> zbus::Result<PathBuf> {
    let failed = |error: String| zbus::Error::Failure(error);
    let dir = opensoni_ipc::unix::socket_path()
        .and_then(|path| Some(path.parent()?.to_owned()))
        .ok_or_else(|| failed("no runtime directory".into()))?;
    opensoni_ipc::unix::prepare_dir(&dir).map_err(|error| failed(error.to_string()))?;
    Ok(dir.join("focus.js"))
}

async fn load(connection: &zbus::Connection) -> zbus::Result<()> {
    let service = connection
        .unique_name()
        .ok_or_else(|| zbus::Error::Failure("no bus name".into()))?;
    let file = script_file()?;
    std::fs::write(&file, script(service.as_str()))
        .map_err(|error| zbus::Error::Failure(error.to_string()))?;
    // One may be left over from a run that didn't end cleanly.
    unload(connection).await;
    let id: i32 = connection
        .call_method(
            Some(KWIN),
            "/Scripting",
            Some(SCRIPTING),
            "loadScript",
            &(file.to_string_lossy().as_ref(), SCRIPT),
        )
        .await?
        .body()
        .deserialize()?;
    if id < 0 {
        return Err(zbus::Error::Failure("script not loaded".into()));
    }
    connection
        .call_method(
            Some(KWIN),
            format!("/Scripting/Script{id}").as_str(),
            Some("org.kde.kwin.Script"),
            "run",
            &(),
        )
        .await?;
    Ok(())
}

async fn unload(connection: &zbus::Connection) {
    let _ = connection
        .call_method(
            Some(KWIN),
            "/Scripting",
            Some(SCRIPTING),
            "unloadScript",
            &(SCRIPT,),
        )
        .await;
}

/// The app's name from its desktop entry.
fn app_name(id: &str) -> Option<String> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")));
    let shared = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(std::env::split_paths(&shared))
        .map(|dir| dir.join("applications").join(format!("{id}.desktop")))
        .find_map(|path| entry_name(&std::fs::read_to_string(path).ok()?))
}

/// `Name=` from the `[Desktop Entry]` group.
fn entry_name(entry: &str) -> Option<String> {
    entry
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix("Name="))
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn only_the_app_that_stays_in_front_counts() {
        let (reports, mut raw) = mpsc::unbounded_channel();
        let sender = tokio::spawn(async move {
            for (app, stays_ms) in [("game", 300), ("chat", 300), ("browser", 5000), ("game", 0)] {
                reports.send(app.to_owned()).unwrap();
                tokio::time::sleep(Duration::from_millis(stays_ms)).await;
            }
        });
        assert_eq!(settle(&mut raw, SETTLE).await.as_deref(), Some("browser"));
        assert_eq!(settle(&mut raw, SETTLE).await.as_deref(), Some("game"));
        assert_eq!(settle(&mut raw, SETTLE).await, None);
        sender.await.unwrap();
    }

    #[test]
    fn reads_the_name_from_the_right_group() {
        let entry = "# comment\n[Desktop Entry]\nType=Application\nName[pl]=Przeglądarka\nName=Browser\n\n[Desktop Action new]\nName=New window\n";
        assert_eq!(entry_name(entry).as_deref(), Some("Browser"));
        assert_eq!(
            entry_name("[Desktop Entry]\nType=Link\n[Other]\nName=No"),
            None
        );
    }

    #[test]
    fn refuses_ids_that_are_paths() {
        assert!(valid_id("org.mozilla.firefox"));
        assert!(valid_id(""));
        assert!(!valid_id("../../etc/passwd"));
        assert!(!valid_id("a\nb"));
    }
}
