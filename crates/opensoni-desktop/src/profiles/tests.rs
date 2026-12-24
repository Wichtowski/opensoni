//! Made-up focus changes, microphone use and headphones drive the engine here.

use opensoni_ipc::Noise;
use serde_json::json;

use super::*;
use crate::config::{AppProfile, AppProfiles, CallProfile, Settings};

const OPENSONI: &str = "io.github.opensoni";
const MEETING: &str = "us.zoom.Zoom";
const GAME: &str = "steam_app_620";
const SPEECH: u8 = 0x17;
const BASS: u8 = 0x16;

const NC: NoiseState = NoiseState {
    mode: Mode::NoiseCancelling,
    ambient_level: 10,
    voice_focus: false,
};

fn ambient(ambient_level: u8, voice_focus: bool) -> NoiseState {
    NoiseState {
        mode: Mode::Ambient,
        ambient_level,
        voice_focus,
    }
}

/// Ambient and a voice EQ for meetings, noise cancelling for a game.
fn config() -> Config {
    let app = |app: &str, noise, eq_preset| AppProfile {
        app: app.into(),
        settings: Settings { noise, eq_preset },
        gestures: Default::default(),
    };
    Config {
        app_profiles: AppProfiles {
            enabled: true,
            apps: vec![
                app(
                    MEETING,
                    Some(Noise::Ambient {
                        level: 18,
                        voice_focus: true,
                    }),
                    Some(SPEECH),
                ),
                app(GAME, Some(Noise::NoiseCancelling), None),
            ],
        },
        ..Config::default()
    }
}

/// The engine with a pair of headphones that does what it's told.
struct Desk {
    engine: Engine,
    now: Instant,
    address: &'static str,
    connected: bool,
    noise: NoiseState,
    /// What the headphones make of the noise setting they are given.
    takes: fn(NoiseState) -> NoiseState,
    eq_preset: u8,
    eq_available: bool,
    /// Every change written, in order.
    written: Vec<Change>,
    /// How the next changes end instead of being applied.
    failures: Vec<Written>,
}

impl Desk {
    fn new(config: Config) -> Self {
        Self::with_restore(config, Restore::new())
    }

    fn with_restore(config: Config, restore: Restore) -> Self {
        let mut desk = Self {
            engine: Engine::new(config, restore, OPENSONI),
            now: Instant::now(),
            address: "AA:BB:CC:DD:EE:FF",
            connected: true,
            noise: NC,
            takes: |noise| noise,
            eq_preset: 0,
            eq_available: true,
            written: Vec::new(),
            failures: Vec::new(),
        };
        desk.settle();
        desk
    }

    fn status(&self) -> Status {
        if !self.connected {
            return Status::searching("Looking for Sony headphones");
        }
        serde_json::from_value(json!({
            "schema": 1,
            "state": "connected",
            "device": {
                "address": self.address,
                "name": "WH-1000XM5",
                "protocol": {"version": "v2", "table1": [], "table2": [], "no_reply": []},
                "batteries": {},
                "general": [],
                "noise": self.noise,
                "equalizer": {
                    "available": self.eq_available,
                    "preset": {"id": self.eq_preset, "name": ""},
                    "presets": [
                        {"id": 0, "name": "Off"},
                        {"id": BASS, "name": "Bass Boost"},
                        {"id": SPEECH, "name": "Speech"},
                    ],
                    "max_level": 10,
                    "bands": [],
                    "editable": false,
                },
            },
        }))
        .unwrap()
    }

    /// Runs the engine until it has nothing left to do right now.
    fn settle(&mut self) {
        self.engine.status(&self.status());
        for _ in 0..10 {
            let Some(change) = self.engine.poll(self.now) else {
                let deadline = self.engine.deadline();
                assert!(deadline.is_none_or(|at| at > self.now), "it never rests");
                return;
            };
            self.written.push(change);
            let written = if self.failures.is_empty() {
                match change {
                    Change::Noise(noise) => self.noise = (self.takes)(noise),
                    Change::EqPreset(preset) => self.eq_preset = preset,
                }
                Written::Confirmed
            } else {
                self.failures.remove(0)
            };
            self.engine.status(&self.status());
            self.engine.finished(written, self.now);
        }
        panic!("the engine keeps writing: {:?}", self.written);
    }

    fn focus(&mut self, app: &str) {
        self.engine.focus(Some(app.into()), self.now);
        self.settle();
    }

    fn microphone(&mut self, in_use: bool) {
        self.engine.microphone(in_use, self.now);
        self.settle();
    }

    fn wait(&mut self, time: Duration) {
        self.now += time;
        self.settle();
    }

    /// Focus an app and leave it there.
    fn work_in(&mut self, app: &str) {
        self.focus(app);
        self.wait(FOCUS_DELAY);
    }

    fn sound(&self) -> (NoiseState, u8) {
        (self.noise, self.eq_preset)
    }
}

#[test]
fn a_profile_starts_once_the_focus_settles() {
    let mut desk = Desk::new(config());
    desk.focus(MEETING);
    assert_eq!(desk.engine.deadline(), Some(desk.now + FOCUS_DELAY));
    desk.wait(FOCUS_DELAY / 2);
    // Passing through another window starts the wait again.
    desk.focus("org.gnome.Nautilus");
    desk.focus(MEETING);
    desk.wait(FOCUS_DELAY / 2);
    assert_eq!(desk.written, []);
    assert_eq!(desk.engine.active(), None);

    desk.wait(FOCUS_DELAY / 2);
    assert_eq!(desk.engine.active(), Some(Active::App(MEETING.into())));
    assert_eq!(desk.sound(), (ambient(18, true), SPEECH));
    assert_eq!(desk.engine.deadline(), None);
}

#[test]
fn leaving_the_app_puts_everything_back() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    // A quick look at another window doesn't end the profile.
    desk.focus("firefox");
    desk.wait(FOCUS_DELAY / 2);
    desk.focus(MEETING);
    desk.wait(FOCUS_DELAY * 2);
    assert_eq!(desk.written.len(), 2);

    desk.work_in("firefox");
    // The stored ambient level comes back too, not just the mode.
    assert_eq!(desk.sound(), (NC, 0));
    assert_eq!(desk.engine.active(), None);
    assert!(desk.engine.restore().is_empty());
}

#[test]
fn a_change_the_user_makes_stays() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    assert_eq!(desk.sound(), (ambient(18, true), SPEECH));
    // From the headphones' button, the app or the CLI: it all looks the same.
    desk.noise = NC;
    desk.settle();
    assert_eq!(desk.noise, NC, "the profile must not fight the user");
    desk.noise = ambient(5, false);
    desk.settle();

    desk.work_in("firefox");
    assert_eq!(desk.sound(), (ambient(5, false), 0));
}

#[test]
fn the_next_profile_keeps_the_first_original() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    assert_eq!(desk.sound(), (ambient(18, true), SPEECH));
    desk.work_in(GAME);
    // The game's profile leaves the equaliser alone, so that goes back now.
    assert_eq!(desk.noise.mode, Mode::NoiseCancelling);
    assert_eq!(desk.eq_preset, 0);
    desk.work_in("firefox");
    assert_eq!(desk.sound(), (NC, 0));
}

#[test]
fn a_new_profile_starts_even_after_the_user_changed_the_last_one() {
    let mut config = config();
    config.app_profiles.apps[1].settings = config.app_profiles.apps[0].settings;
    let mut desk = Desk::new(config);
    desk.work_in(MEETING);
    desk.noise = ambient(3, false);
    desk.settle();
    desk.work_in(GAME);
    assert_eq!(desk.noise, ambient(18, true));
    // What the user picked is the value to go back to now.
    desk.work_in("firefox");
    assert_eq!(desk.sound(), (ambient(3, false), 0));
}

#[test]
fn a_call_takes_over_from_the_focused_app() {
    let mut config = config();
    config.call_profile = CallProfile {
        enabled: true,
        settings: Settings {
            noise: Some(Noise::NoiseCancelling),
            eq_preset: Some(BASS),
        },
    };
    let mut desk = Desk::new(config);
    desk.work_in(MEETING);
    desk.microphone(true);
    assert_eq!(desk.engine.active(), Some(Active::App(MEETING.into())));
    desk.wait(CALL_START_DELAY);
    assert_eq!(desk.engine.active(), Some(Active::Call));
    assert_eq!(desk.noise.mode, Mode::NoiseCancelling);
    assert_eq!(desk.eq_preset, BASS);

    // Muting closes the microphone in some apps; that isn't the end of the call.
    desk.microphone(false);
    desk.wait(CALL_END_DELAY / 2);
    desk.microphone(true);
    desk.wait(CALL_END_DELAY);
    assert_eq!(desk.engine.active(), Some(Active::Call));

    desk.microphone(false);
    desk.wait(CALL_END_DELAY);
    assert_eq!(desk.sound(), (ambient(18, true), SPEECH));
    desk.work_in("firefox");
    assert_eq!(desk.sound(), (NC, 0));
}

/// Hands-free calls can switch the equaliser off. Once it's back, the call is over,
/// and changing it for the last few seconds would only be heard as a hiccup.
#[test]
fn a_profile_that_is_about_to_end_starts_nothing_new() {
    let mut config = config();
    config.call_profile.enabled = true;
    let mut desk = Desk::new(config);
    desk.noise = ambient(3, false);
    desk.eq_available = false;
    // Something that is still to be tried again doesn't happen either.
    desk.failures = vec![Written::Failed];
    desk.microphone(true);
    desk.wait(CALL_START_DELAY);
    assert_eq!(desk.engine.active(), Some(Active::Call));
    desk.microphone(false);
    desk.eq_available = true;
    desk.wait(RETRY_DELAY);
    assert_eq!(desk.sound(), (ambient(3, false), 0));

    // The call goes on after all.
    desk.microphone(true);
    assert_eq!(
        desk.sound(),
        (
            NoiseState {
                ambient_level: 3,
                ..NC
            },
            SPEECH
        )
    );
    desk.microphone(false);
    desk.wait(CALL_END_DELAY);
    assert_eq!(desk.sound(), (ambient(3, false), 0));

    // The same goes for an app that lost the focus.
    desk.eq_available = false;
    desk.work_in(MEETING);
    desk.focus("firefox");
    desk.eq_available = true;
    desk.wait(FOCUS_DELAY / 2);
    assert_eq!(desk.eq_preset, 0);
    desk.focus(MEETING);
    assert_eq!(desk.eq_preset, SPEECH);
}

#[test]
fn opening_opensoni_does_not_end_a_profile() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    desk.work_in(OPENSONI);
    assert_eq!(desk.engine.active(), Some(Active::App(MEETING.into())));
    assert_eq!(desk.written.len(), 2);
}

#[test]
fn app_ids_match_whatever_their_case() {
    // Firefox is `firefox` on Wayland and `Firefox` or `firefox_firefox` elsewhere.
    let mut desk = Desk::new(config());
    desk.work_in("us.zoom.zoom");
    assert_eq!(desk.engine.active(), Some(Active::App(MEETING.into())));
}

#[test]
fn headphones_that_left_during_a_profile_are_restored_when_they_return() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    desk.connected = false;
    desk.settle();
    desk.work_in("firefox");
    assert_eq!(desk.sound(), (ambient(18, true), SPEECH));

    // Another pair is none of this profile's business.
    desk.address = "11:22:33:44:55:66";
    desk.connected = true;
    desk.settle();
    assert_eq!(desk.written.len(), 2);

    desk.address = "AA:BB:CC:DD:EE:FF";
    desk.settle();
    assert_eq!(desk.sound(), (NC, 0));
}

#[test]
fn headphones_connected_during_a_profile_get_it() {
    let mut desk = Desk::new(config());
    desk.connected = false;
    desk.settle();
    desk.work_in(MEETING);
    assert_eq!(desk.written, []);
    desk.connected = true;
    desk.settle();
    assert_eq!(desk.sound(), (ambient(18, true), SPEECH));
}

#[test]
fn a_failed_change_is_tried_again_and_the_other_one_still_happens() {
    let mut desk = Desk::new(config());
    desk.failures = vec![Written::Failed];
    desk.work_in(MEETING);
    assert_eq!(desk.sound(), (NC, SPEECH));
    assert_eq!(desk.engine.deadline(), Some(desk.now + RETRY_DELAY));
    desk.wait(RETRY_DELAY);
    assert_eq!(desk.noise, ambient(18, true));

    // The same goes for putting things back.
    desk.failures = vec![Written::Failed];
    desk.work_in("firefox");
    desk.wait(RETRY_DELAY);
    assert_eq!(desk.sound(), (NC, 0));
}

#[test]
fn it_gives_up_after_a_few_tries() {
    let mut desk = Desk::new(config());
    desk.failures = vec![Written::Refused; 2];
    desk.work_in(MEETING);
    assert_eq!(desk.written.len(), 2, "a refusal isn't repeated");
    desk.wait(RETRY_DELAY * 5);
    assert_eq!(desk.written.len(), 2);
    assert_eq!(desk.engine.deadline(), None);

    let mut desk = Desk::new(config());
    desk.work_in(GAME);
    desk.noise = ambient(3, false);
    desk.settle();
    desk.failures = vec![Written::Failed; usize::from(ATTEMPTS) + 1];
    let before = desk.written.len();
    desk.work_in("firefox");
    desk.work_in(GAME);
    for _ in 0..ATTEMPTS + 2 {
        desk.wait(RETRY_DELAY);
    }
    assert_eq!(desk.written.len() - before, usize::from(ATTEMPTS));
    // Nothing was changed, so nothing is put back either.
    desk.failures.clear();
    desk.work_in("firefox");
    assert_eq!(desk.noise, ambient(3, false));
}

#[test]
fn a_change_that_went_through_despite_an_error_is_still_put_back() {
    let mut desk = Desk::new(config());
    desk.work_in(GAME);
    assert_eq!(desk.written, [], "noise cancelling was on already");
    desk.noise = ambient(3, false);
    desk.settle();
    desk.engine.focus(Some(MEETING.into()), desk.now);
    desk.now += FOCUS_DELAY;
    let Some(Change::Noise(noise)) = desk.engine.poll(desk.now) else {
        panic!("expected a noise change");
    };
    desk.noise = noise;
    desk.engine.status(&desk.status());
    desk.engine.finished(Written::Failed, desk.now);
    desk.settle();
    desk.work_in("firefox");
    assert_eq!(desk.sound(), (ambient(3, false), 0));
}

/// The mode is what counts as done. The ambient level that comes with it can differ
/// from the one that was sent, and that isn't a change by the user.
#[test]
fn headphones_that_report_another_level_are_still_put_back() {
    let mut desk = Desk::new(config());
    desk.noise = ambient(12, false);
    desk.takes = |noise| match noise.mode {
        Mode::Ambient => noise,
        _ => NoiseState {
            ambient_level: 0,
            ..noise
        },
    };
    desk.work_in(GAME);
    assert_eq!(
        desk.noise,
        NoiseState {
            ambient_level: 0,
            ..NC
        }
    );
    desk.work_in("firefox");
    assert_eq!(desk.noise, ambient(12, false));
}

#[test]
fn it_skips_what_the_headphones_cannot_do() {
    let mut config = config();
    config.app_profiles.apps[0].settings = Settings {
        noise: Some(Noise::Ambient {
            level: 99,
            voice_focus: false,
        }),
        // Not in the headphones' list.
        eq_preset: Some(0x33),
    };
    let mut desk = Desk::new(config.clone());
    desk.work_in(MEETING);
    assert_eq!(desk.sound(), (ambient(20, false), 0));
    assert_eq!(desk.written.len(), 1);

    // An equaliser the headphones switched off waits until they allow it again.
    config.app_profiles.apps[0].settings.eq_preset = Some(SPEECH);
    let mut desk = Desk::new(config);
    desk.eq_available = false;
    desk.work_in(MEETING);
    assert_eq!(desk.eq_preset, 0);
    desk.eq_available = true;
    desk.settle();
    assert_eq!(desk.eq_preset, SPEECH);
}

#[test]
fn edits_apply_at_once_and_turning_it_off_restores() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    let mut edited = config();
    edited.app_profiles.apps[0].settings.eq_preset = Some(BASS);
    desk.engine.configure(edited.clone());
    desk.settle();
    assert_eq!(desk.sound(), (ambient(18, true), BASS));

    edited.app_profiles.enabled = false;
    desk.engine.configure(edited);
    desk.settle();
    assert_eq!(desk.sound(), (NC, 0));
}

/// Nobody follows the focus while app profiles are off, so it can be anywhere by the
/// time they are turned on again. OpenSoni's own window doesn't tell.
#[test]
fn turning_app_profiles_on_again_waits_for_news_of_the_focus() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    let mut off = config();
    off.app_profiles.enabled = false;
    desk.engine.configure(off);
    desk.settle();
    assert_eq!(desk.engine.foreground(), None);

    desk.engine.configure(config());
    desk.work_in(OPENSONI);
    assert_eq!(desk.engine.active(), None);
    assert_eq!(desk.sound(), (NC, 0));
    desk.work_in(MEETING);
    assert_eq!(desk.engine.active(), Some(Active::App(MEETING.into())));
}

#[test]
fn quitting_restores_and_a_crash_is_repaired_on_the_next_start() {
    let mut desk = Desk::new(config());
    desk.work_in(MEETING);
    let saved = serde_json::to_string(desk.engine.restore()).unwrap();
    let (noise, eq_preset) = desk.sound();
    assert_eq!((noise, eq_preset), (ambient(18, true), SPEECH));
    desk.engine.quit();
    desk.settle();
    assert_eq!(desk.sound(), (NC, 0));

    // The same moment, but the app died instead and starts again later.
    let mut desk = Desk::with_restore(config(), Restore::new());
    desk.connected = false;
    desk.engine = Engine::new(config(), serde_json::from_str(&saved).unwrap(), OPENSONI);
    (desk.noise, desk.eq_preset) = (noise, eq_preset);
    desk.settle();
    desk.connected = true;
    desk.settle();
    assert_eq!(desk.sound(), (NC, 0));
}
