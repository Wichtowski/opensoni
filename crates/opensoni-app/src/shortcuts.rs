use std::io::{self, Write};
use std::path::PathBuf;
use std::pin::pin;

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use futures_util::StreamExt;
use tokio::sync::mpsc;

/// What a global shortcut does. Bound through the XDG GlobalShortcuts portal;
/// the desktop's shortcut settings decide the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    CycleNoise,
    NoiseCancelling,
    Ambient,
    NoiseOff,
    NextPreset,
    SpeakToChat,
}

impl Action {
    pub const ALL: [Self; 6] = [
        Self::CycleNoise,
        Self::NoiseCancelling,
        Self::Ambient,
        Self::NoiseOff,
        Self::NextPreset,
        Self::SpeakToChat,
    ];

    /// Portal IDs. `cycle-noise-mode` predates the others, so existing bindings keep working.
    pub fn id(self) -> &'static str {
        match self {
            Self::CycleNoise => "cycle-noise-mode",
            Self::NoiseCancelling => "noise-cancelling",
            Self::Ambient => "ambient-sound",
            Self::NoiseOff => "noise-control-off",
            Self::NextPreset => "next-eq-preset",
            Self::SpeakToChat => "toggle-speak-to-chat",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::CycleNoise => "Switch between noise cancellation and ambient sound",
            Self::NoiseCancelling => "Noise cancelling",
            Self::Ambient => "Ambient sound",
            Self::NoiseOff => "Noise control off",
            Self::NextPreset => "Next equaliser preset",
            Self::SpeakToChat => "Turn Speak-to-Chat on or off",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.id() == id)
    }

    fn shortcut(self) -> NewShortcut {
        let shortcut = NewShortcut::new(self.id(), self.description());
        // Only the original shortcut suggests keys; the rest start unbound to avoid clashes.
        match self {
            Self::CycleNoise => shortcut.preferred_trigger("CTRL+ALT+n"),
            _ => shortcut,
        }
    }
}

pub enum Event {
    Binding(Option<String>),
    Error(String),
    Activated(Action),
}

pub fn start(configure: bool) -> (mpsc::Sender<()>, mpsc::UnboundedReceiver<Event>) {
    let (commands, requests) = mpsc::channel(1);
    let (events, updates) = mpsc::unbounded_channel();
    let worker_events = events.clone();
    let worker = std::thread::Builder::new()
        .name("opensoni-shortcuts".into())
        .spawn(move || {
            let run = || -> Result<(), Box<dyn std::error::Error>> {
                if configure {
                    install_desktop_entry()?;
                }
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(listen(configure, requests, &worker_events))?;
                Ok(())
            };
            if let Err(error) = run() {
                let _ = worker_events.send(Event::Error(error.to_string()));
            }
        });
    if let Err(error) = worker {
        let _ = events.send(Event::Error(error.to_string()));
    }
    (commands, updates)
}

async fn listen(
    configure: bool,
    mut commands: mpsc::Receiver<()>,
    events: &mpsc::UnboundedSender<Event>,
) -> Result<(), ashpd::Error> {
    let connection = ashpd::zbus::Connection::session().await?;
    ashpd::register_host_app_with_connection(connection.clone(), crate::APP_ID.try_into()?).await?;
    let sender = connection.unique_name().ok_or(ashpd::Error::NoResponse)?;
    // The portal scopes each session path to the creator's unique D-Bus name.
    let session_prefix = format!(
        "/org/freedesktop/portal/desktop/session/{}/",
        sender.as_str().trim_start_matches(':').replace('.', "_")
    );
    let portal = GlobalShortcuts::with_connection(connection).await?;
    let session = portal.create_session(Default::default()).await?;
    let mut activated = pin!(portal.receive_activated().await?);
    let mut released = pin!(portal.receive_deactivated().await?);
    let mut changed = pin!(portal.receive_shortcuts_changed().await?);
    let mut closed = pin!(session.receive_closed().await?);
    let listed = portal
        .list_shortcuts(&session, Default::default())
        .await?
        .response()?;
    let ours = |shortcuts: &[Shortcut]| {
        shortcuts
            .iter()
            .any(|shortcut| Action::from_id(shortcut.id()).is_some())
    };
    let mut bound = ours(listed.shortcuts());

    if bound || configure {
        let shortcuts = Action::ALL.map(Action::shortcut);
        let result = portal
            .bind_shortcuts(&session, &shortcuts, None, Default::default())
            .await?
            .response()?;
        bound = ours(result.shortcuts());
        let _ = events.send(Event::Binding(trigger(result.shortcuts())));
    } else {
        let _ = events.send(Event::Binding(None));
    }

    if !bound {
        session.close().await?;
        return Ok(());
    }
    if configure && ours(listed.shortcuts()) {
        configure_binding(&portal, &session, events).await;
    }

    // Held keys repeat activations; act once per press.
    let mut pressed = std::collections::HashSet::new();
    loop {
        tokio::select! {
            activation = activated.next() => {
                let Some(activation) = activation else { break };
                if !activation.session_handle().as_str().starts_with(&session_prefix) {
                    continue;
                }
                if let Some(action) = Action::from_id(activation.shortcut_id())
                    && pressed.insert(action.id())
                    && events.send(Event::Activated(action)).is_err()
                {
                    break;
                }
            }
            release = released.next() => {
                let Some(release) = release else { break };
                if release.session_handle().as_str().starts_with(&session_prefix) {
                    pressed.remove(release.shortcut_id());
                }
            }
            update = changed.next() => {
                let Some(update) = update else { break };
                if update.session_handle().as_str().starts_with(&session_prefix) {
                    pressed.clear();
                    let _ = events.send(Event::Binding(trigger(update.shortcuts())));
                }
            }
            request = commands.recv() => {
                if request.is_none() {
                    session.close().await?;
                    return Ok(());
                }
                configure_binding(&portal, &session, events).await;
            }
            _ = closed.next() => break,
        }
    }
    Err(ashpd::Error::NoResponse)
}

async fn configure_binding(
    portal: &GlobalShortcuts,
    session: &ashpd::desktop::Session<GlobalShortcuts>,
    events: &mpsc::UnboundedSender<Event>,
) {
    if let Err(error) = portal
        .configure_shortcuts(session, None, Default::default())
        .await
    {
        let message = if matches!(error, ashpd::Error::RequiresVersion(_, _)) {
            "Change the binding in your desktop shortcut settings".into()
        } else {
            error.to_string()
        };
        let _ = events.send(Event::Error(message));
    }
}

/// The noise cycle's keys, or how many shortcuts have keys when it has none.
fn trigger(shortcuts: &[Shortcut]) -> Option<String> {
    let keys = |action: Action| {
        shortcuts
            .iter()
            .find(|shortcut| shortcut.id() == action.id())
            .map(Shortcut::trigger_description)
            .filter(|label| !label.is_empty())
    };
    if let Some(label) = keys(Action::CycleNoise) {
        return Some(label.to_owned());
    }
    let count = Action::ALL
        .into_iter()
        .filter(|action| keys(*action).is_some())
        .count();
    (count > 0).then(|| format!("{count} set"))
}

fn desktop_entry() -> Option<PathBuf> {
    let data_dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
        })?;
    Some(
        data_dir
            .join("applications")
            .join(format!("{}.desktop", crate::APP_ID)),
    )
}

pub fn previously_requested() -> bool {
    desktop_entry().is_some_and(|path| path.is_file())
}

fn install_desktop_entry() -> io::Result<()> {
    let path =
        desktop_entry().ok_or_else(|| io::Error::other("no desktop applications directory"))?;
    if path.is_file() {
        return Ok(());
    }
    let exe = std::env::current_exe()?;
    let exe = exe
        .to_str()
        .filter(|path| !path.chars().any(char::is_control))
        .ok_or_else(|| {
            io::Error::other("OpenSoni's executable path cannot be used in a desktop entry")
        })?;
    // Exec arguments are unescaped once as desktop-entry strings, then parsed as command arguments.
    let exe = exe
        .replace('\\', r"\\\\")
        .replace('"', r#"\\""#)
        .replace('`', r"\\`")
        .replace('$', r"\\$")
        .replace('%', "%%");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut entry) => writeln!(
            entry,
            "[Desktop Entry]\nType=Application\nName=OpenSoni\nIcon=audio-headphones\nNoDisplay=true\nExec=\"{exe}\""
        ),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_keep_the_original() {
        assert_eq!(Action::CycleNoise.id(), "cycle-noise-mode");
        for action in Action::ALL {
            assert_eq!(Action::from_id(action.id()), Some(action));
        }
        assert_eq!(Action::from_id("something-else"), None);
    }
}
