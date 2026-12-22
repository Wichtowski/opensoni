//! Behaviour rows: Speak-to-Chat, auto-pause, auto power off, the NC/AMB
//! button, general settings (touch panel, multipoint) and voice guidance.
//!
//! Each row appears only when the headphones reported that value.

use gpui::{AnyElement, Context, ElementId, IntoElement, SharedString, div, prelude::*, px};
use opensoni_core::DeviceState;
use opensoni_proto::behaviour::{self, NoiseButton, StcSensitivity, StcTimeout};

use crate::bluetooth::Command;
use crate::panel::Panel;
use crate::theme;

pub fn has_behaviour(state: &DeviceState) -> bool {
    state.speak_to_chat().is_some()
        || state.auto_pause().is_some()
        || state.auto_power_off().is_some()
        || state.noise_button().is_some()
        || !state.general_settings().is_empty()
        || state.voice_guidance().is_some()
}

/// The headset's own name for its multipoint switch; shown under Devices.
const MULTIPOINT: &str = "MULTIPOINT_SETTING";

/// Speak-to-Chat, then its options while it is on.
pub fn speak_to_chat_rows(state: &DeviceState, cx: &mut Context<Panel>) -> Vec<AnyElement> {
    let Some(stc) = state.speak_to_chat() else {
        return Vec::new();
    };
    let mut rows = vec![switch_row(
        "stc",
        "Speak-to-Chat",
        Some("Pauses music and lets sound in when you talk"),
        stc.enabled,
        Command::SpeakToChat(!stc.enabled),
        cx,
    )];
    if stc.enabled
        && let (Some(sensitivity), Some(timeout)) = (stc.sensitivity, stc.timeout)
    {
        let mut sensitivities = theme::pills();
        for (index, option) in StcSensitivity::ALL.into_iter().enumerate() {
            sensitivities = sensitivities.child(choice(
                ("stc-sensitivity", index).into(),
                option.label(),
                option == sensitivity,
                Command::SpeakToChatOptions(option, timeout),
                cx,
            ));
        }
        let mut timeouts = theme::pills();
        for (index, option) in StcTimeout::ALL.into_iter().enumerate() {
            timeouts = timeouts.child(choice(
                ("stc-timeout", index).into(),
                option.label(),
                option == timeout,
                Command::SpeakToChatOptions(sensitivity, option),
                cx,
            ));
        }
        rows.push(theme::stacked("Sensitivity", None, sensitivities).into_any_element());
        rows.push(theme::stacked("Ends after", None, timeouts).into_any_element());
    }
    rows
}

/// Auto-pause, auto power off, the NC/AMB button, touch panel and voice guidance.
pub fn behaviour_rows(state: &DeviceState, cx: &mut Context<Panel>) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    if let Some(enabled) = state.auto_pause() {
        rows.push(switch_row(
            "auto-pause",
            "Pause when taken off",
            Some("Music resumes when you put them back on"),
            enabled,
            Command::AutoPause(!enabled),
            cx,
        ));
    }

    if let Some(auto_off) = state.auto_power_off()
        && !auto_off.options.is_empty()
    {
        let mut options = theme::pills();
        for (index, option) in auto_off.options.iter().copied().enumerate() {
            options = options.child(choice(
                ("auto-off", index).into(),
                behaviour::auto_power_off_label(option),
                option == auto_off.current,
                Command::AutoPowerOff(option),
                cx,
            ));
        }
        rows.push(theme::stacked("Auto power off", None, options).into_any_element());
    }

    if let Some(button) = state.noise_button() {
        rows.push(noise_button(button, cx).into_any_element());
    }

    for setting in state.general_settings() {
        if setting.name == MULTIPOINT {
            continue;
        }
        let (slot, enabled) = (setting.slot, setting.enabled);
        rows.push(switch_row(
            ElementId::from(("general", usize::from(slot))),
            setting.label(),
            None,
            enabled,
            Command::General(slot, !enabled),
            cx,
        ));
    }

    if let Some(enabled) = state.voice_guidance() {
        rows.push(switch_row(
            "voice-guidance",
            "Voice guidance",
            Some("Spoken prompts such as battery level"),
            enabled,
            Command::VoiceGuidance(!enabled),
            cx,
        ));
    }
    rows
}

/// Multipoint and the paired-device count.
pub fn device_rows(state: &DeviceState, cx: &mut Context<Panel>) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    if let Some(setting) = state.general_setting(MULTIPOINT) {
        let (slot, enabled) = (setting.slot, setting.enabled);
        rows.push(switch_row(
            "multipoint",
            setting.label(),
            Some("Stay connected to two devices at once"),
            enabled,
            Command::General(slot, !enabled),
            cx,
        ));
    }
    if let Some((paired, connected)) = state.paired_devices() {
        rows.push(
            theme::row(
                "Paired devices",
                None,
                theme::value(format!("{paired} paired · {connected} connected")),
            )
            .into_any_element(),
        );
    }
    rows
}

/// The NC/AMB button's cycle, stepped with ‹ ›.
fn noise_button(current: Option<NoiseButton>, cx: &mut Context<Panel>) -> impl IntoElement {
    let options = NoiseButton::ALL;
    let index = current.and_then(|button| options.iter().position(|o| *o == button));
    let step = |delta: isize| {
        let base = index.map_or(0, |i| i as isize);
        options[(base + delta).rem_euclid(options.len() as isize) as usize]
    };
    let button = |id: &'static str, label: &'static str, target: NoiseButton| {
        theme::step_button(id, label, true).on_click(
            cx.listener(move |panel, _, _, cx| panel.send(Command::NoiseButton(target), cx)),
        )
    };
    theme::row(
        "NC/AMB button",
        Some(
            if current.is_none() {
                "The button uses a cycle OpenSoni doesn't know yet."
            } else {
                "What each press switches between"
            }
            .into(),
        ),
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(button("nc-button-previous", "‹", step(-1)))
            .child(
                div()
                    .min_w(px(150.0))
                    .flex()
                    .justify_center()
                    .text_sm()
                    .child(current.map_or("Unknown", NoiseButton::label)),
            )
            .child(button("nc-button-next", "›", step(1))),
    )
}

/// A row with a switch on the right; clicking anywhere on it flips the switch.
fn switch_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    subtitle: Option<&'static str>,
    enabled: bool,
    command: Command,
    cx: &mut Context<Panel>,
) -> AnyElement {
    let id: ElementId = id.into();
    theme::row(
        title,
        subtitle.map(SharedString::from),
        theme::switch(ElementId::from((id.clone(), "switch")), enabled, true),
    )
    .id(id)
    .cursor_pointer()
    .on_click(cx.listener(move |panel, _, _, cx| panel.send(command.clone(), cx)))
    .into_any_element()
}

fn choice(
    id: ElementId,
    label: impl Into<SharedString>,
    selected: bool,
    command: Command,
    cx: &mut Context<Panel>,
) -> impl IntoElement {
    theme::pill(id, label, selected, true).on_click(cx.listener(move |panel, _, _, cx| {
        if !selected {
            panel.send(command.clone(), cx);
        }
    }))
}
