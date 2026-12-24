//! Which profile applies, what it changes on the headphones, and putting that back.
//!
//! [`Engine`] only decides. Whoever drives it feeds it focus changes, microphone
//! use and the headphones' status, and writes the changes it asks for.

use std::collections::BTreeMap;
use std::time::Duration;

use opensoni_ipc::status::{Connection, DeviceStatus, Mode, Version};
use opensoni_ipc::{Noise, Status};
use opensoni_proto::command::{AMBIENT_LEVEL_MAX, AMBIENT_LEVEL_MIN, v2};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use crate::config::{Config, Settings};

/// How long a window must keep the focus before its profile starts or ends.
pub const FOCUS_DELAY: Duration = Duration::from_secs(1);
/// A call starts quickly, but ends only after a pause: apps reopen the
/// microphone when you change devices or unmute.
pub const CALL_START_DELAY: Duration = Duration::from_secs(1);
pub const CALL_END_DELAY: Duration = Duration::from_secs(3);

/// How often a failed change is tried, and how long to wait in between.
const ATTEMPTS: u8 = 3;
const RETRY_DELAY: Duration = Duration::from_secs(2);

/// The headphones' whole noise setting: the mode, and the ambient level they
/// keep while another mode is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoiseState {
    pub mode: Mode,
    pub ambient_level: u8,
    pub voice_focus: bool,
}

/// Something to write to the headphones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Noise(NoiseState),
    EqPreset(u8),
}

/// How a [`Change`] went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    Confirmed,
    /// Worth another try.
    Failed,
    /// Asking again won't help.
    Refused,
}

/// The profile in charge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Active {
    App(String),
    Call,
}

/// What profiles changed on one pair of headphones and still have to put back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Borrowed {
    noise: Option<Owned<NoiseState>>,
    eq_preset: Option<Owned<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Owned<T> {
    /// The value from before any profile.
    original: T,
    /// The value a profile set. Once the headphones report anything else, the
    /// user changed it and it's no longer the profile's to restore.
    applied: T,
}

/// Settings to put back, per headphones address.
pub type Restore = BTreeMap<String, Borrowed>;

pub struct Engine {
    config: Config,
    restore: Restore,
    own_window: String,
    focus: Settling<Option<String>>,
    microphone: Settling<bool>,
    device: Option<DeviceStatus>,
    active: Option<Active>,
    noise: Slot<Noise, NoiseState>,
    eq_preset: Slot<u8, u8>,
    quitting: bool,
}

impl Engine {
    /// `own_window` is OpenSoni's own app ID, whose window never ends a profile.
    pub fn new(config: Config, restore: Restore, own_window: &str) -> Self {
        Self {
            config,
            restore,
            own_window: own_window.to_owned(),
            focus: Settling::new(None),
            microphone: Settling::new(false),
            device: None,
            active: None,
            noise: Slot::new(),
            eq_preset: Slot::new(),
            quitting: false,
        }
    }

    pub fn configure(&mut self, config: Config) {
        // Nobody follows the focus any more then, and it won't stay where it was.
        if !config.app_profiles.enabled {
            self.focus = Settling::new(None);
        }
        self.config = config;
    }

    /// The window that has the focus now, if any.
    pub fn focus(&mut self, app: Option<String>, now: Instant) {
        // Opening OpenSoni to adjust something mid-call shouldn't end the profile.
        if app.as_deref() != Some(&self.own_window) {
            self.focus.set(app, FOCUS_DELAY, now);
        }
    }

    /// Whether an app records from a microphone now.
    pub fn microphone(&mut self, in_use: bool, now: Instant) {
        let delay = if in_use {
            CALL_START_DELAY
        } else {
            CALL_END_DELAY
        };
        self.microphone.set(in_use, delay, now);
    }

    /// The headphones' latest status. Call it before [`finished`](Self::finished).
    pub fn status(&mut self, status: &Status) {
        let device = status
            .device
            .clone()
            .filter(|_| status.state == Connection::Connected);
        let address = |device: &Option<DeviceStatus>| device.as_ref().map(|d| d.address.clone());
        if address(&device) != address(&self.device) {
            self.start_over();
        }
        self.device = device;
    }

    /// Ends every profile, to leave the headphones as they were.
    pub fn quit(&mut self) {
        self.quitting = true;
    }

    /// The next change to write. Report how it went with [`finished`](Self::finished)
    /// before asking for another.
    pub fn poll(&mut self, now: Instant) -> Option<Change> {
        self.focus.update(now);
        self.microphone.update(now);
        let active = self.in_charge(&self.focus.value, self.microphone.value);
        if active != self.active {
            self.active = active;
            self.start_over();
        }
        let next = self.in_charge(self.focus.latest(), *self.microphone.latest());
        let ending = self.active.is_some() && next != self.active;

        let settings = self.settings();
        let device = self.device.as_ref()?;
        let borrowed = self.restore.entry(device.address.clone()).or_default();
        let change = self
            .noise
            .step(
                settings.noise,
                noise_state(device),
                &mut borrowed.noise,
                |noise, current| target(noise, current, device),
                ending,
                now,
            )
            .map(Change::Noise)
            .or_else(|| {
                let offered = |id: &u8| {
                    device
                        .equalizer
                        .as_ref()
                        .is_some_and(|eq| eq.presets.iter().any(|preset| preset.id == *id))
                };
                self.eq_preset
                    .step(
                        settings.eq_preset.filter(offered),
                        eq_preset(device),
                        &mut borrowed.eq_preset,
                        |preset, _| preset,
                        ending,
                        now,
                    )
                    .map(Change::EqPreset)
            });
        self.tidy();
        change
    }

    pub fn finished(&mut self, written: Written, now: Instant) {
        // Without the headphones there's no telling. What was written down before
        // the change stays, and is checked when they return.
        if let Some(device) = &self.device {
            let borrowed = self.restore.entry(device.address.clone()).or_default();
            self.noise
                .finished(written, noise_state(device), &mut borrowed.noise, now);
            self.eq_preset
                .finished(written, eq_preset(device), &mut borrowed.eq_preset, now);
        }
        self.tidy();
    }

    /// When to call [`poll`](Self::poll) again if nothing happens until then.
    pub fn deadline(&self) -> Option<Instant> {
        [
            self.focus.deadline(),
            self.microphone.deadline(),
            self.noise.retry,
            self.eq_preset.retry,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The connected headphones, which the next change is for.
    pub fn address(&self) -> Option<&str> {
        self.device.as_ref().map(|device| device.address.as_str())
    }

    pub fn active(&self) -> Option<Active> {
        self.active.clone()
    }

    /// The app whose window has settled in the foreground.
    pub fn foreground(&self) -> Option<&str> {
        self.focus.value.as_deref()
    }

    /// What still has to be put back, to survive a restart.
    pub fn restore(&self) -> &Restore {
        &self.restore
    }

    /// Whose profile applies in this situation. A call beats the focused app.
    fn in_charge(&self, focus: &Option<String>, call: bool) -> Option<Active> {
        if self.quitting {
            return None;
        }
        if self.config.call_profile.enabled && call {
            return Some(Active::Call);
        }
        self.config
            .app_profiles
            .of(focus.as_deref()?)
            .map(|profile| Active::App(profile.app.clone()))
    }

    fn settings(&self) -> Settings {
        match &self.active {
            Some(Active::Call) => self.config.call_profile.settings,
            Some(Active::App(app)) => self
                .config
                .app_profiles
                .apps
                .iter()
                .find(|profile| profile.app == *app)
                .map(|profile| profile.settings)
                .unwrap_or_default(),
            None => Settings::default(),
        }
    }

    /// Looks at every setting afresh: for new headphones or another profile.
    fn start_over(&mut self) {
        self.noise = Slot::new();
        self.eq_preset = Slot::new();
    }

    fn tidy(&mut self) {
        self.restore
            .retain(|_, borrowed| *borrowed != Borrowed::default());
    }
}

/// A value that counts only once it has held still for a while.
struct Settling<T> {
    value: T,
    next: Option<(T, Instant)>,
}

impl<T: PartialEq> Settling<T> {
    fn new(value: T) -> Self {
        Self { value, next: None }
    }

    fn set(&mut self, value: T, delay: Duration, now: Instant) {
        if value == self.value {
            self.next = None;
        } else if self.next.as_ref().is_none_or(|(next, _)| *next != value) {
            self.next = Some((value, now + delay));
        }
    }

    fn update(&mut self, now: Instant) {
        if let Some((value, _)) = self.next.take_if(|(_, at)| *at <= now) {
            self.value = value;
        }
    }

    /// The value it has right now, settled or not.
    fn latest(&self) -> &T {
        self.next.as_ref().map_or(&self.value, |(next, _)| next)
    }

    fn deadline(&self) -> Option<Instant> {
        self.next.as_ref().map(|(_, at)| *at)
    }
}

/// One setting of the connected headphones, and how far the engine got with it.
/// `W` is how a profile words it, `T` is what the headphones hold.
struct Slot<W, T> {
    /// What the engine last dealt with. A profile acts once and then leaves the
    /// setting to the user.
    done: Option<Option<W>>,
    writing: Option<Writing<W, T>>,
    failures: u8,
    retry: Option<Instant>,
}

struct Writing<W, T> {
    wanted: Option<W>,
    goal: T,
    before: Option<Owned<T>>,
    after: Option<Owned<T>>,
}

impl<W: Copy + PartialEq, T: Copy + PartialEq> Slot<W, T> {
    fn new() -> Self {
        Self {
            done: None,
            writing: None,
            failures: 0,
            retry: None,
        }
    }

    /// The value to write, if this setting needs one. A profile that is `ending`
    /// starts nothing new, since that would only be undone a moment later.
    fn step(
        &mut self,
        wanted: Option<W>,
        current: Option<T>,
        owned: &mut Option<Owned<T>>,
        target: impl Fn(W, T) -> T,
        ending: bool,
        now: Instant,
    ) -> Option<T> {
        self.retry.take_if(|at| *at <= now);
        let current = current?;
        // Someone else changed it since, so it's no longer ours to put back.
        owned.take_if(|owned| owned.applied != current);
        if self.done == Some(wanted) || self.retry.is_some() || ending {
            return None;
        }

        let before = *owned;
        let (goal, after) = match (wanted, before) {
            (Some(wanted), before) => {
                let goal = target(wanted, current);
                let original = before.map_or(current, |owned| owned.original);
                let applied = goal;
                (goal, Some(Owned { original, applied }))
            }
            (None, Some(before)) => (before.original, None),
            (None, None) => (current, None),
        };
        if goal == current {
            *owned = after;
            self.settled(wanted);
            return None;
        }
        // Write down the original before touching anything, in case the headphones
        // or the app are gone before the answer arrives.
        if after.is_some() {
            *owned = after;
        }
        self.writing = Some(Writing {
            wanted,
            goal,
            before,
            after,
        });
        Some(goal)
    }

    fn finished(
        &mut self,
        written: Written,
        current: Option<T>,
        owned: &mut Option<Owned<T>>,
        now: Instant,
    ) {
        let Some(writing) = self.writing.take() else {
            return;
        };
        // Headphones sometimes make a change and still fail to say so.
        if written == Written::Confirmed || current == Some(writing.goal) {
            // What they made of it is the profile's, even if it isn't quite the goal.
            *owned = writing.after.map(|owned| Owned {
                applied: current.unwrap_or(owned.applied),
                ..owned
            });
            self.settled(writing.wanted);
            return;
        }
        *owned = writing.before;
        self.failures += 1;
        if written == Written::Refused || self.failures >= ATTEMPTS {
            self.settled(writing.wanted);
        } else {
            self.retry = Some(now + RETRY_DELAY);
        }
    }

    fn settled(&mut self, wanted: Option<W>) {
        self.done = Some(wanted);
        self.failures = 0;
        self.retry = None;
    }
}

pub fn noise_state(device: &DeviceStatus) -> Option<NoiseState> {
    device.noise.map(|noise| NoiseState {
        mode: noise.mode,
        ambient_level: noise.ambient_level,
        voice_focus: noise.voice_focus,
    })
}

/// `None` as well while the headphones have the equaliser switched off.
fn eq_preset(device: &DeviceStatus) -> Option<u8> {
    let equalizer = device.equalizer.as_ref()?;
    equalizer.available.then_some(equalizer.preset.id)
}

/// The whole noise setting a profile's choice leads to on this device.
fn target(noise: Noise, current: NoiseState, device: &DeviceStatus) -> NoiseState {
    match noise {
        Noise::Off => NoiseState {
            mode: Mode::Off,
            ..current
        },
        Noise::NoiseCancelling => NoiseState {
            mode: Mode::NoiseCancelling,
            ..current
        },
        Noise::Ambient { level, voice_focus } => {
            let reported = device.noise.and_then(|noise| {
                if voice_focus {
                    noise.ambient_range_voice
                } else {
                    noise.ambient_range
                }
            });
            let (min, max) = match (reported, device.protocol.version) {
                (Some(range), _) => (range.min, range.max),
                (None, Version::V2) => (0, v2::AMBIENT_LEVEL_MAX),
                (None, Version::V1) => (AMBIENT_LEVEL_MIN, AMBIENT_LEVEL_MAX),
            };
            NoiseState {
                mode: Mode::Ambient,
                ambient_level: level.max(min).min(max),
                voice_focus,
            }
        }
    }
}

#[cfg(test)]
mod tests;
