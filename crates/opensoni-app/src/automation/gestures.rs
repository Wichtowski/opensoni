//! What headphone gestures do, everywhere and in single apps.

use std::mem::discriminant;

use gpui::{AnyElement, Context, SharedString, div, prelude::*, rgb};
use opensoni_desktop::config::{Action, Actions, Config, Gesture, Gestures};

use super::{AutomationUi, feature, small_row, stepper};
use crate::panel::Panel;
use crate::theme;

const GESTURES: [(Gesture, &str); 6] = [
    (Gesture::PlayPause, "Play/pause"),
    (Gesture::PlayPauseTwice, "Play/pause twice"),
    (Gesture::Next, "Next track"),
    (Gesture::NextTwice, "Next track twice"),
    (Gesture::Previous, "Previous track"),
    (Gesture::PreviousTwice, "Previous track twice"),
];

/// How soon a second press has to follow, in milliseconds.
const WINDOWS: std::ops::RangeInclusive<u16> = 200..=1200;
const WINDOW_STEP: u16 = 100;

/// Where a gesture does something.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Everywhere,
    /// Only while this app is in front.
    App(usize),
}

impl Scope {
    fn actions(self, config: &mut Config) -> Option<&mut Actions> {
        match self {
            Self::Everywhere => Some(&mut config.gestures.actions),
            Self::App(index) => {
                let profile = config.app_profiles.apps.get_mut(index)?;
                Some(&mut profile.gestures)
            }
        }
    }
}

impl Panel {
    pub(super) fn gesture_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ui = &self.automation;
        let gestures = &ui.config.gestures;
        let mut rows = vec![feature(
            "gestures",
            "Gestures",
            self.gesture_news(),
            ui.view.gesture_problem.as_deref(),
            gestures.enabled,
            |config| config.gestures.enabled ^= true,
            cx,
        )];
        if !gestures.enabled {
            return rows;
        }
        let list = GESTURES.map(|(gesture, name)| {
            let action = gestures.actions.get(&gesture).unwrap_or(&Action::Normal);
            self.gesture_row(Scope::Everywhere, gesture, name, action, cx)
        });
        // They send the same key then as for a tap.
        let auto_pause = self.snapshot.as_ref().and_then(|state| state.auto_pause());
        let changed = ui.config.changed_gestures();
        let surprise = changed.contains(&Gesture::PlayPause) && auto_pause == Some(true);
        rows.push(
            div()
                .id("gesture-actions")
                .flex()
                .flex_col()
                .gap_3()
                .children(list)
                .when(surprise, |list| {
                    list.child(theme::hint(
                        "Taking the headphones off counts as play/pause too, as long as \
                         “Pause when taken off” is on under Behaviour",
                    ))
                })
                .into_any_element(),
        );
        rows.push(self.window_row(gestures, cx));
        rows
    }

    /// Whether gestures arrive, since that depends on more than OpenSoni.
    fn gesture_news(&self) -> String {
        let AutomationUi { config, view, .. } = &self.automation;
        let last = view.last_gesture.and_then(|last| {
            let mut gestures = GESTURES.iter();
            let (_, name) = gestures.find(|(gesture, _)| *gesture == last)?;
            Some(name.to_lowercase())
        });
        if !config.gestures.enabled {
            "Give the headphones' media gestures something else to do".into()
        } else if config.changed_gestures().is_empty() {
            "On. Choose what the gestures below should do".into()
        } else if let Some(last) = last {
            format!("On. The last gesture was {last}")
        } else if view.gesture_rival {
            "On, but mpris-proxy is running too. If it started first, it gets all gestures".into()
        } else {
            "On. No gesture has arrived yet".into()
        }
    }

    /// The gestures that do something else in one app, and buttons to add more.
    pub(super) fn app_gestures(
        &self,
        index: usize,
        actions: &Actions,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.automation.config.gestures.enabled {
            return Vec::new();
        }
        let scope = Scope::App(index);
        let mut rows = Vec::new();
        let mut more = theme::pills();
        for (place, (gesture, name)) in GESTURES.into_iter().enumerate() {
            if let Some(action) = actions.get(&gesture) {
                rows.push(self.gesture_row(scope, gesture, name, action, cx));
                continue;
            }
            more = more.child(
                theme::pill(("add-gesture", place), name, false, true).on_click(cx.listener(
                    move |panel, _, _, cx| {
                        panel.set_gesture(scope, gesture, Some(Action::Normal), cx);
                    },
                )),
            );
        }
        if actions.len() < GESTURES.len() {
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().child("Change a gesture in this app"))
                    .child(more)
                    .into_any_element(),
            );
        }
        rows
    }

    fn gesture_row(
        &self,
        scope: Scope,
        gesture: Gesture,
        name: &'static str,
        action: &Action,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step = |id: &'static str, label, delta, cx: &mut Context<Self>| {
            let next = step_action(action, delta);
            theme::step_button(id, label, true).on_click(cx.listener(move |panel, _, _, cx| {
                panel.set_gesture(scope, gesture, Some(next.clone()), cx);
            }))
        };
        let mut control = stepper(
            step("previous-action", "‹", -1, cx),
            action_name(action),
            step("next-action", "›", 1, cx),
        );
        if scope != Scope::Everywhere {
            let remove = theme::pill("remove-gesture", "Remove", false, true);
            control =
                control
                    .flex_wrap()
                    .child(remove.on_click(cx.listener(move |panel, _, _, cx| {
                        panel.set_gesture(scope, gesture, None, cx);
                    })));
        }
        let command = match action {
            Action::Command(command) => Some(self.command_row(scope, gesture, command, cx)),
            _ => None,
        };
        div()
            .id(name)
            .flex()
            .flex_col()
            .gap_2()
            .child(small_row(name, control))
            .children(command)
            .into_any_element()
    }

    /// The window has no text input, so commands come from the clipboard.
    fn command_row(
        &self,
        scope: Scope,
        gesture: Gesture,
        command: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let text: SharedString = if command.is_empty() {
            "Copy a command, then paste it here. It runs in a shell".into()
        } else {
            command.to_owned().into()
        };
        let paste = theme::pill("paste-command", "Paste", false, true).on_click(cx.listener(
            move |panel, _, _, cx| {
                let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                    return;
                };
                let command = Action::Command(text.trim().to_owned());
                panel.set_gesture(scope, gesture, Some(command), cx);
            },
        ));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                theme::mono(div())
                    .min_w_0()
                    .text_sm()
                    .text_color(rgb(theme::MUTED))
                    .child(text),
            )
            .child(paste.flex_shrink_0())
            .into_any_element()
    }

    fn window_row(&self, gestures: &Gestures, cx: &mut Context<Self>) -> AnyElement {
        let current = gestures.twice_within_ms;
        let step = |id: &'static str, label, target: u16, cx: &mut Context<Self>| {
            let possible = WINDOWS.contains(&target);
            theme::step_button(id, label, possible).when(possible, |button| {
                button.on_click(cx.listener(move |panel, _, _, cx| {
                    panel.configure_automation(
                        |config| config.gestures.twice_within_ms = target,
                        cx,
                    );
                }))
            })
        };
        theme::row(
            "Time for a second press",
            Some("A single one waits this long, if two do something else".into()),
            stepper(
                step("window-down", "‹", current.saturating_sub(WINDOW_STEP), cx),
                format!("{current} ms"),
                step("window-up", "›", current.saturating_add(WINDOW_STEP), cx),
            ),
        )
        .flex_wrap()
        .into_any_element()
    }

    /// `None` takes the gesture out of an app's profile.
    fn set_gesture(
        &mut self,
        scope: Scope,
        gesture: Gesture,
        action: Option<Action>,
        cx: &mut Context<Self>,
    ) {
        let change = |config: &mut Config| {
            let Some(actions) = scope.actions(config) else {
                return;
            };
            match action {
                // There's nothing for it to override here.
                Some(Action::Normal) if scope == Scope::Everywhere => actions.remove(&gesture),
                Some(action) => actions.insert(gesture, action),
                None => actions.remove(&gesture),
            };
        };
        self.configure_automation(change, cx);
    }
}

fn action_name(action: &Action) -> &'static str {
    match action {
        Action::Normal => "As usual",
        Action::SwitchNoise => "Switch noise mode",
        Action::NoiseCancelling => "Noise cancelling",
        Action::Ambient => "Ambient sound",
        Action::NoiseOff => "Noise control off",
        Action::MuteMicrophone => "Mute microphone",
        Action::Command(_) => "Run a command",
    }
}

/// The action next to `current`, all the way around.
fn step_action(current: &Action, delta: isize) -> Action {
    let all = [
        Action::Normal,
        Action::SwitchNoise,
        Action::NoiseCancelling,
        Action::Ambient,
        Action::NoiseOff,
        Action::MuteMicrophone,
        Action::Command(String::new()),
    ];
    let same = |action| discriminant(action) == discriminant(current);
    let place = all.iter().position(same).unwrap_or_default() as isize;
    all[(place + delta).rem_euclid(all.len() as isize) as usize].clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stepper_goes_through_every_action_and_around() {
        let mut action = Action::Normal;
        let mut names = Vec::new();
        for _ in 0..8 {
            names.push(action_name(&action));
            action = step_action(&action, 1);
        }
        assert_eq!(
            names,
            [
                "As usual",
                "Switch noise mode",
                "Noise cancelling",
                "Ambient sound",
                "Noise control off",
                "Mute microphone",
                "Run a command",
                "As usual",
            ]
        );
        assert_eq!(
            step_action(&Action::Normal, -1),
            Action::Command(String::new())
        );
        assert_eq!(
            step_action(&Action::Command("notify-send hello".into()), -1),
            Action::MuteMicrophone
        );
    }
}
