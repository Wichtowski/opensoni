//! The App profiles page, and the panel's side of [`crate::profiles`].

use gpui::{AnyElement, Context, ElementId, SharedString, Task, div, prelude::*, rgb};
use opensoni_core::DeviceState;
use opensoni_ipc::Noise;
use opensoni_proto::command::NoiseMode;
use opensoni_proto::sound::preset_name;

use crate::bluetooth::Command;
use crate::focus::{self, App};
use crate::layout::Section;
use crate::panel::Panel;
use crate::profiles::{Change, Engine, Profile, Profiles};
use crate::theme;

#[derive(Default)]
pub struct ProfilesUi {
    pub engine: Engine,
    saved: Profiles,
    /// The last app in front that wasn't OpenSoni.
    app: Option<App>,
    watch: Option<focus::Watch>,
    task: Option<Task<()>>,
    /// Why the active app can't be followed, or the file not read or saved.
    error: Option<String>,
}

impl ProfilesUi {
    pub fn stop_watching(&mut self) -> Option<focus::Watch> {
        self.task = None;
        self.app = None;
        self.watch.take()
    }

    /// The profile for the app in front, while profiles are on.
    fn wanted(&self) -> Option<&Profile> {
        let app = self.app.as_ref().filter(|_| self.saved.enabled)?;
        self.saved.for_app(&app.id)
    }

    fn save(&mut self) {
        self.error = self
            .saved
            .save()
            .err()
            .map(|error| format!("Could not save the profiles: {error}"));
    }
}

impl Panel {
    /// Loads the saved profiles, and follows the active app if they are on.
    pub fn start_profiles(&mut self, cx: &mut Context<Self>) {
        (self.profiles.saved, self.profiles.error) = Profiles::saved();
        if self.profiles.saved.enabled {
            self.watch_focus(cx);
        }
    }

    fn watch_focus(&mut self, cx: &mut Context<Self>) {
        let (watch, mut events) = focus::start();
        self.profiles.watch = Some(watch);
        self.profiles.task = Some(cx.spawn(async move |panel, cx| {
            while let Some(event) = events.recv().await {
                let updated = panel.update(cx, |panel, cx| {
                    match event {
                        focus::Event::Ready => panel.profiles.error = None,
                        focus::Event::Focused(app) => panel.profiles.app = app,
                        focus::Event::Unavailable(message) => {
                            panel.profiles.app = None;
                            panel.profiles.error = Some(message);
                        }
                    }
                    panel.run_profiles(cx);
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
        }));
    }

    fn toggle_profiles(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.profiles.saved.enabled;
        self.profiles.saved.enabled = enabled;
        self.profiles.save();
        if let Some(watch) = self.profiles.stop_watching() {
            // Start again only once the old script is gone from KWin.
            cx.spawn(async move |panel, cx| {
                watch.stop().await;
                let _ = panel.update(cx, |panel, cx| {
                    if panel.profiles.saved.enabled && panel.profiles.watch.is_none() {
                        panel.watch_focus(cx);
                    }
                });
            })
            .detach();
        } else if enabled {
            self.watch_focus(cx);
        }
        self.run_profiles(cx);
        cx.notify();
    }

    /// Sends the next change the profiles ask for, unless one is being written.
    /// Runs again after every device event, so it catches up by itself.
    pub(crate) fn run_profiles(&mut self, cx: &mut Context<Self>) {
        let wanted = self.profiles.wanted().cloned();
        self.profiles.engine.follow(wanted.as_ref());
        if self.busy() {
            return;
        }
        let ambient = self.ambient_range();
        // The headphones are waiting for an answer; don't change things under it.
        let Some(state) = self.snapshot.as_ref().filter(|state| state.alert.is_none()) else {
            return;
        };
        match self.profiles.engine.next(state, ambient) {
            Some(Change::Noise(mode)) => self.send(Command::Noise(mode), cx),
            Some(Change::EqPreset(preset)) => self.send(Command::EqPreset(preset), cx),
            None => {}
        }
    }

    fn edit_profile(&mut self, app: &str, edit: impl FnOnce(&mut Profile), cx: &mut Context<Self>) {
        if let Some(profile) = self.profiles.saved.list.iter_mut().find(|p| p.app == app) {
            edit(profile);
            self.profiles.save();
            self.run_profiles(cx);
            cx.notify();
        }
    }

    fn add_profile(&mut self, app: App, cx: &mut Context<Self>) {
        if self.profiles.saved.for_app(&app.id).is_none() {
            self.profiles.saved.list.push(Profile {
                app: app.id,
                name: app.name,
                noise: None,
                eq_preset: None,
            });
            self.profiles.save();
            self.run_profiles(cx);
            cx.notify();
        }
    }

    fn remove_profile(&mut self, app: &str, cx: &mut Context<Self>) {
        self.profiles.saved.list.retain(|p| p.app != app);
        self.profiles.save();
        self.run_profiles(cx);
        cx.notify();
    }

    pub(crate) fn profiles_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        let enabled = self.profiles.saved.enabled;
        let subtitle = match (&self.profiles.error, self.profiles.engine.active()) {
            (Some(error), _) => error.clone(),
            (None, Some(profile)) => format!("{} is in front, so its profile is on", profile.name),
            (None, None) => "Your own settings come back when you leave the app".into(),
        };
        let mut rows = vec![
            theme::row(
                "Switch settings by app",
                Some(subtitle.into()),
                theme::switch("profiles-switch", enabled, true),
            )
            .id("profiles-enabled")
            .cursor_pointer()
            .on_click(cx.listener(|panel, _, _, cx| panel.toggle_profiles(cx)))
            .into_any_element(),
        ];
        if enabled {
            rows.extend(self.new_profile_row(cx));
        }
        page.extend(theme::row_card(rows).map(IntoElement::into_any_element));

        for (index, profile) in self.profiles.saved.list.iter().enumerate() {
            let rows = self.profile_rows(index, profile, cx);
            page.extend(theme::row_card(rows).map(IntoElement::into_any_element));
        }
        page.push(
            div()
                .flex()
                .child(
                    theme::outline_button("profiles-back", None, "Back to About").on_click(
                        cx.listener(|panel, _, _, cx| {
                            panel.section = Section::About;
                            cx.notify();
                        }),
                    ),
                )
                .into_any_element(),
        );
        page
    }

    /// Offers the app the user just came from.
    fn new_profile_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(app) = self.profiles.app.clone() else {
            return Some(
                theme::hint("To add an app, switch to it for a second, then come back here.")
                    .into_any_element(),
            );
        };
        if self.profiles.saved.for_app(&app.id).is_some() {
            return Some(
                theme::hint("To add another app, switch to it for a second, then come back here.")
                    .into_any_element(),
            );
        }
        Some(
            theme::row(
                app.name.clone(),
                Some("The app you were just in".into()),
                theme::pill("add-profile", "Add profile", false, true).on_click(cx.listener(
                    move |panel, _, _, cx| {
                        panel.add_profile(app.clone(), cx);
                    },
                )),
            )
            .into_any_element(),
        )
    }

    fn profile_rows(
        &self,
        index: usize,
        profile: &Profile,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let app = profile.app.clone();
        let header = theme::row(
            profile.name.clone(),
            (profile.name != profile.app).then(|| profile.app.clone().into()),
            theme::pill(("remove-profile", index), "Remove", false, true)
                .text_color(rgb(theme::MUTED))
                .on_click(cx.listener(move |panel, _, _, cx| panel.remove_profile(&app, cx))),
        );

        // Ambient takes the level set under Noise control at that moment.
        let (level, voice_focus) = match self.ambient() {
            Some(NoiseMode::Ambient { level, voice_focus }) => (level, voice_focus),
            _ => (10, false),
        };
        let ambient = Noise::Ambient { level, voice_focus };
        let choices = [
            ("Don't change", None),
            ("Cancelling", Some(Noise::NoiseCancelling)),
            ("Ambient", Some(ambient)),
            ("Off", Some(Noise::Off)),
        ];
        let same_kind = |a: Option<Noise>, b: Option<Noise>| {
            a.as_ref().map(std::mem::discriminant) == b.as_ref().map(std::mem::discriminant)
        };
        let noise = theme::pills().children(choices.into_iter().enumerate().map(
            |(choice, (label, noise))| {
                let app = profile.app.clone();
                let id = ElementId::from(("profile-noise", index * 8 + choice));
                theme::pill(id, label, same_kind(profile.noise, noise), true).on_click(cx.listener(
                    move |panel, _, _, cx| {
                        panel.edit_profile(&app, |profile| profile.noise = noise, cx);
                    },
                ))
            },
        ));
        let noise_hint = match profile.noise {
            Some(Noise::Ambient { level, voice_focus }) => Some(SharedString::from(format!(
                "Level {level}{}. To use the current level instead, pick Ambient again.",
                if voice_focus { ", focus on voices" } else { "" }
            ))),
            _ => None,
        };

        let presets = eq_choices(self.snapshot.as_ref(), profile.eq_preset);
        let eq = theme::pills().children(presets.into_iter().enumerate().map(
            |(choice, (label, preset))| {
                let app = profile.app.clone();
                let id = ElementId::from(("profile-eq", index * 512 + choice));
                theme::pill(id, label, profile.eq_preset == preset, true).on_click(cx.listener(
                    move |panel, _, _, cx| {
                        panel.edit_profile(&app, |profile| profile.eq_preset = preset, cx);
                    },
                ))
            },
        ));
        vec![
            header.into_any_element(),
            theme::stacked("Noise control", noise_hint, noise).into_any_element(),
            theme::stacked("Equaliser", None, eq).into_any_element(),
        ]
    }
}

/// "Don't change", then the connected headphones' presets. A saved preset they
/// don't list still shows, so it's clear what the profile holds.
fn eq_choices(state: Option<&DeviceState>, saved: Option<u8>) -> Vec<(String, Option<u8>)> {
    let mut choices = vec![("Don't change".to_owned(), None)];
    if let Some(eq) = state.and_then(DeviceState::equalizer) {
        choices.extend(eq.presets.into_iter().map(|(id, name)| (name, Some(id))));
    }
    if saved.is_some() && !choices.iter().any(|(_, id)| *id == saved) {
        choices.extend(saved.map(|id| (preset_name(id), Some(id))));
    }
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_a_saved_preset_without_headphones() {
        assert_eq!(eq_choices(None, None).len(), 1);
        let choices = eq_choices(None, Some(0x10));
        assert_eq!(choices.last(), Some(&(preset_name(0x10), Some(0x10))));
    }
}
