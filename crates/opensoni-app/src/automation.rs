//! The Automation page, and the thread that does what it says.
//!
//! The features themselves live in [`opensoni_desktop`]. This connects them to
//! the device thread and to their settings file.

use gpui::{AnyElement, Context, SharedString, Task, div, prelude::*, px};
use opensoni_desktop::automation::{Automation, Link, Setup, View};
use opensoni_desktop::config::{AppProfile, Config, Settings};
use opensoni_desktop::headphones::{Headphones, Request};
use opensoni_desktop::profiles::Active;
use opensoni_desktop::store;
use opensoni_ipc::{Noise, Status};
use opensoni_proto::command::NoiseMode;
use opensoni_proto::sound::preset_name;
use tokio::sync::{mpsc, watch};

use crate::bluetooth;
use crate::panel::Panel;
use crate::prefs;
use crate::theme;

mod gestures;
mod listening;

const SETTINGS: &str = "automation.json";

/// What the page works with.
#[derive(Default)]
pub struct AutomationUi {
    config: Config,
    view: View,
    /// `None` when automation couldn't start.
    settings: Option<watch::Sender<Config>>,
    clear_listening: Option<mpsc::UnboundedSender<()>>,
    /// Whether to ask before the listening log gets cleared.
    ask_to_clear: bool,
    /// What went wrong with the thread or the settings file.
    problem: Option<String>,
    updates: Option<Task<()>>,
}

/// What the page needs of the automation thread.
pub struct Page {
    config: Config,
    link: Option<Link>,
    problem: Option<String>,
}

/// Starts automation with the saved settings. Without its thread there is only
/// the page, which says why.
pub fn start(
    status: watch::Receiver<Status>,
    device: mpsc::Sender<bluetooth::Request>,
) -> (Option<Automation>, Page) {
    let (config, mut problem) = match prefs::config_file(SETTINGS) {
        Some(path) => store::load::<Config>(&path),
        None => Default::default(),
    };
    let (requests, inbox) = mpsc::channel(4);
    let started = std::thread::Builder::new()
        .name("opensoni-automation-commands".into())
        .spawn(move || forward(inbox, &device))
        .and_then(|_| {
            Automation::start(Setup {
                headphones: Headphones { status, requests },
                config: config.clone(),
                own_window: crate::APP_ID,
                restore_file: prefs::state_file("restore.json"),
                listening_file: prefs::data_file("listening.json"),
            })
        });
    let (automation, link) = match started {
        Ok((automation, link)) => (Some(automation), Some(link)),
        Err(error) => {
            problem = Some(format!("Automation isn't running: {error}"));
            (None, None)
        }
    };
    let page = Page {
        config,
        link,
        problem,
    };
    (automation, page)
}

/// Hands automation's requests to the device thread, which replies to it.
fn forward(mut requests: mpsc::Receiver<Request>, device: &mpsc::Sender<bluetooth::Request>) {
    while let Some(request) = requests.blocking_recv() {
        let request = bluetooth::Request {
            address: Some(request.address),
            command: bluetooth::Command::Automation(request.ask),
            reply: Some(request.reply),
        };
        if device.blocking_send(request).is_err() {
            return;
        }
    }
}

/// Whose settings an editor changes.
#[derive(Clone, Copy)]
enum Profile {
    App(usize),
    Call,
}

impl Profile {
    fn settings(self, config: &mut Config) -> Option<&mut Settings> {
        match self {
            Self::App(index) => {
                let profile = config.app_profiles.apps.get_mut(index)?;
                Some(&mut profile.settings)
            }
            Self::Call => Some(&mut config.call_profile.settings),
        }
    }
}

impl Panel {
    pub fn connect_automation(&mut self, page: Page, cx: &mut Context<Self>) {
        let mut ui = AutomationUi {
            config: page.config,
            problem: page.problem,
            ..Default::default()
        };
        if let Some(link) = page.link {
            let Link {
                config,
                mut view,
                clear_listening,
            } = link;
            ui.settings = Some(config);
            ui.clear_listening = Some(clear_listening);
            ui.view = view.borrow_and_update().clone();
            ui.updates = Some(cx.spawn(async move |panel, cx| {
                while view.changed().await.is_ok() {
                    let latest = view.borrow_and_update().clone();
                    let updated = panel.update(cx, |panel, cx| {
                        panel.automation.view = latest;
                        cx.notify();
                    });
                    if updated.is_err() {
                        return;
                    }
                }
            }));
        }
        self.automation = ui;
    }

    /// Changes automation's settings, puts them to use and saves them.
    fn configure_automation(&mut self, change: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
        let ui = &mut self.automation;
        change(&mut ui.config);
        if let Some(settings) = &ui.settings {
            settings.send_replace(ui.config.clone());
        }
        let saved = prefs::config_file(SETTINGS)
            .ok_or_else(|| std::io::Error::other("no configuration directory"))
            .and_then(|path| store::save(&path, &ui.config));
        ui.problem = saved
            .err()
            .map(|error| format!("Could not save the automation settings: {error}"));
        cx.notify();
    }

    /// The profile that is changing the headphones right now, in words.
    pub(crate) fn active_profile(&self) -> Option<String> {
        let view = &self.automation.view;
        match view.active.as_ref()? {
            Active::App(app) => Some(format!("The profile for {} is on.", view.app_name(app))),
            Active::Call => Some("The call profile is on.".into()),
        }
    }

    /// The page's groups of rows, one per feature.
    pub(crate) fn automation_groups(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        let ui = &self.automation;
        let problems = [&ui.problem, &ui.view.profile_problem]
            .into_iter()
            .flatten()
            .map(|problem| theme::hint(problem.clone()).into_any_element())
            .collect();
        vec![
            problems,
            self.app_profile_rows(cx),
            self.call_profile_rows(cx),
            self.wear_rows(cx),
            self.gesture_rows(cx),
            self.listening_rows(cx),
        ]
    }

    fn app_profile_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ui = &self.automation;
        let profiles = &ui.config.app_profiles;
        let mut rows = vec![feature(
            "app-profiles",
            "App profiles",
            "Change the sound while an app's window has the focus",
            ui.view.focus_problem.as_deref(),
            profiles.enabled,
            |config| config.app_profiles.enabled ^= true,
            cx,
        )];
        if !profiles.enabled {
            return rows;
        }
        for (index, profile) in profiles.apps.iter().enumerate() {
            let active = ui.view.active == Some(Active::App(profile.app.clone()));
            let name = ui.view.app_name(&profile.app);
            let subtitle = if active {
                Some("On now".into())
            } else {
                // The settings file has only the ID.
                (name != profile.app).then(|| profile.app.clone().into())
            };
            let app = profile.app.clone();
            let remove = theme::pill("remove", "Remove", false, true).on_click(cx.listener(
                move |panel, _, _, cx| {
                    panel.configure_automation(
                        |config| config.app_profiles.apps.retain(|known| known.app != app),
                        cx,
                    );
                },
            ));
            rows.push(
                div()
                    .id(("app-profile", index))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(theme::row(name.to_owned(), subtitle, remove))
                    .children(self.profile_settings(Profile::App(index), profile.settings, cx))
                    .children(self.app_gestures(index, &profile.gestures, cx))
                    .into_any_element(),
            );
        }
        rows.push(self.add_app_row(cx));
        rows
    }

    fn call_profile_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ui = &self.automation;
        let profile = &ui.config.call_profile;
        let explanation = if ui.view.active == Some(Active::Call) && !ui.view.recording.is_empty() {
            let apps = ui.view.recording.join(", ");
            format!("On now. Using a microphone: {apps}")
        } else {
            "Change the sound while an app records from a microphone".into()
        };
        let mut rows = vec![feature(
            "call-profile",
            "Call profile",
            explanation,
            ui.view.sound_problem.as_deref(),
            profile.enabled,
            |config| config.call_profile.enabled ^= true,
            cx,
        )];
        if profile.enabled {
            rows.push(
                div()
                    .id("call-settings")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(self.profile_settings(Profile::Call, profile.settings, cx))
                    .into_any_element(),
            );
        }
        rows
    }

    fn wear_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ui = &self.automation;
        let on = ui.config.pause_when_taken_off;
        let headphones = self.snapshot.as_ref();
        let problem = if headphones.is_some_and(|state| !state.reports_wear()) {
            Some("These headphones don't report being taken off")
        } else {
            ui.view.wear_problem.as_deref()
        };
        let explanation = match headphones.map(|state| state.worn) {
            Some(Some(true)) if on => "On. You're wearing the headphones",
            Some(Some(false)) if on => "On. The headphones are off",
            Some(None) if on => {
                "On, but the headphones haven't reported anything yet. Take them off once to try it"
            }
            _ => "Pause media when the headphones come off, and resume when they're back on",
        };
        vec![feature(
            "pause-when-taken-off",
            "Pause when taken off",
            explanation,
            problem,
            on,
            |config| config.pause_when_taken_off ^= true,
            cx,
        )]
    }

    /// Recently used apps to make a profile for, since the window has no text input.
    fn add_app_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let ui = &self.automation;
        let known = &ui.config.app_profiles.apps;
        let new = ui.view.recent_apps.iter().filter(|app| {
            !known
                .iter()
                .any(|profile| profile.app.eq_ignore_ascii_case(app))
        });
        let mut pills = theme::pills();
        let mut explanation = "Switch to the app you want, then come back here to pick it";
        for (index, app) in new.enumerate() {
            explanation = "The apps you used last";
            let picked = app.clone();
            let name = ui.view.app_name(app).to_owned();
            pills = pills.child(theme::pill(("add-app", index), name, false, true).on_click(
                cx.listener(move |panel, _, _, cx| {
                    let profile = AppProfile {
                        app: picked.clone(),
                        settings: Settings::default(),
                        gestures: Default::default(),
                    };
                    panel.configure_automation(|config| config.app_profiles.apps.push(profile), cx);
                }),
            ));
        }
        theme::stacked("Add an app", Some(explanation.into()), pills).into_any_element()
    }

    /// The noise and equaliser choices of one profile.
    fn profile_settings(
        &self,
        profile: Profile,
        settings: Settings,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let edit = move |panel: &mut Self, settings: Settings, cx: &mut Context<Self>| {
            panel.configure_automation(
                |config| {
                    if let Some(current) = profile.settings(config) {
                        *current = settings;
                    }
                },
                cx,
            );
        };

        // A new Ambient choice starts from what the headphones are set to.
        let ambient = match (settings.noise, self.ambient()) {
            (Some(ambient @ Noise::Ambient { .. }), _) => ambient,
            (_, Some(NoiseMode::Ambient { level, voice_focus })) => {
                Noise::Ambient { level, voice_focus }
            }
            _ => Noise::Ambient {
                level: 10,
                voice_focus: false,
            },
        };
        let choices = [
            ("Don't change", None),
            ("Noise cancelling", Some(Noise::NoiseCancelling)),
            ("Ambient sound", Some(ambient)),
            ("Off", Some(Noise::Off)),
        ];
        let mut noise_pills = theme::pills();
        for (index, (label, noise)) in choices.into_iter().enumerate() {
            let selected = settings.noise == noise;
            let settings = Settings { noise, ..settings };
            noise_pills = noise_pills.child(
                theme::pill(("noise", index), label, selected, true)
                    .on_click(cx.listener(move |panel, _, _, cx| edit(panel, settings, cx))),
            );
        }
        let mut rows = vec![
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().child("Noise control"))
                .child(noise_pills)
                .into_any_element(),
        ];

        if let Some(Noise::Ambient { level, voice_focus }) = settings.noise {
            let range = self.ambient_range();
            let set = move |level, voice_focus| Settings {
                noise: Some(Noise::Ambient { level, voice_focus }),
                ..settings
            };
            let step = |id: &'static str, label, target: u8, cx: &mut Context<Self>| {
                let possible = range.contains(&target) && target != level;
                theme::step_button(id, label, possible).when(possible, |button| {
                    button.on_click(cx.listener(move |panel, _, _, cx| {
                        edit(panel, set(target, voice_focus), cx);
                    }))
                })
            };
            let level_control = stepper(
                step("level-down", "‹", level.saturating_sub(1), cx),
                level.to_string(),
                step("level-up", "›", level.saturating_add(1), cx),
            );
            rows.push(small_row("Ambient level", level_control).into_any_element());
            rows.push(
                small_row(
                    "Focus on voices",
                    theme::switch("voices-switch", voice_focus, true),
                )
                .id("voices")
                .cursor_pointer()
                .on_click(cx.listener(move |panel, _, _, cx| {
                    edit(panel, set(level, !voice_focus), cx);
                }))
                .into_any_element(),
            );
        }

        // Presets come from the headphones, so without them there's nothing to pick.
        let presets: Vec<u8> = self
            .snapshot
            .as_ref()
            .and_then(|state| state.equalizer())
            .map(|eq| eq.presets.iter().map(|(id, _)| *id).collect())
            .unwrap_or_default();
        let possible = !presets.is_empty();
        let step = |id: &'static str, label, delta, cx: &mut Context<Self>| {
            let settings = Settings {
                eq_preset: step_preset(&presets, settings.eq_preset, delta),
                ..settings
            };
            theme::step_button(id, label, possible).when(possible, |button| {
                button.on_click(cx.listener(move |panel, _, _, cx| edit(panel, settings, cx)))
            })
        };
        let preset = settings
            .eq_preset
            .map_or("Don't change".into(), preset_name);
        let eq_control = stepper(
            step("eq-previous", "‹", -1, cx),
            preset,
            step("eq-next", "›", 1, cx),
        );
        rows.push(small_row("Equaliser", eq_control).into_any_element());
        rows
    }
}

/// A feature's switch. It explains itself, or says why it can't work here.
fn feature(
    id: &'static str,
    title: &'static str,
    explanation: impl Into<SharedString>,
    problem: Option<&str>,
    on: bool,
    toggle: impl Fn(&mut Config) + 'static,
    cx: &mut Context<Panel>,
) -> AnyElement {
    // What is on can always be turned off.
    let possible = on || problem.is_none();
    let subtitle = problem.map_or_else(|| explanation.into(), |problem| problem.to_owned().into());
    theme::row(
        title,
        Some(subtitle),
        theme::switch((id, 0usize), on, possible),
    )
    .id(id)
    .when(possible, |row| {
        row.cursor_pointer()
            .on_click(cx.listener(move |panel, _, _, cx| panel.configure_automation(&toggle, cx)))
    })
    .into_any_element()
}

/// A line inside a profile: a label and its control, one below the other when
/// there isn't enough room.
fn small_row(label: impl Into<SharedString>, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x_4()
        .gap_y_2()
        .child(div().text_sm().child(label.into()))
        .child(control)
}

/// `‹ value ›`
fn stepper(
    previous: impl IntoElement,
    value: impl Into<SharedString>,
    next: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(previous)
        .child(
            div()
                .min_w(px(130.0))
                .flex()
                .justify_center()
                .text_sm()
                .child(value.into()),
        )
        .child(next)
}

/// The equaliser choice next to `current`: leaving it alone, or one of `presets`.
fn step_preset(presets: &[u8], current: Option<u8>, delta: isize) -> Option<u8> {
    // Place 0 leaves the equaliser alone, and place n is the nth preset.
    let place = current
        .and_then(|current| presets.iter().position(|preset| *preset == current))
        .map_or(0, |index| index + 1);
    let next = (place as isize + delta).rem_euclid(presets.len() as isize + 1) as usize;
    next.checked_sub(1).map(|index| presets[index])
}

#[cfg(test)]
mod tests {
    use super::step_preset;

    #[test]
    fn the_equaliser_steps_through_every_preset_and_leaving_it_alone() {
        let presets = [0x00, 0x16, 0x17];
        assert_eq!(step_preset(&presets, None, 1), Some(0x00));
        assert_eq!(step_preset(&presets, Some(0x16), 1), Some(0x17));
        assert_eq!(step_preset(&presets, Some(0x17), 1), None);
        assert_eq!(step_preset(&presets, None, -1), Some(0x17));
        assert_eq!(step_preset(&presets, Some(0x00), -1), None);
        // From a preset these headphones don't have, start over.
        assert_eq!(step_preset(&presets, Some(0xA5), 1), Some(0x00));
    }
}
