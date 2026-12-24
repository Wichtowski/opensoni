//! Automation against the fake WH-1000XM5, with made-up desktop events.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opensoni_core::Device;
use opensoni_ipc::status::Mode;
use opensoni_ipc::{Noise, Outcome, Status};
use opensoni_proto::{DataType, ProtocolVersion};
use opensoni_transport::DeviceInfo;
use opensoni_transport::fake::{self, EmulatorHandle, XM5_FIXTURE};
use tokio::io::DuplexStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::*;
use crate::config::{AppProfile, AppProfiles, Settings};
use crate::headphones::{self, Request};
use crate::profiles::Restore;
use crate::store::{self, tests::TempDir};

const ADDRESS: &str = "AA:BB:CC:DD:EE:FF";
const OPENSONI: &str = "io.github.opensoni";
const MEETING: &str = "us.zoom.Zoom";
const SPEECH: u8 = 0x17;
/// What the captured XM5 was set to: ambient sound at 20 and a custom preset.
const ORIGINAL: (Mode, u8, u8) = (Mode::Ambient, 20, 0xA2);

/// Does what the app's device thread does: publishes the status and runs requests.
async fn serve(
    device: Device<DuplexStream>,
    status: watch::Sender<Status>,
    mut requests: mpsc::Receiver<Request>,
) {
    let info = DeviceInfo {
        address: ADDRESS.into(),
        name: "WH-1000XM5".into(),
        version: ProtocolVersion::V2,
        connected: true,
    };
    device.initialize().await.unwrap();
    let mut states = device.state();
    loop {
        status.send_replace(Status::connected(&info, &states.borrow_and_update()));
        tokio::select! {
            request = requests.recv() => {
                let Some(request) = request else { return };
                assert_eq!(request.address, ADDRESS);
                let result = headphones::run(&device, request.ask).await;
                status.send_replace(Status::connected(&info, &states.borrow_and_update()));
                let _ = request
                    .reply
                    .send(result.map(Outcome::from).map_err(|error| error.to_string()));
            }
            changed = states.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
    }
}

struct Bench {
    fake: EmulatorHandle,
    status: watch::Receiver<Status>,
    focus: mpsc::UnboundedSender<Option<String>>,
    sound: watch::Sender<Sound>,
    config: watch::Sender<Config>,
    quit: watch::Sender<bool>,
    view: watch::Receiver<View>,
    profiles: JoinHandle<()>,
    restore_file: PathBuf,
    _dir: TempDir,
}

impl Bench {
    async fn new(name: &str, fixture: &str, config: Config) -> Self {
        let dir = TempDir::new(name);
        let restore_file = dir.0.join("restore.json");
        let (host, fake) = fake::spawn_emulator(fixture).unwrap();
        let (status, mut updates) = watch::channel(Status::searching("Looking"));
        let (requests, inbox) = mpsc::channel(4);
        tokio::spawn(serve(Device::new(host, ProtocolVersion::V2), status, inbox));
        updates.wait_for(|s| s.device.is_some()).await.unwrap();

        let (focus, focus_events) = mpsc::unbounded_channel();
        let (sound, sound_changes) = watch::channel(Sound::default());
        let (config, config_updates) = watch::channel(config);
        let (quit, quitting) = watch::channel(false);
        let (view, view_updates) = watch::channel(View::default());
        let inputs = ProfileInputs {
            headphones: Headphones {
                status: updates.clone(),
                requests,
            },
            config: config_updates,
            focus: focus_events,
            sound: sound_changes,
            quit: quitting,
            restore_file: Some(restore_file.clone()),
        };
        let profiles = tokio::spawn(run_profiles(inputs, OPENSONI, view));
        Self {
            fake,
            status: updates,
            focus,
            sound,
            config,
            quit,
            view: view_updates,
            profiles,
            restore_file,
            _dir: dir,
        }
    }

    fn focus(&self, app: &str) {
        self.focus.send(Some(app.into())).unwrap();
    }

    /// The apps that record from a microphone now.
    fn record(&self, apps: &[&str]) {
        let recording = apps.iter().map(|app| app.to_string()).collect();
        self.sound.send_modify(|sound| sound.recording = recording);
    }

    /// The noise mode, its ambient level and the EQ preset.
    fn sound(&self) -> (Mode, u8, u8) {
        let status = self.status.borrow();
        let device = status.device.as_ref().unwrap();
        let noise = device.noise.unwrap();
        let preset = device.equalizer.as_ref().unwrap().preset.id;
        (noise.mode, noise.ambient_level, preset)
    }

    /// Writes that reached the headphones: noise and equaliser, in order.
    fn writes(&self) -> Vec<Vec<u8>> {
        self.fake
            .received()
            .into_iter()
            .filter(|frame| frame.data_type == DataType::DataMdr)
            .map(|frame| frame.payload)
            .filter(|payload| matches!(payload.first(), Some(0x68 | 0x58)))
            .collect()
    }
}

/// Gives the tasks time to act. The clock is paused, so this is instant.
async fn wait(seconds: u64) {
    tokio::time::sleep(Duration::from_secs(seconds)).await;
}

fn meeting_profile() -> Config {
    Config {
        app_profiles: AppProfiles {
            enabled: true,
            apps: vec![AppProfile {
                app: MEETING.into(),
                settings: Settings {
                    noise: Some(Noise::Ambient {
                        level: 12,
                        voice_focus: true,
                    }),
                    eq_preset: Some(SPEECH),
                },
            }],
        },
        ..Config::default()
    }
}

#[tokio::test(start_paused = true)]
async fn a_focused_app_gets_its_profile_and_gives_everything_back() {
    let mut bench = Bench::new("profile", XM5_FIXTURE, meeting_profile()).await;
    assert_eq!(bench.sound(), ORIGINAL);

    // Switching windows quickly changes nothing.
    for app in [MEETING, "firefox", MEETING, "firefox"] {
        bench.focus(app);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    wait(2).await;
    assert_eq!(bench.writes(), Vec::<Vec<u8>>::new());

    bench.focus(MEETING);
    wait(3).await;
    assert_eq!(bench.sound(), (Mode::Ambient, 12, SPEECH));
    assert_eq!(
        bench.view.borrow_and_update().active,
        Some(Active::App(MEETING.into()))
    );
    // Enough is on disk to repair the headphones should the app die now.
    let (saved, _) = store::load::<Restore>(&bench.restore_file);
    assert!(saved.contains_key(ADDRESS));

    bench.focus("firefox");
    wait(3).await;
    assert_eq!(bench.sound(), ORIGINAL);
    let view = bench.view.borrow_and_update().clone();
    assert_eq!(view.active, None);
    assert_eq!(view.recent_apps, ["firefox", MEETING]);
    assert_eq!(view.profile_problem, None);
    let (saved, _) = store::load::<Restore>(&bench.restore_file);
    assert!(saved.is_empty());
    // One write per setting on the way in and on the way out.
    assert_eq!(bench.writes().len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_call_gets_noise_cancelling_and_a_voice_equaliser() {
    let bench = Bench::new("call", XM5_FIXTURE, Config::default()).await;
    bench.record(&["Zoom"]);
    wait(3).await;
    assert_eq!(bench.sound(), ORIGINAL, "the call profile is opt-in");

    bench
        .config
        .send_modify(|config| config.call_profile.enabled = true);
    wait(3).await;
    assert_eq!(bench.sound(), (Mode::NoiseCancelling, 20, SPEECH));
    let view = bench.view.borrow().clone();
    assert_eq!(view.active, Some(Active::Call));
    assert_eq!(view.recording, ["Zoom"]);
    bench.record(&[]);
    wait(5).await;
    assert_eq!(bench.sound(), ORIGINAL);
    assert_eq!(bench.view.borrow().recording, [""; 0]);
}

#[tokio::test(start_paused = true)]
async fn quitting_puts_everything_back_first() {
    let mut bench = Bench::new("quit", XM5_FIXTURE, meeting_profile()).await;
    bench.focus(MEETING);
    wait(3).await;
    assert_eq!(bench.sound(), (Mode::Ambient, 12, SPEECH));
    bench.quit.send_replace(true);
    (&mut bench.profiles).await.unwrap();
    assert_eq!(bench.sound(), ORIGINAL);
}

/// The user never saw the question, so OpenSoni takes its own change back
/// instead of agreeing to something.
#[tokio::test(start_paused = true)]
async fn a_question_from_the_headphones_is_declined() {
    // The emulator confirms every EQ write it holds a reply for. Without one, the
    // equaliser's state comes from a notification and the question decides.
    let fixture = XM5_FIXTURE
        .lines()
        .filter(|line| !line.starts_with("0c 5600 "))
        .collect::<Vec<_>>()
        .join("\n");
    let mut config = meeting_profile();
    config.app_profiles.apps[0].settings.noise = None;
    let bench = Bench::new("question", &fixture, config).await;
    bench.fake.notify(
        DataType::DataMdr,
        [0x59, 0x00, 0xA2, 0x06, 0x13, 0x0A, 0x0A, 0x0C, 0x0E, 0x10],
    );
    wait(1).await;
    assert_eq!(bench.sound(), ORIGINAL);
    bench.focus(MEETING);
    // Answer the EQ write with a question instead of a confirmation.
    let asked = |bench: &Bench| {
        bench
            .writes()
            .iter()
            .any(|payload| payload.first() == Some(&0x58))
    };
    for _ in 0..5_000 {
        if asked(&bench) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(asked(&bench), "no EQ write");
    bench
        .fake
        .notify(DataType::DataMdr, [0x99, 0x00, 0x08, 0x01]);
    wait(10).await;
    let answers: Vec<_> = bench
        .fake
        .received()
        .into_iter()
        .filter(|frame| frame.payload.first() == Some(&0x98))
        .map(|frame| frame.payload)
        .collect();
    assert_eq!(answers, [[0x98, 0x00, 0x08, 0x00]]);
    let problem = bench.view.borrow().profile_problem.clone().unwrap();
    assert!(problem.contains("battery consumption"), "{problem}");
    // It isn't asked again and again.
    assert_eq!(bench.writes().len(), 1);
}

/// Notes when it ends, however that happens.
struct Running<'a>(&'a RefCell<Vec<String>>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().push("stopped".into());
    }
}

#[tokio::test(start_paused = true)]
async fn a_watcher_runs_only_while_a_feature_needs_it() {
    let (config, updates) = watch::channel(Config::default());
    let log = RefCell::new(Vec::new());
    let watcher = async || {
        log.borrow_mut().push("started".to_owned());
        let _running = Running(&log);
        wait(60).await;
        "it broke".to_owned()
    };
    let problem = |problem: Option<String>| {
        log.borrow_mut()
            .push(problem.unwrap_or_else(|| "no problem".into()));
    };
    let script = async {
        wait(100).await;
        assert_eq!(log.take(), ["no problem"]);
        config.send_modify(|config| config.app_profiles.enabled = true);
        wait(61).await;
        assert_eq!(log.take(), ["started", "no problem", "stopped", "it broke"]);
        // It gets another chance, but not right away.
        wait(20).await;
        assert!(log.borrow().is_empty(), "{log:?}");
        wait(15).await;
        assert_eq!(log.take(), ["started", "no problem"]);
        config.send_modify(|config| config.app_profiles.enabled = false);
        wait(200).await;
        assert_eq!(log.take(), ["stopped", "no problem"]);
    };
    let needed = |config: &Config| config.app_profiles.enabled;
    tokio::select! {
        () = supervise(updates, needed, async || Ok(()), watcher, problem) => {
            panic!("the supervisor ended");
        }
        () = script => {}
    }
}

/// A watcher that can't work at all keeps showing why, without a flicker at
/// every attempt.
#[tokio::test(start_paused = true)]
async fn a_watcher_that_never_works_keeps_its_reason() {
    let mut config = Config::default();
    config.app_profiles.enabled = true;
    let (_config, updates) = watch::channel(config);
    let problems = RefCell::new(Vec::new());
    let watcher = async || "no such thing here".to_owned();
    tokio::select! {
        () = supervise(updates, |_| true, async || Ok(()), watcher, |problem| problems.borrow_mut().push(problem)) => {
            panic!("the supervisor ended");
        }
        () = wait(70) => {}
    }
    let problems = problems.take();
    assert_eq!(problems.len(), 3, "{problems:?}");
    assert!(problems.iter().all(Option::is_some), "{problems:?}");
}

/// A switch with a problem can't be turned on. So while a feature is off, only
/// what stands in its way now counts, not how it failed the last time.
#[tokio::test(start_paused = true)]
async fn a_feature_that_failed_can_be_turned_on_again() {
    let (config, updates) = watch::channel(Config::default());
    let shown = RefCell::new(None);
    let possible = RefCell::new(Err("no such desktop".to_owned()));
    let watcher = async || "it broke".to_owned();
    let script = async {
        wait(1).await;
        assert_eq!(shown.borrow().as_deref(), Some("no such desktop"));
        *possible.borrow_mut() = Ok(());
        config.send_modify(|config| config.app_profiles.enabled = true);
        wait(1).await;
        assert_eq!(shown.borrow().as_deref(), Some("it broke"));
        config.send_modify(|config| config.app_profiles.enabled = false);
        wait(1).await;
        assert_eq!(*shown.borrow(), None);
    };
    let needed = |config: &Config| config.app_profiles.enabled;
    let check = async || possible.borrow().clone();
    let problem = |problem| drop(shown.replace(problem));
    tokio::select! {
        () = supervise(updates, needed, check, watcher, problem) => panic!("the supervisor ended"),
        () = script => {}
    }
}

#[test]
fn quitting_waits_for_the_work_but_not_forever() {
    let done = Arc::new(AtomicBool::new(false));
    let automation = Automation::spawn({
        let done = done.clone();
        async move |mut quit| {
            let _ = quit.wait_for(|quit| *quit).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
            done.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    automation.quit_within(Duration::from_secs(10));
    assert!(done.load(Ordering::Relaxed));

    let stuck = Automation::spawn(async |_| std::future::pending().await).unwrap();
    let asked = std::time::Instant::now();
    stuck.quit_within(Duration::from_millis(50));
    let waited = asked.elapsed();
    assert!(waited >= Duration::from_millis(50), "{waited:?}");
    assert!(waited < Duration::from_secs(5), "{waited:?}");
}
