//! Muting the microphone, with the tools that come with the sound server.

use std::collections::HashMap;
use std::io;
use std::process::{Command, Output};
use std::time::Duration;

use zbus::{Connection, Proxy, Variant};

/// How long a tool may take. They don't return while the sound server hangs.
const LIMIT: Duration = Duration::from_secs(3);

/// How to use one of the tools.
struct Tool {
    program: &'static str,
    toggle: &'static [&'static str],
    ask: &'static [&'static str],
    /// What the answer starts with. Anything else is an error message.
    answer: &'static str,
    /// What it contains while the microphone is muted.
    muted: &'static str,
}

/// PipeWire's session manager has one, and PulseAudio another.
const TOOLS: [Tool; 2] = [
    Tool {
        program: "wpctl",
        toggle: &["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"],
        ask: &["get-volume", "@DEFAULT_AUDIO_SOURCE@"],
        answer: "Volume: ",
        muted: "[MUTED]",
    },
    Tool {
        program: "pactl",
        toggle: &["set-source-mute", "@DEFAULT_SOURCE@", "toggle"],
        ask: &["get-source-mute", "@DEFAULT_SOURCE@"],
        answer: "Mute: ",
        muted: "yes",
    },
];

/// Mutes the default microphone, or unmutes it. Returns whether it's muted now.
pub async fn toggle() -> Result<bool, String> {
    toggle_with(async |program, args| {
        // `pactl` translates its answers.
        let run = move || Command::new(program).args(args).env("LC_ALL", "C").output();
        let finished = tokio::task::spawn_blocking(run);
        match tokio::time::timeout(LIMIT, finished).await {
            Ok(output) => output.map_err(io::Error::other)?,
            Err(_) => Err(io::Error::other("the sound server doesn't answer")),
        }
    })
    .await
}

async fn toggle_with(
    run: impl AsyncFn(&'static str, &'static [&'static str]) -> io::Result<Output>,
) -> Result<bool, String> {
    for tool in TOOLS {
        match toggle_by(&tool, &run).await {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => return result.map_err(|error| format!("{}: {error}", tool.program)),
        }
    }
    Err("Muting needs wpctl or pactl, and neither is installed".into())
}

async fn toggle_by(
    tool: &Tool,
    run: impl AsyncFn(&'static str, &'static [&'static str]) -> io::Result<Output>,
) -> io::Result<bool> {
    let mut output = run(tool.program, tool.toggle).await?;
    if output.status.success() {
        output = run(tool.program, tool.ask).await?;
    }
    // The status alone says little: `wpctl` ends well even without a microphone.
    match String::from_utf8_lossy(&output.stdout).strip_prefix(tool.answer) {
        Some(state) => Ok(state.contains(tool.muted)),
        None => {
            let reason = String::from_utf8_lossy(&output.stderr);
            Err(io::Error::other(reason.trim()))
        }
    }
}

/// Shows whether the microphone is muted, in place of the notification with the ID
/// `last`. Returns the new one's ID.
pub async fn tell(session: &Connection, muted: bool, last: u32) -> Result<u32, String> {
    let (title, icon) = if muted {
        ("Microphone muted", "microphone-sensitivity-muted-symbolic")
    } else {
        ("Microphone on", "microphone-sensitivity-high-symbolic")
    };
    let service = "org.freedesktop.Notifications";
    let no_buttons = Vec::<&str>::new();
    // It's old news soon, so desktops shouldn't keep it in their list.
    let hints = HashMap::from([("transient", Variant::from(true))]);
    let notification = ("OpenSoni", last, icon, title, "", no_buttons, hints, -1);
    let show = async {
        Proxy::new(session, service, "/org/freedesktop/Notifications", service)
            .await?
            .call("Notify", &notification)
            .await
    };
    show.await
        .map_err(|error: zbus::Error| format!("The notification didn't show: {error}"))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use tokio::sync::mpsc;
    use zbus::OwnedVariant;

    use super::*;
    use crate::private_bus::PrivateBus;

    fn output(code: i32, stdout: &str, stderr: &str) -> io::Result<Output> {
        Ok(Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: stdout.into(),
            stderr: stderr.into(),
        })
    }

    fn not_installed() -> io::Result<Output> {
        Err(io::ErrorKind::NotFound.into())
    }

    /// WirePlumber's tool.
    #[tokio::test]
    async fn mutes_the_default_microphone_and_unmutes_it() {
        let muted = Cell::new(false);
        let wpctl = async |program, args: &[&str]| match (program, args) {
            ("wpctl", ["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"]) => {
                muted.set(!muted.get());
                output(0, "", "")
            }
            ("wpctl", ["get-volume", "@DEFAULT_AUDIO_SOURCE@"]) if muted.get() => {
                output(0, "Volume: 0.45 [MUTED]\n", "")
            }
            ("wpctl", ["get-volume", "@DEFAULT_AUDIO_SOURCE@"]) => output(0, "Volume: 0.45\n", ""),
            _ => panic!("{program} {args:?}"),
        };
        assert_eq!(toggle_with(wpctl).await, Ok(true));
        assert_eq!(toggle_with(wpctl).await, Ok(false));
    }

    #[tokio::test]
    async fn pulseaudio_has_a_tool_of_its_own() {
        let muted = Cell::new(false);
        let pactl = async |program, args: &[&str]| match (program, args) {
            ("wpctl", _) => not_installed(),
            ("pactl", ["set-source-mute", "@DEFAULT_SOURCE@", "toggle"]) => {
                muted.set(!muted.get());
                output(0, "", "")
            }
            ("pactl", ["get-source-mute", "@DEFAULT_SOURCE@"]) if muted.get() => {
                output(0, "Mute: yes\n", "")
            }
            ("pactl", ["get-source-mute", "@DEFAULT_SOURCE@"]) => output(0, "Mute: no\n", ""),
            _ => panic!("{program} {args:?}"),
        };
        assert_eq!(toggle_with(pactl).await, Ok(true));
        assert_eq!(toggle_with(pactl).await, Ok(false));
    }

    #[tokio::test]
    async fn says_why_it_does_not_work() {
        assert_eq!(
            toggle_with(async |_, _| not_installed()).await,
            Err("Muting needs wpctl or pactl, and neither is installed".into())
        );
        // What wpctl 0.4.17 prints without a microphone, and that it's fine with that.
        let reason = "Translate ID error: '-1' is not a valid ID (returned by default-nodes-api)";
        let no_microphone = async |_, args: &[&str]| {
            let code = if args[0] == "set-mute" { 3 } else { 0 };
            output(code, "", &format!("{reason}\n\n"))
        };
        assert_eq!(
            toggle_with(no_microphone).await,
            Err(format!("wpctl: {reason}"))
        );
    }
    /// Notes the title of each notification and the ID of the one it replaces.
    struct Notifications(mpsc::UnboundedSender<(String, u32)>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Notifications {
        #[allow(clippy::too_many_arguments, reason = "that's the interface")]
        fn notify(
            &self,
            app_name: String,
            replaces_id: u32,
            _app_icon: String,
            summary: String,
            _body: String,
            _actions: Vec<String>,
            hints: HashMap<String, OwnedVariant>,
            _expire_timeout: i32,
        ) -> u32 {
            assert_eq!(app_name, "OpenSoni");
            assert_eq!(bool::try_from(&hints["transient"]), Ok(true));
            self.0.send((summary, replaces_id)).unwrap();
            replaces_id + 7
        }
    }

    #[tokio::test]
    async fn the_latest_state_replaces_the_one_before() {
        let Some(bus) = PrivateBus::start("microphone") else {
            return;
        };
        let session = bus.connect().await;
        let silent = tell(&session, true, 0).await.unwrap_err();
        assert!(
            silent.starts_with("The notification didn't show: "),
            "{silent}"
        );

        let desktop = bus.connect().await;
        let (shown, mut notifications) = mpsc::unbounded_channel();
        let server = desktop.object_server();
        let path = "/org/freedesktop/Notifications";
        server.at(path, Notifications(shown)).await.unwrap();
        let name = "org.freedesktop.Notifications";
        desktop.request_name(name).await.unwrap();
        let first = tell(&session, true, 0).await.unwrap();
        tell(&session, false, first).await.unwrap();
        assert_eq!(
            [notifications.recv().await, notifications.recv().await],
            [
                Some(("Microphone muted".into(), 0)),
                Some(("Microphone on".into(), 7)),
            ]
        );
    }
}
