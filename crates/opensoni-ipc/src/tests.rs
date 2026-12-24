use opensoni_core::Device;
use opensoni_proto::ProtocolVersion;
use opensoni_transport::DeviceInfo;
use opensoni_transport::fake::{self, XM5_FIXTURE};

use super::*;
use crate::status::{Connection, Mode, Priority};

fn line(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

fn demo_info() -> DeviceInfo {
    DeviceInfo {
        address: "AA:BB:CC:DD:EE:FF".into(),
        name: "WH-1000XM5".into(),
        version: ProtocolVersion::V2,
        connected: true,
    }
}

// The wire format is the API, so these fixtures pin it byte for byte.
#[test]
fn encodes_requests_as_versioned_json_lines() {
    assert_eq!(
        line(encode(&Request::Status).unwrap()),
        "{\"v\":1,\"type\":\"status\"}\n"
    );
    let command = Request::Command {
        device: None,
        command: Command::Noise {
            noise: Noise::Ambient {
                level: 10,
                voice_focus: false,
            },
        },
    };
    assert_eq!(
        line(encode(&command).unwrap()),
        "{\"v\":1,\"type\":\"command\",\"command\":{\"set\":\"noise\",\"noise\":{\"mode\":\"ambient\",\"level\":10,\"voice_focus\":false}}}\n"
    );
    let priority = Request::Command {
        device: Some("AA:BB:CC:DD:EE:FF".into()),
        command: Command::ConnectionPriority {
            priority: Priority::SoundQuality,
        },
    };
    assert_eq!(
        line(encode(&priority).unwrap()),
        "{\"v\":1,\"type\":\"command\",\"device\":\"AA:BB:CC:DD:EE:FF\",\"command\":{\"set\":\"connection_priority\",\"priority\":\"sound_quality\"}}\n"
    );
}

#[test]
fn decodes_requests_and_the_old_show_line() {
    assert_eq!(decode_request("show\n").unwrap(), Request::Show);
    assert_eq!(
        decode_request("{\"v\":1,\"type\":\"watch\"}").unwrap(),
        Request::Watch
    );
    assert_eq!(
        decode_request(
            "{\"v\":1,\"type\":\"command\",\"command\":{\"set\":\"eq_bands\",\"bands\":[0,-2,4]}}"
        )
        .unwrap(),
        Request::Command {
            device: None,
            command: Command::EqBands {
                clear_bass: None,
                bands: vec![0, -2, 4]
            }
        }
    );
}

#[test]
fn rejects_other_versions_and_bad_messages() {
    assert!(matches!(
        decode_request("{\"v\":2,\"type\":\"status\"}"),
        Err(Error::Version(2))
    ));
    assert!(matches!(
        decode_request("{\"type\":\"status\"}"),
        Err(Error::Json(_))
    ));
    assert!(matches!(
        decode_request("{\"v\":1,\"type\":\"reboot\"}"),
        Err(Error::Json(_))
    ));
}

#[test]
fn refuses_to_encode_oversized_messages() {
    let huge = Reply::Error {
        message: "x".repeat(MAX_MESSAGE),
    };
    assert!(matches!(encode(&huge), Err(Error::TooLong)));
}

#[test]
fn encodes_replies() {
    assert_eq!(
        line(
            encode(&Reply::Done {
                outcome: Outcome::NeedsAnswer {
                    alert: "Restart?".into()
                }
            })
            .unwrap()
        ),
        "{\"v\":1,\"type\":\"done\",\"outcome\":{\"result\":\"needs_answer\",\"alert\":\"Restart?\"}}\n"
    );
    assert_eq!(
        line(
            encode(&Reply::Status {
                status: Box::new(Status::searching("No headphones"))
            })
            .unwrap()
        ),
        "{\"v\":1,\"type\":\"status\",\"status\":{\"schema\":1,\"state\":\"searching\",\"message\":\"No headphones\",\"device\":null}}\n"
    );
}

/// Status built from the WH-1000XM5 fixture (`fake::XM5_FIXTURE`, firmware 2.5.1).
#[tokio::test]
async fn builds_status_from_the_xm5_fixture() {
    let (host, _fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    let state = device.initialize().await.unwrap();
    let status = Status::connected(&demo_info(), &state);

    assert_eq!(status.schema, status::SCHEMA);
    assert_eq!(status.state, Connection::Connected);
    let device = status.device.clone().unwrap();
    assert_eq!(device.model.as_deref(), Some("WH-1000XM5"));
    assert_eq!(device.firmware.as_deref(), Some("2.5.1"));
    assert_eq!(device.protocol.revision.as_deref(), Some("03002016"));
    assert_eq!(device.protocol.table1.len(), 33);
    assert_eq!(device.battery, Some(42));
    assert_eq!(device.codec.as_deref(), Some("LDAC"));
    assert_eq!(device.dsee, Some(true));
    let noise = device.noise.unwrap();
    assert_eq!(noise.ambient_range.map(|range| range.max), Some(20));
    assert!(matches!(
        noise.mode,
        Mode::Off | Mode::NoiseCancelling | Mode::Ambient
    ));
    let eq = device.equalizer.unwrap();
    assert_eq!(eq.presets.len(), 12);
    assert_eq!(eq.presets[8].name, "Speech");
    assert_eq!(eq.clear_bass, Some(9));
    assert_eq!(eq.bands.len(), 5);
    assert_eq!(
        device
            .general
            .iter()
            .map(|setting| setting.name.as_str())
            .collect::<Vec<_>>(),
        ["TOUCH_PANEL_SETTING", "MULTIPOINT_SETTING"]
    );

    // The schema survives a round trip through JSON.
    let json = serde_json::to_string(&status).unwrap();
    assert_eq!(serde_json::from_str::<Status>(&json).unwrap(), status);
}

/// What scripts act on: Speak-to-Chat hearing you, the headphones coming off
/// and how loud playback is.
#[tokio::test]
async fn reports_events_as_optional_fields() {
    let fixture = format!("{XM5_FIXTURE}\n0e 5a00 5b0048ff");
    let (host, fake) = fake::spawn_emulator(&fixture).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    device.initialize().await.unwrap();
    let before = Status::connected(&demo_info(), &device.state().borrow());
    let quiet = before.device.clone().unwrap();
    assert_eq!(quiet.speak_to_chat.unwrap().active, None);
    assert_eq!((quiet.worn, quiet.sound_pressure), (None, None));

    device.read_sound_pressure().await.unwrap();
    fake.notify(
        opensoni_proto::DataType::DataMdr,
        [&[0xC9, 0x01, 0x0A][..], b"unitRemove", &[0, 0]].concat(),
    );
    fake.notify(opensoni_proto::DataType::DataMdr, [0xF5, 0x0C, 0x00, 0x01]);
    let mut states = device.state();
    let state = states
        .wait_for(|state| state.speak_to_chat_active.is_some())
        .await
        .unwrap()
        .clone();
    let status = Status::connected(&demo_info(), &state);
    let json = serde_json::to_value(&status).unwrap();
    assert_eq!(json["device"]["speak_to_chat"]["active"], true);
    assert_eq!(json["device"]["worn"], false);
    assert_eq!(json["device"]["sound_pressure"], 72);

    // A status from an app without these fields still reads as "not known".
    let mut older = json;
    let device = older["device"].as_object_mut().unwrap();
    device.remove("worn");
    device.remove("sound_pressure");
    device["speak_to_chat"]
        .as_object_mut()
        .unwrap()
        .remove("active");
    let older: Status = serde_json::from_value(older).unwrap();
    assert_eq!(older, before);
}

#[cfg(unix)]
mod socket {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::sync::{mpsc, watch};

    use super::*;
    use crate::unix::{self, Claim, Client, CommandRequest, Handles};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("opensoni-ipc-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn creates_an_owner_only_directory() {
        let dir = TempDir::new("mode");
        unix::prepare_dir(&dir.0).unwrap();
        let mode = std::fs::metadata(&dir.0).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // A second call accepts the directory it made.
        unix::prepare_dir(&dir.0).unwrap();
    }

    #[test]
    fn refuses_a_shared_directory_or_a_symlink() {
        let dir = TempDir::new("shared");
        std::fs::create_dir(&dir.0).unwrap();
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(unix::prepare_dir(&dir.0), Err(Error::Insecure(_))));

        let link = TempDir::new("link");
        std::os::unix::fs::symlink(&dir.0, &link.0).unwrap();
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(unix::check_dir(&link.0), Err(Error::Insecure(_))));
        let _ = std::fs::remove_file(&link.0);
    }

    #[test]
    fn socket_file_is_owner_only_and_a_second_claim_hands_over() {
        let dir = TempDir::new("claim");
        let path = dir.0.join("app.sock");
        let Claim::First(_listener) = unix::claim(&path).unwrap() else {
            panic!("the first claim should win");
        };
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(matches!(unix::claim(&path).unwrap(), Claim::Other));
    }

    #[test]
    fn replaces_a_stale_socket() {
        let dir = TempDir::new("stale");
        unix::prepare_dir(&dir.0).unwrap();
        let path = dir.0.join("app.sock");
        // A socket file whose listener is gone, as after a crash.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert!(matches!(unix::claim(&path).unwrap(), Claim::First(_)));
    }

    struct Server {
        _dir: TempDir,
        path: PathBuf,
        shows: mpsc::UnboundedReceiver<()>,
        status: watch::Sender<Status>,
        commands: mpsc::Receiver<CommandRequest>,
    }

    async fn server(name: &str) -> Server {
        let dir = TempDir::new(name);
        let path = dir.0.join("app.sock");
        let Claim::First(listener) = unix::claim(&path).unwrap() else {
            panic!("nobody else should own a fresh socket");
        };
        listener.set_nonblocking(true).unwrap();
        let (shows, shown) = mpsc::unbounded_channel();
        let (status, status_rx) = watch::channel(Status::searching("Looking"));
        let (commands, received) = mpsc::channel(4);
        let handles = Handles {
            shows,
            status: status_rx,
            commands,
        };
        let listener = tokio::net::UnixListener::from_std(listener).unwrap();
        tokio::spawn(unix::serve(listener, handles));
        Server {
            _dir: dir,
            path,
            shows: shown,
            status,
            commands: received,
        }
    }

    #[tokio::test]
    async fn serves_status_commands_and_show() {
        let mut server = server("serve").await;
        let mut client = Client::connect(&server.path).await.unwrap().unwrap();

        assert_eq!(client.status().await.unwrap(), Status::searching("Looking"));

        client.show().await.unwrap();
        assert_eq!(server.shows.recv().await, Some(()));

        let answer = tokio::spawn(async move {
            let request = server.commands.recv().await.unwrap();
            assert_eq!(request.command, Command::Dsee { auto: false });
            request.reply.send(Ok(Outcome::Confirmed)).unwrap();
            let request = server.commands.recv().await.unwrap();
            request
                .reply
                .send(Err("Headphones disconnected".into()))
                .unwrap();
        });
        assert_eq!(
            client
                .command(None, Command::Dsee { auto: false })
                .await
                .unwrap(),
            Outcome::Confirmed
        );
        assert!(matches!(
            client.command(None, Command::AutoPause { enabled: true }).await,
            Err(Error::App(message)) if message == "Headphones disconnected"
        ));
        answer.await.unwrap();
    }

    #[tokio::test]
    async fn watch_sends_every_change() {
        let server = server("watch").await;
        let client = Client::connect(&server.path).await.unwrap().unwrap();
        let mut watch = client.watch().await.unwrap();
        assert_eq!(
            watch.next().await.unwrap(),
            Some(Status::searching("Looking"))
        );
        server
            .status
            .send_replace(Status::searching("Still looking"));
        assert_eq!(
            watch.next().await.unwrap(),
            Some(Status::searching("Still looking"))
        );
    }

    #[tokio::test]
    async fn answers_the_old_show_line_and_bad_input() {
        let mut server = server("raw").await;
        let stream = tokio::net::UnixStream::connect(&server.path).await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();

        write.write_all(b"show\n").await.unwrap();
        assert_eq!(
            lines.next_line().await.unwrap().unwrap(),
            "{\"v\":1,\"type\":\"shown\"}"
        );
        assert_eq!(server.shows.recv().await, Some(()));

        write
            .write_all(b"{\"v\":9,\"type\":\"status\"}\n")
            .await
            .unwrap();
        let reply = decode_reply(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert!(matches!(reply, Reply::Error { message } if message.contains("version 9")));

        // The connection still works after a bad request.
        write
            .write_all(b"{\"v\":1,\"type\":\"status\"}\n")
            .await
            .unwrap();
        let reply = decode_reply(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert!(matches!(reply, Reply::Status { .. }));
    }

    #[tokio::test]
    async fn hangs_up_on_oversized_messages() {
        let server = server("limit").await;
        let stream = tokio::net::UnixStream::connect(&server.path).await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();

        let oversized = vec![b'x'; MAX_MESSAGE + 10];
        // The server may hang up before reading everything, so ignore write errors.
        let _ = write.write_all(&oversized).await;
        let reply = decode_reply(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert!(matches!(reply, Reply::Error { message } if message.contains("longer than")));
        assert_eq!(lines.next_line().await.unwrap(), None);
    }

    #[tokio::test]
    async fn no_app_means_no_client() {
        let dir = TempDir::new("none");
        assert!(
            Client::connect(&dir.0.join("app.sock"))
                .await
                .unwrap()
                .is_none()
        );
        unix::prepare_dir(&dir.0).unwrap();
        assert!(
            Client::connect(&dir.0.join("app.sock"))
                .await
                .unwrap()
                .is_none()
        );
    }
}

/// `apply` runs typed commands against the emulator, as the CLI does without the app.
#[tokio::test]
async fn applies_commands_to_a_device() {
    let (host, _fake) = fake::spawn_emulator(XM5_FIXTURE).unwrap();
    let device = Device::new(host, ProtocolVersion::V2);
    device.initialize().await.unwrap();

    let outcome = apply(
        &device,
        Command::Noise {
            noise: Noise::NoiseCancelling,
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome, Outcome::Confirmed);
    apply(&device, Command::Dsee { auto: false }).await.unwrap();

    let status = Status::connected(&demo_info(), &device.state().borrow());
    let state = status.device.unwrap();
    assert_eq!(state.noise.unwrap().mode, Mode::NoiseCancelling);
    assert_eq!(state.dsee, Some(false));

    assert!(
        apply(
            &device,
            Command::NoiseButton {
                cycle: status::NoiseCycle::Unknown
            }
        )
        .await
        .is_err()
    );
}
