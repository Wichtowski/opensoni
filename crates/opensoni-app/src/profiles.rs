//! Per-app profiles: which settings go with which app, and the rules for
//! applying them and putting the user's own settings back.
//!
//! [`crate::focus`] says which app is in front; [`crate::panel`] sends the
//! changes [`Engine::next`] asks for, one at a time.

use std::io;
use std::path::Path;

use opensoni_core::DeviceState;
use opensoni_ipc::Noise;
use opensoni_proto::command::NoiseMode;
use serde::{Deserialize, Serialize};

/// Version of the settings file.
const VERSION: u32 = 1;

/// What to change while one app is in front. `None` leaves a setting alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// The app's desktop ID, e.g. `org.mozilla.firefox`.
    pub app: String,
    /// The app's name, for showing.
    pub name: String,
    #[serde(default)]
    pub noise: Option<Noise>,
    /// A preset ID the headphones list. Ignored by headphones without it.
    #[serde(default)]
    pub eq_preset: Option<u8>,
}

/// The saved profiles, `app-profiles.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profiles {
    version: u32,
    /// Off until the user turns it on.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub list: Vec<Profile>,
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            version: VERSION,
            enabled: false,
            list: Vec::new(),
        }
    }
}

impl Profiles {
    /// The saved profiles. A file that can't be read gives an error to show and
    /// is moved aside, so saving doesn't replace it.
    pub fn saved() -> (Self, Option<String>) {
        let Some(path) = crate::prefs::config_file("app-profiles.json") else {
            return Default::default();
        };
        match Self::load(&path) {
            Ok(profiles) => (profiles, None),
            Err(error) => {
                let aside = path.with_extension("json.unreadable");
                let kept = std::fs::rename(&path, &aside).is_ok();
                let mut message = format!("Could not read the saved profiles: {error}");
                if kept {
                    message.push_str(&format!(". The old file is now {}", aside.display()));
                }
                (Self::default(), Some(message))
            }
        }
    }

    fn load(path: &Path) -> io::Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let profiles: Self = serde_json::from_str(&text)?;
        if profiles.version != VERSION {
            return Err(io::Error::other(format!(
                "file version {} isn't supported",
                profiles.version
            )));
        }
        Ok(profiles)
    }

    pub fn save(&self) -> io::Result<()> {
        let path = crate::prefs::config_file("app-profiles.json")
            .ok_or_else(|| io::Error::other("no configuration directory"))?;
        self.store(&path)
    }

    fn store(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Replace the file in one go, so a crash can't leave half of it.
        let new = path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, path)
    }

    pub fn for_app(&self, app: &str) -> Option<&Profile> {
        self.list.iter().find(|profile| profile.app == app)
    }
}

/// A change for the headphones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Noise(NoiseMode),
    EqPreset(u8),
}

/// One setting a profile may have changed.
#[derive(Debug)]
struct Slot<T> {
    /// The user's value and the profile's value, while the profile's is in effect.
    owned: Option<(T, T)>,
    /// Already handled since the target last changed.
    done: bool,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            owned: None,
            done: false,
        }
    }
}

impl<T: Copy + PartialEq> Slot<T> {
    /// The value to write to get from `current` to `wanted`, or back to the
    /// user's own value when nothing is wanted any more.
    fn step(&mut self, current: T, wanted: Option<T>) -> Option<T> {
        if std::mem::replace(&mut self.done, true) {
            return None;
        }
        // A value that isn't the profile's was chosen by the user since, or the
        // profile's write never took. Either way there's nothing to put back.
        let before = self
            .owned
            .take()
            .filter(|(_, applied)| *applied == current)
            .map(|(before, _)| before);
        let target = match wanted {
            Some(wanted) => {
                let before = before.unwrap_or(current);
                if before != wanted {
                    self.owned = Some((before, wanted));
                }
                wanted
            }
            None => before?,
        };
        (target != current).then_some(target)
    }
}

/// Decides what to write when the app in front changes.
///
/// Before a profile changes a setting, the engine remembers the user's value.
/// Going straight from one profile to another keeps that first value. When the
/// profile ends, it puts back only the settings that still have the profile's
/// value: what the user changed in the meantime stays.
#[derive(Debug, Default)]
pub struct Engine {
    device: Option<String>,
    target: Option<Profile>,
    noise: Slot<NoiseMode>,
    eq_preset: Slot<u8>,
}

impl Engine {
    /// The profile that is in effect, if any.
    pub fn active(&self) -> Option<&Profile> {
        self.target.as_ref()
    }

    /// Follow this profile from now on, or none.
    pub fn follow(&mut self, profile: Option<&Profile>) {
        if self.target.as_ref() != profile {
            self.target = profile.cloned();
            self.restart();
        }
    }

    /// Headphones are connecting. The remembered values belong to one pair.
    pub fn connecting(&mut self, address: &str) {
        if self.device.as_deref() != Some(address) {
            self.device = Some(address.to_owned());
            self.noise = Slot::default();
            self.eq_preset = Slot::default();
        }
        self.restart();
    }

    fn restart(&mut self) {
        self.noise.done = false;
        self.eq_preset.done = false;
    }

    /// The next change to write, given what the headphones report now. Only ask
    /// while no other change is being written, or `state` is out of date.
    pub fn next(
        &mut self,
        state: &DeviceState,
        ambient: std::ops::RangeInclusive<u8>,
    ) -> Option<Change> {
        if let Some(status) = state.noise {
            let wanted = self.target.as_ref().and_then(|profile| profile.noise);
            let wanted = wanted.map(|noise| match NoiseMode::from(noise) {
                NoiseMode::Ambient { level, voice_focus } => NoiseMode::Ambient {
                    level: level.clamp(*ambient.start(), *ambient.end()),
                    voice_focus,
                },
                other => other,
            });
            if let Some(mode) = self.noise.step(status.mode, wanted) {
                return Some(Change::Noise(mode));
            }
        }
        if let Some(eq) = state.equalizer().filter(|eq| eq.available) {
            let wanted = self
                .target
                .as_ref()
                .and_then(|profile| profile.eq_preset)
                .filter(|wanted| eq.presets.iter().any(|(id, _)| id == wanted));
            if let Some(preset) = self.eq_preset.step(eq.preset, wanted) {
                return Some(Change::EqPreset(preset));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensoni_core::Device;
    use opensoni_proto::ProtocolVersion;
    use opensoni_transport::fake;

    const AMBIENT: Noise = Noise::Ambient {
        level: 15,
        voice_focus: true,
    };

    fn profile(app: &str, noise: Option<Noise>, eq_preset: Option<u8>) -> Profile {
        Profile {
            app: app.into(),
            name: app.into(),
            noise,
            eq_preset,
        }
    }

    /// Steps a slot after a new target, writing whatever it asks for.
    fn switch(slot: &mut Slot<u8>, current: &mut u8, wanted: Option<u8>) {
        slot.done = false;
        if let Some(value) = slot.step(*current, wanted) {
            *current = value;
        }
    }

    #[test]
    fn puts_the_users_value_back() {
        let (mut slot, mut current) = (Slot::default(), 1);
        switch(&mut slot, &mut current, Some(2));
        assert_eq!(current, 2);
        // Straight on to another profile: still the user's value to go back to.
        switch(&mut slot, &mut current, Some(3));
        assert_eq!(current, 3);
        switch(&mut slot, &mut current, None);
        assert_eq!(current, 1);
        assert_eq!(slot.owned, None);
    }

    #[test]
    fn leaves_a_setting_the_user_changed() {
        let (mut slot, mut current) = (Slot::default(), 1);
        switch(&mut slot, &mut current, Some(2));
        current = 7;
        assert_eq!(slot.step(current, Some(2)), None, "doesn't fight the user");
        switch(&mut slot, &mut current, None);
        assert_eq!(current, 7);
    }

    #[test]
    fn a_write_that_never_took_is_not_restored() {
        let mut slot = Slot::default();
        assert_eq!(slot.step(1, Some(2)), Some(2));
        slot.done = false;
        assert_eq!(slot.step(1, None), None);
    }

    #[test]
    fn a_value_already_set_needs_no_write_and_no_restore() {
        let (mut slot, mut current) = (Slot::default(), 2);
        switch(&mut slot, &mut current, Some(2));
        assert_eq!(slot.owned, None);
        switch(&mut slot, &mut current, None);
        assert_eq!(current, 2);
    }

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("opensoni-profiles-{}", std::process::id()));
        let path = dir.join("app-profiles.json");
        assert_eq!(Profiles::load(&path).unwrap(), Profiles::default());
        let profiles = Profiles {
            enabled: true,
            list: vec![profile("org.example.Call", Some(AMBIENT), Some(0x10))],
            ..Default::default()
        };
        profiles.store(&path).unwrap();
        assert_eq!(Profiles::load(&path).unwrap(), profiles);
        std::fs::write(&path, r#"{"version":2}"#).unwrap();
        assert!(Profiles::load(&path).is_err());
        std::fs::write(&path, "not json").unwrap();
        assert!(Profiles::load(&path).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The fake WH-1000XM5 with an engine, wired like the panel does it.
    struct Rig {
        device: Device<tokio::io::DuplexStream>,
        engine: Engine,
        writes: usize,
        _emulator: fake::EmulatorHandle,
    }

    impl Rig {
        async fn new() -> Self {
            let (link, emulator) = fake::spawn_emulator(fake::XM5_FIXTURE).unwrap();
            let device = Device::new(link, ProtocolVersion::V2);
            device.initialize().await.unwrap();
            let mut engine = Engine::default();
            engine.connecting("AA:BB:CC:DD:EE:FF");
            Self {
                device,
                engine,
                writes: 0,
                _emulator: emulator,
            }
        }

        fn state(&self) -> DeviceState {
            self.device.state().borrow().clone()
        }

        fn now(&self) -> (NoiseMode, u8) {
            let state = self.state();
            (state.noise.unwrap().mode, state.equalizer().unwrap().preset)
        }

        async fn follow(&mut self, profile: Option<&Profile>) {
            self.engine.follow(profile);
            while let Some(change) = self.engine.next(&self.state(), 0..=20) {
                self.writes += 1;
                match change {
                    Change::Noise(mode) => self.device.set_noise_mode(mode).await.unwrap(),
                    Change::EqPreset(id) => {
                        self.device.set_eq_preset(id).await.unwrap();
                    }
                }
            }
        }

        /// A preset the fixture lists and doesn't have selected.
        fn other_preset(&self) -> u8 {
            let eq = self.state().equalizer().unwrap();
            let other = eq.presets.iter().find(|(id, _)| *id != eq.preset);
            other.unwrap().0
        }
    }

    #[tokio::test]
    async fn applies_and_restores_on_the_fake_headphones() {
        let mut rig = Rig::new().await;
        let before = rig.now();
        let preset = rig.other_preset();
        let call = profile("call", Some(AMBIENT), Some(preset));
        rig.follow(Some(&call)).await;
        assert_eq!(rig.now(), (AMBIENT.into(), preset));
        assert_eq!(rig.writes, 2);

        // Another profile that only sets noise gives the EQ back.
        let game = profile("game", Some(Noise::Off), None);
        rig.follow(Some(&game)).await;
        assert_eq!(rig.now(), (NoiseMode::Off, before.1));

        rig.follow(None).await;
        assert_eq!(rig.now(), before);
    }

    #[tokio::test]
    async fn keeps_what_the_user_changed_on_the_fake_headphones() {
        let mut rig = Rig::new().await;
        let before = rig.now();
        let call = profile("call", Some(AMBIENT), Some(rig.other_preset()));
        rig.follow(Some(&call)).await;
        rig.device.set_noise_mode(NoiseMode::Off).await.unwrap();
        rig.follow(None).await;
        assert_eq!(rig.now(), (NoiseMode::Off, before.1));
    }

    #[tokio::test]
    async fn ignores_a_preset_the_headphones_do_not_list() {
        let mut rig = Rig::new().await;
        let before = rig.now();
        rig.follow(Some(&profile("app", None, Some(0xee)))).await;
        assert_eq!((rig.now(), rig.writes), (before, 0));
    }

    #[tokio::test]
    async fn reconnecting_keeps_the_users_values_for_the_same_pair_only() {
        let mut rig = Rig::new().await;
        let before = rig.now();
        let quiet = profile("app", Some(AMBIENT), None);
        rig.follow(Some(&quiet)).await;
        rig.engine.connecting("AA:BB:CC:DD:EE:FF");
        rig.follow(None).await;
        assert_eq!(rig.now(), before);

        rig.follow(Some(&quiet)).await;
        rig.engine.connecting("AA:BB:CC:DD:EE:00");
        rig.follow(None).await;
        assert_eq!(
            rig.now().0,
            AMBIENT.into(),
            "nothing remembered for this pair"
        );
    }
}
