//! Headphone gestures that do something else than control media.

use std::cell::Cell;
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use zbus::Connection;

use crate::actions::Hands;
use crate::automation::View;
use crate::bluez::{self, Keys};
use crate::bus;
use crate::config::{Action, Actions, Config, Gesture};
use crate::headphones::{Forget, Headphones};
use crate::media::{Key, Remote};

/// Lets gestures do what the user set, on every pair of headphones that connects.
/// Never returns.
pub async fn run(
    headphones: &Headphones,
    config: watch::Receiver<Config>,
    view: &watch::Sender<View>,
) {
    let connect = async || Ok((bus::system().await?, bus::session().await?));
    run_on(headphones, config, view, connect).await;
}

/// `connect` returns the system bus and the user's session.
async fn run_on(
    headphones: &Headphones,
    config: watch::Receiver<Config>,
    view: &watch::Sender<View>,
    connect: impl AsyncFn() -> Result<(Connection, Connection), String>,
) {
    let problem = |problem| view.send_modify(|view| view.gesture_problem = problem);
    let work = async |address: &str| {
        let _forget = Forget(problem);
        let follow = async {
            let (system, session) = connect().await?;
            serve(headphones, address, config.clone(), view, system, session).await
        };
        let (Ok(reason) | Err(reason)) = follow.await;
        problem(Some(reason));
        std::future::pending().await
    };
    headphones
        .while_connected(
            config.clone(),
            |config| !config.changed_gestures().is_empty(),
            work,
        )
        .await;
}

/// Follows the gestures of one pair of headphones until something goes wrong.
/// Returns what that was.
async fn serve(
    headphones: &Headphones,
    address: &str,
    mut config: watch::Receiver<Config>,
    view: &watch::Sender<View>,
    system: Connection,
    session: Connection,
) -> Result<String, String> {
    let settings = config.clone();
    let current = || {
        let (config, view) = (settings.borrow(), view.borrow());
        let window = Duration::from_millis(config.gestures.twice_within_ms.into());
        (config.gestures_in(view.foreground.as_deref()), window)
    };
    view.send_modify(|view| view.gesture_rival = bluez::has_rival());
    let mut focus = view.subscribe();
    let (keys, wanted) = watch::channel(Keys::from(&current().0));
    let (presses, pressed) = mpsc::unbounded_channel();
    let (failures, mut failed) = mpsc::unbounded_channel();
    let keep_up = async {
        loop {
            tokio::select! {
                Ok(()) = config.changed() => {}
                Ok(()) = focus.changed() => {}
                Some(failure) = failed.recv() => {
                    view.send_modify(|view| view.gesture_problem = Some(failure));
                }
            }
            let latest = Keys::from(&current().0);
            keys.send_if_modified(|keys| std::mem::replace(keys, latest) != latest);
        }
    };
    let work = async |remote: &Remote| {
        let hands = Hands {
            headphones,
            address,
            session: session.clone(),
            remote,
            notification: Cell::new(0),
            failures,
        };
        let respond = async |gesture: Option<Gesture>, response| {
            let result = hands.respond(response).await;
            view.send_modify(|view| {
                view.last_gesture = gesture.or(view.last_gesture);
                view.gesture_problem = result.err();
            });
        };
        tokio::select! {
            reason = bluez::receive(system, address, wanted, &presses) => reason,
            () = follow(pressed, current, respond) => "There are no more keys".into(),
            never = keep_up => never,
        }
    };
    Remote::with(session.clone(), work).await
}

/// A media key from the headphones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub key: Key,
    pub at: Instant,
}

/// What to do about a gesture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Do(Action),
    /// Nothing is set for this gesture, so the key does what it always does.
    PassOn(Key),
}

/// Tells gestures apart and has `respond` deal with them one by one. `current` says
/// what they do at the moment, and how soon a second press has to follow. Ends
/// when no more presses can come.
pub async fn follow(
    mut presses: mpsc::UnboundedReceiver<Press>,
    current: impl Fn() -> (Actions, Duration),
    respond: impl AsyncFn(Option<Gesture>, Response),
) {
    let mut waiting = None;
    loop {
        let press = match waiting.take() {
            Some(press) => press,
            None => match presses.recv().await {
                Some(press) => press,
                None => return,
            },
        };
        let Some((mut gesture, twice)) = gestures(press.key) else {
            respond(None, Response::PassOn(press.key)).await;
            continue;
        };
        let (actions, window) = current();
        if actions.contains_key(&twice) {
            let until = press.at + window;
            // A press that is already waiting counts by when it was made.
            match tokio::time::timeout_at(until, presses.recv()).await {
                Ok(Some(second))
                    if second.at <= until && gestures(second.key) == gestures(press.key) =>
                {
                    gesture = twice;
                }
                Ok(other) => waiting = other,
                Err(_) => {}
            }
        }
        let response = match actions.get(&gesture) {
            Some(action) => Response::Do(action.clone()),
            None => Response::PassOn(press.key),
        };
        respond(Some(gesture), response).await;
    }
}

/// What one and two presses of a key mean.
fn gestures(key: Key) -> Option<(Gesture, Gesture)> {
    match key {
        // Headphones send whichever they think fits what is playing.
        Key::Play | Key::Pause => Some((Gesture::PlayPause, Gesture::PlayPauseTwice)),
        Key::Next => Some((Gesture::Next, Gesture::NextTwice)),
        Key::Previous => Some((Gesture::Previous, Gesture::PreviousTwice)),
        Key::Stop => None,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use opensoni_ipc::status::Mode;
    use opensoni_transport::fake::XM5_FIXTURE;

    use super::*;
    use crate::bluez::tests::Bluez;
    use crate::config::{AppProfile, Gestures, Settings};
    use crate::headphones::connected;
    use crate::media::tests::{Room, Status, status, until};
    use crate::profiles::{NoiseState, noise_state};
    use crate::testing::{Owner, wait};

    const WINDOW: Duration = Duration::from_millis(400);

    fn set(actions: &[(Gesture, Action)]) -> Actions {
        actions.iter().cloned().collect()
    }

    /// Sends made-up media keys, each after a pause in seconds, and returns what
    /// was done about them and when. `effort` is how long each response takes.
    async fn play(actions: Actions, effort: f32, keys: &[(f32, Key)]) -> Vec<(f32, Response)> {
        let (presses, inbox) = mpsc::unbounded_channel();
        let start = Instant::now();
        let log = RefCell::new(Vec::new());
        let respond = async |_, response| {
            let seconds = start.elapsed().as_secs_f32();
            log.borrow_mut()
                .push(((seconds * 10.0).round() / 10.0, response));
            wait(effort).await;
        };
        let send = async {
            for (pause, key) in keys {
                wait(*pause).await;
                let at = Instant::now();
                presses.send(Press { key: *key, at }).unwrap();
            }
            // They stay connected for a while.
            wait(1.0).await;
            drop(presses);
        };
        tokio::join!(follow(inbox, || (actions.clone(), WINDOW), respond), send);
        log.into_inner()
    }

    fn action(action: Action) -> Response {
        Response::Do(action)
    }

    #[tokio::test(start_paused = true)]
    async fn one_press_acts_at_once_when_two_mean_nothing() {
        let actions = set(&[(Gesture::Next, Action::SwitchNoise)]);
        assert_eq!(
            play(
                actions,
                0.0,
                &[(1.0, Key::Next), (0.2, Key::Next), (1.0, Key::Previous)]
            )
            .await,
            [
                (1.0, action(Action::SwitchNoise)),
                (1.2, action(Action::SwitchNoise)),
                (2.2, Response::PassOn(Key::Previous)),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn two_presses_in_time_are_a_gesture_of_their_own() {
        let actions = set(&[(Gesture::NextTwice, Action::MuteMicrophone)]);
        assert_eq!(
            play(
                actions,
                0.0,
                &[(1.0, Key::Next), (0.3, Key::Next), (0.1, Key::Next)]
            )
            .await,
            [
                (1.3, action(Action::MuteMicrophone)),
                // The third one starts over.
                (1.8, Response::PassOn(Key::Next)),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn one_press_waits_for_a_second_one_only_so_long() {
        let actions = set(&[
            (Gesture::Next, Action::SwitchNoise),
            (Gesture::NextTwice, Action::MuteMicrophone),
        ]);
        assert_eq!(
            play(actions, 0.0, &[(1.0, Key::Next), (0.6, Key::Next)]).await,
            [
                (1.4, action(Action::SwitchNoise)),
                (2.0, action(Action::SwitchNoise)),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn another_key_ends_the_wait() {
        let actions = set(&[
            (Gesture::NextTwice, Action::MuteMicrophone),
            (Gesture::Previous, Action::SwitchNoise),
        ]);
        assert_eq!(
            play(actions, 0.0, &[(1.0, Key::Next), (0.1, Key::Previous)]).await,
            [
                (1.1, Response::PassOn(Key::Next)),
                (1.1, action(Action::SwitchNoise)),
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn play_and_pause_are_the_same_gesture() {
        let actions = set(&[(Gesture::PlayPauseTwice, Action::MuteMicrophone)]);
        assert_eq!(
            play(
                actions,
                0.0,
                &[
                    (1.0, Key::Play),
                    (0.2, Key::Pause),
                    (1.0, Key::Pause),
                    (1.0, Key::Stop)
                ]
            )
            .await,
            [
                (1.2, action(Action::MuteMicrophone)),
                (2.6, Response::PassOn(Key::Pause)),
                (3.2, Response::PassOn(Key::Stop)),
            ]
        );
    }

    /// Two presses half a second apart stay two, even if both were waiting.
    #[tokio::test(start_paused = true)]
    async fn presses_that_pile_up_keep_their_timing() {
        let actions = set(&[
            (Gesture::NextTwice, Action::MuteMicrophone),
            (Gesture::Previous, Action::SwitchNoise),
        ]);
        let keys = [(1.0, Key::Previous), (0.1, Key::Next), (0.5, Key::Next)];
        assert_eq!(
            play(actions, 2.0, &keys).await,
            [
                (1.0, action(Action::SwitchNoise)),
                (3.0, Response::PassOn(Key::Next)),
                (5.0, Response::PassOn(Key::Next)),
            ]
        );
    }

    #[test]
    fn an_app_profile_has_the_last_word() {
        let mut config = Config::default();
        config.gestures.actions = set(&[
            (Gesture::Next, Action::SwitchNoise),
            (Gesture::NextTwice, Action::MuteMicrophone),
            // Not filled in yet.
            (Gesture::Previous, Action::Command(" ".into())),
        ]);
        config.app_profiles.apps.push(AppProfile {
            app: "vlc".into(),
            settings: Settings::default(),
            gestures: set(&[
                (Gesture::Next, Action::Normal),
                (Gesture::PlayPauseTwice, Action::NoiseOff),
            ]),
        });
        let usual = set(&[
            (Gesture::Next, Action::SwitchNoise),
            (Gesture::NextTwice, Action::MuteMicrophone),
        ]);
        assert_eq!(config.gestures_in(Some("vlc")), set(&[]), "it's opt-in");
        assert_eq!(config.changed_gestures(), BTreeSet::new());

        config.gestures.enabled = true;
        assert_eq!(config.gestures_in(None), usual);
        assert_eq!(
            config.gestures_in(Some("vlc")),
            usual,
            "so are app profiles"
        );

        config.app_profiles.enabled = true;
        // Counting those that only change in one app.
        assert_eq!(
            config.changed_gestures(),
            BTreeSet::from([Gesture::PlayPauseTwice, Gesture::Next, Gesture::NextTwice])
        );
        assert_eq!(config.gestures_in(Some("firefox")), usual);
        // Desktops don't agree on upper and lower case.
        assert_eq!(
            config.gestures_in(Some("VLC")),
            set(&[
                (Gesture::NextTwice, Action::MuteMicrophone),
                (Gesture::PlayPauseTwice, Action::NoiseOff),
            ])
        );
    }

    /// Everything between a key and what it does: BlueZ and a media player on a
    /// private bus, and emulated headphones.
    struct Desk {
        room: Room,
        bluez: Bluez,
        spotify: Status,
        owner: Owner,
        config: watch::Sender<Config>,
        view: watch::Sender<View>,
    }

    impl Desk {
        /// Runs `script` with these gestures turned on and music playing.
        async fn run(name: &str, actions: Actions, script: impl AsyncFnOnce(&Self)) {
            let Some(mut room) = Room::new(name) else {
                return;
            };
            let gestures = Gestures {
                enabled: true,
                actions,
                ..Gestures::default()
            };
            let (config, configs) = watch::channel(Config {
                gestures,
                ..Config::default()
            });
            let desk = Self {
                bluez: Bluez::start(&room.bus).await,
                spotify: room.player("spotify", "Playing").await,
                room,
                owner: Owner::new(),
                config,
                view: watch::Sender::default(),
            };
            let connect = async || {
                let bus = &desk.room.bus;
                Ok((bus.connect().await, bus.connect().await))
            };
            tokio::select! {
                () = run_on(&desk.owner.headphones, configs, &desk.view, connect) => {
                    panic!("it ended")
                }
                () = script(&desk) => {}
            }
        }

        fn noise(&self) -> NoiseState {
            connected(&self.owner.headphones.status.borrow())
                .and_then(noise_state)
                .unwrap()
        }

        async fn until_noise(&self, mode: Mode) {
            for _ in 0..200 {
                if self.noise().mode == mode {
                    return;
                }
                wait(0.01).await;
            }
            panic!("it's still {:?}", self.noise());
        }

        async fn until_view(&self, done: impl Fn(&View) -> bool) {
            for _ in 0..200 {
                if done(&self.view.borrow()) {
                    return;
                }
                wait(0.01).await;
            }
            panic!("it's still {:?}", self.view.borrow());
        }
    }

    #[tokio::test]
    async fn a_gesture_changes_the_headphones_instead_of_the_music() {
        let actions = set(&[
            (Gesture::Next, Action::SwitchNoise),
            (Gesture::PreviousTwice, Action::NoiseOff),
        ]);
        Desk::run("gestures", actions, async |desk| {
            let _fake = desk.owner.connect(XM5_FIXTURE).await;
            // Play and pause stay with the desktop.
            desk.bluez.until_taken(&["Next", "Previous", "Stop"]).await;
            let before = desk.noise();
            assert_eq!(before.mode, Mode::Ambient);
            desk.bluez.press("Next").await;
            desk.until_noise(Mode::NoiseCancelling).await;
            desk.bluez.press("Next").await;
            desk.until_noise(Mode::Ambient).await;
            assert_eq!(desk.noise(), before);
            desk.until_view(|view| view.last_gesture == Some(Gesture::Next))
                .await;
            assert_eq!(status(&desk.spotify), "Playing");

            // Once is still for the music, twice isn't.
            desk.bluez.press("Previous").await;
            until(&desk.spotify, "Previous").await;
            *desk.spotify.lock().unwrap() = "Playing";
            desk.bluez.press("Previous").await;
            desk.bluez.press("Previous").await;
            desk.until_noise(Mode::Off).await;
            desk.until_view(|view| view.last_gesture == Some(Gesture::PreviousTwice))
                .await;
            assert_eq!(status(&desk.spotify), "Playing");
            assert_eq!(desk.view.borrow().gesture_problem, None);
        })
        .await;
    }

    #[tokio::test]
    async fn keys_are_taken_only_while_a_gesture_needs_them() {
        let actions = set(&[(Gesture::Next, Action::SwitchNoise)]);
        Desk::run("gestures-app", actions, async |desk| {
            let _fake = desk.owner.connect(XM5_FIXTURE).await;
            desk.bluez.until_taken(&["Next", "Stop"]).await;

            desk.config.send_modify(|config| {
                config.app_profiles.enabled = true;
                config.app_profiles.apps.push(AppProfile {
                    app: "zoom".into(),
                    settings: Settings::default(),
                    gestures: set(&[
                        (Gesture::PlayPause, Action::NoiseOff),
                        (Gesture::Next, Action::Normal),
                    ]),
                });
            });
            let front = |app: Option<&str>| {
                let app = app.map(str::to_owned);
                desk.view.send_modify(|view| view.foreground = app);
            };
            front(Some("zoom"));
            desk.bluez.until_taken(&["Pause", "Play", "Stop"]).await;
            desk.bluez.press("Pause").await;
            desk.until_noise(Mode::Off).await;
            front(None);
            desk.bluez.until_taken(&["Next", "Stop"]).await;

            // With none left, BlueZ needs no player at all.
            desk.config.send_modify(|config| {
                config.gestures.actions.clear();
                config.app_profiles.enabled = false;
            });
            desk.bluez.until_gone().await;
        })
        .await;
    }

    #[tokio::test]
    async fn a_command_neither_waits_nor_fails_in_silence() {
        let command = |command: &str| Action::Command(command.into());
        Desk::run("gestures-command", Actions::new(), async |desk| {
            let _fake = desk.owner.connect(XM5_FIXTURE).await;
            let note = desk.room.bus.dir.0.join("note");
            let write = format!("echo done > {}; exit 3", note.display());
            desk.config.send_modify(|config| {
                config.gestures.actions = set(&[
                    (Gesture::Next, command("sleep 3")),
                    (Gesture::Previous, command(&write)),
                    (Gesture::PlayPause, Action::NoiseOff),
                ]);
            });
            let all = ["Next", "Pause", "Play", "Previous", "Stop"];
            desk.bluez.until_taken(&all).await;
            desk.bluez.press("Next").await;
            desk.bluez.press("Previous").await;
            desk.until_view(|view| {
                view.gesture_problem.as_deref() == Some("The command failed: exit status: 3")
            })
            .await;
            assert_eq!(std::fs::read_to_string(note).unwrap(), "done\n");

            // The next one that works clears it.
            desk.bluez.press("Play").await;
            desk.until_noise(Mode::Off).await;
            desk.until_view(|view| view.gesture_problem.is_none()).await;
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn says_why_gestures_will_not_arrive() {
        let owner = Owner::new();
        let (config, configs) = watch::channel(Config::default());
        config.send_modify(|config| {
            config.gestures.enabled = true;
            config.gestures.actions = set(&[(Gesture::Next, Action::SwitchNoise)]);
        });
        let view = watch::Sender::<View>::default();
        let problem = || view.borrow().gesture_problem.clone();
        let connect = async || Err("There is no bus".into());
        let script = async {
            wait(1.0).await;
            assert_eq!(problem(), None, "nothing is connected yet");
            let _fake = owner.connect(XM5_FIXTURE).await;
            wait(1.0).await;
            assert_eq!(problem().as_deref(), Some("There is no bus"));
            config.send_modify(|config| config.gestures.enabled = false);
            wait(1.0).await;
            assert_eq!(problem(), None);
        };
        tokio::select! {
            () = run_on(&owner.headphones, configs, &view, connect) => panic!("it ended"),
            () = script => {}
        }
    }
}
