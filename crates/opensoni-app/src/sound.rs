//! Sound pieces: equaliser presets and sliders, codec, DSEE and connection
//! priority, plus the alert banner.
//!
//! Every row appears only when the headphones reported that value, which they
//! do only for functions in their support list.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, CursorStyle, IntoElement, MouseButton, MouseDownEvent, Pixels,
    SharedString, Task, canvas, div, prelude::*, px, rgb,
};
use opensoni_audio::CodecChoices;
use opensoni_core::{DeviceState, EqualizerState};
use opensoni_proto::profile::{BandInfo, Codec, ConnectionPriority};
use opensoni_proto::sound::{self, Alert};

use crate::bluetooth::Command;
use crate::panel::Panel;
use crate::theme;

pub fn has_sound(state: &DeviceState) -> bool {
    state.codec().is_some()
        || state.dsee().is_some()
        || state.connection_priority().is_some()
        || state.equalizer().is_some()
}

/// Preset pills, like the design's "Off · Bright · Speech · Custom" row.
pub fn eq_presets(eq: &EqualizerState, cx: &mut Context<Panel>) -> impl IntoElement {
    let mut pills = theme::pills();
    for (index, (preset, name)) in eq.presets.iter().enumerate() {
        let (preset, selected) = (*preset, *preset == eq.preset);
        pills = pills.child(
            theme::pill(("eq-preset", index), name.clone(), selected, eq.available).on_click(
                cx.listener(move |panel, _, _, cx| {
                    if !selected {
                        panel.send(Command::EqPreset(preset), cx);
                    }
                }),
            ),
        );
    }
    if eq.presets.is_empty() {
        pills = pills.child(theme::pill(
            "eq-preset-only",
            sound::preset_name(eq.preset),
            true,
            false,
        ));
    }
    pills
}

/// Why the sliders can't move right now, if they can't.
pub fn eq_hint(eq: &EqualizerState) -> Option<&'static str> {
    if !eq.available {
        Some("The headphones have turned the equaliser off for now.")
    } else if !eq.editable() {
        Some("Choose Custom or a User Setting preset to move the sliders.")
    } else {
        None
    }
}

/// The vertical sliders, `height` pixels tall. `ring` is the background they sit on.
pub fn eq_sliders(
    eq: &EqualizerState,
    ui: &SoundUi,
    height: f32,
    ring: u32,
    cx: &mut Context<Panel>,
) -> impl IntoElement {
    let editable = eq.editable();
    let max = eq.layout.max_level.max(1);
    let mut sliders = div()
        .flex()
        .items_end()
        .w_full()
        .when(!editable, |d| d.opacity(0.6));
    for (slot, (label, level)) in eq_slots(eq).into_iter().enumerate() {
        let shown = ui
            .eq_edit
            .filter(|edit| edit.slot == slot)
            .map_or(level, |edit| edit.level);
        let held = ui
            .eq_edit
            .is_some_and(|edit| edit.slot == slot && edit.held);
        if slot == 1 && eq.clear_bass.is_some() {
            sliders = sliders.child(
                div()
                    .w(px(1.0))
                    .h(px(height))
                    .mb(px(30.0))
                    .bg(rgb(theme::BORDER)),
            );
        }
        let slider = Slider {
            slot,
            label,
            level: shown,
            max,
            height,
            ring,
            editable,
            held,
        };
        sliders = sliders.child(slider.render(ui, cx));
    }
    sliders
}

const TRACK_WIDTH: f32 = 30.0;
const KNOB_SIZE: f32 = 24.0;
const GROOVE_WIDTH: f32 = 6.0;

/// One vertical equaliser key: the level above, a draggable track, and the band below.
struct Slider {
    slot: usize,
    label: String,
    level: i8,
    max: i8,
    height: f32,
    ring: u32,
    editable: bool,
    held: bool,
}

impl Slider {
    fn render(self, ui: &SoundUi, cx: &mut Context<Panel>) -> impl IntoElement {
        let Slider {
            slot,
            label,
            level,
            max,
            height,
            ring,
            editable,
            held,
        } = self;
        let knob_centre = knob_centre(level, max, height);
        let zero = height / 2.0;
        let (fill_top, fill_height) = if knob_centre < zero {
            (knob_centre, zero - knob_centre)
        } else {
            (zero, knob_centre - zero)
        };
        let groove_left = (TRACK_WIDTH - GROOVE_WIDTH) / 2.0;
        let tracks = ui.tracks.clone();
        let track = div()
            .id(("eq-slider", slot))
            .relative()
            .w(px(TRACK_WIDTH))
            .h(px(height))
            .when(editable, |d| d.cursor(CursorStyle::ResizeUpDown))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                    panel.eq_press(slot, event.position.y, cx);
                }),
            )
            // Groove, centre mark, fill from 0 to the level, and the knob.
            .child(
                div()
                    .absolute()
                    .left(px(groove_left))
                    .top_0()
                    .w(px(GROOVE_WIDTH))
                    .h_full()
                    .rounded_full()
                    .bg(rgb(theme::TRACK)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(groove_left - 4.0))
                    .top(px(zero))
                    .w(px(GROOVE_WIDTH + 8.0))
                    .h(px(1.0))
                    .bg(rgb(theme::BORDER_STRONG)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(groove_left))
                    .top(px(fill_top))
                    .w(px(GROOVE_WIDTH))
                    .h(px(fill_height))
                    .rounded_full()
                    .bg(rgb(if held {
                        theme::MUTED
                    } else {
                        theme::BORDER_STRONG
                    })),
            )
            .child(
                div()
                    .absolute()
                    .left(px((TRACK_WIDTH - KNOB_SIZE) / 2.0))
                    .top(px(knob_centre - KNOB_SIZE / 2.0))
                    .size(px(KNOB_SIZE))
                    .rounded_full()
                    .border(px(5.0))
                    .border_color(rgb(ring))
                    .bg(rgb(theme::TEXT)),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        tracks.borrow_mut().insert(slot, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(if held || level != 0 {
                        theme::TEXT
                    } else {
                        theme::MUTED
                    }))
                    .child(if level == 0 {
                        "0".to_owned()
                    } else {
                        format!("{level:+}")
                    }),
            )
            .child(track)
            .child(
                theme::mono(div())
                    .h(px(30.0))
                    .text_size(px(11.0))
                    .text_center()
                    .text_color(rgb(theme::FAINT))
                    .child(label.to_uppercase()),
            )
    }
}

/// Where the knob centre sits, in pixels from the top of the track.
fn knob_centre(level: i8, max: i8, height: f32) -> f32 {
    let pad = KNOB_SIZE / 2.0;
    let fraction = (f32::from(level) + f32::from(max)) / (2.0 * f32::from(max));
    pad + (1.0 - fraction.clamp(0.0, 1.0)) * (height - 2.0 * pad)
}

/// The level for a pointer at `y` pixels below the top of a track `height` tall.
fn level_at(y: f32, height: f32, max: i8) -> i8 {
    let pad = KNOB_SIZE / 2.0;
    let usable = (height - 2.0 * pad).max(1.0);
    let fraction = (1.0 - (y - pad) / usable).clamp(0.0, 1.0);
    let level = (fraction * 2.0 * f32::from(max) - f32::from(max)).round();
    level.clamp(-f32::from(max), f32::from(max)) as i8
}

/// Clear Bass first (when present), then the bands, as `(label, level)`.
fn eq_slots(eq: &EqualizerState) -> Vec<(String, i8)> {
    eq.clear_bass
        .map(|level| ("Clear bass".to_owned(), level))
        .into_iter()
        .chain(
            eq.bands
                .iter()
                .enumerate()
                .map(|(index, (label, level))| (band_label(*label, index), *level)),
        )
        .collect()
}

/// The write that sets slider `slot` to `level`, or `None` when nothing changes.
fn eq_command(eq: &EqualizerState, slot: usize, level: i8) -> Option<Command> {
    let mut clear_bass = eq.clear_bass;
    let mut bands: Vec<i8> = eq.bands.iter().map(|(_, level)| *level).collect();
    let band = match clear_bass.as_mut() {
        Some(bass) if slot == 0 => bass,
        Some(_) => bands.get_mut(slot - 1)?,
        None => bands.get_mut(slot)?,
    };
    if *band == level {
        return None;
    }
    *band = level;
    Some(Command::EqBands(clear_bass, bands))
}

/// A slider the user is moving, or one whose new level is still being written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EqEdit {
    slot: usize,
    level: i8,
    /// The mouse button is still down.
    held: bool,
}

/// UI-only state for the sound section.
#[derive(Default)]
pub struct SoundUi {
    eq_edit: Option<EqEdit>,
    /// Track bounds from the last frame, by slot, to turn pointer positions into levels.
    tracks: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    codecs: Option<CodecChoices>,
    codec_address: Option<String>,
    codec_reported: Option<Codec>,
    codec_busy: bool,
    codec_error: Option<String>,
    codec_task: Option<Task<()>>,
}

impl SoundUi {
    /// Forgets a released edit once its write has finished; a held slider stays put.
    pub fn reset_edit(&mut self) {
        if self.eq_edit.is_some_and(|edit| !edit.held) {
            self.eq_edit = None;
        }
    }
}

impl Panel {
    fn eq_state(&self) -> Option<EqualizerState> {
        self.snapshot.as_ref()?.equalizer()
    }

    fn eq_level_at(&self, slot: usize, y: Pixels, max: i8) -> Option<i8> {
        let bounds = *self.sound.tracks.borrow().get(&slot)?;
        Some(level_at(
            f32::from(y - bounds.top()),
            f32::from(bounds.size.height),
            max,
        ))
    }

    fn eq_press(&mut self, slot: usize, y: Pixels, cx: &mut Context<Self>) {
        let Some(eq) = self.eq_state() else { return };
        if !eq.editable() {
            return;
        }
        if let Some(level) = self.eq_level_at(slot, y, eq.layout.max_level.max(1)) {
            self.sound.eq_edit = Some(EqEdit {
                slot,
                level,
                held: true,
            });
            cx.notify();
        }
    }

    /// Follows the pointer anywhere in the window while a slider is held.
    pub(crate) fn eq_drag(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(edit) = self.sound.eq_edit.filter(|edit| edit.held) else {
            return;
        };
        let Some(eq) = self.eq_state() else { return };
        if let Some(level) = self.eq_level_at(edit.slot, y, eq.layout.max_level.max(1))
            && level != edit.level
        {
            self.sound.eq_edit = Some(EqEdit { level, ..edit });
            cx.notify();
        }
    }

    /// Writes the held slider's level once the button comes up.
    pub(crate) fn eq_release(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.sound.eq_edit.filter(|edit| edit.held) else {
            return;
        };
        let command = self
            .eq_state()
            .and_then(|eq| eq_command(&eq, edit.slot, edit.level));
        match command {
            Some(command) => {
                self.sound.eq_edit = Some(EqEdit {
                    held: false,
                    ..edit
                });
                self.send(command, cx);
                if !self.busy() {
                    self.sound.eq_edit = None;
                }
            }
            None => self.sound.eq_edit = None,
        }
        cx.notify();
    }

    /// Re-reads the codec profiles when the headphones change or report a new codec.
    pub(crate) fn refresh_codecs(&mut self, cx: &mut Context<Self>) {
        let address = self.device.as_ref().map(|device| device.address.clone());
        let reported = self.snapshot.as_ref().and_then(DeviceState::codec);
        if address.is_none() {
            self.sound.codecs = None;
            self.sound.codec_address = None;
            return;
        }
        if address == self.sound.codec_address
            && reported == self.sound.codec_reported
            && self.sound.codecs.is_some()
        {
            return;
        }
        if self.sound.codec_busy {
            return;
        }
        self.sound.codec_address = address.clone();
        self.sound.codec_reported = reported;
        self.run_codec_task(address, None, cx);
    }

    fn switch_codec(&mut self, profile: String, cx: &mut Context<Self>) {
        if self.sound.codec_busy {
            return;
        }
        let address = self.device.as_ref().map(|device| device.address.clone());
        self.run_codec_task(address, Some(profile), cx);
    }

    /// Runs `pactl` off the UI thread: optionally switches profile, then lists the choices.
    fn run_codec_task(
        &mut self,
        address: Option<String>,
        profile: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(address) = address else { return };
        self.sound.codec_busy = true;
        let work = cx.background_spawn(async move {
            match &profile {
                Some(profile) => opensoni_audio::set_codec(&address, profile),
                None => opensoni_audio::codec_choices(&address),
            }
            .map_err(|e| e.to_string())
        });
        self.sound.codec_task = Some(cx.spawn(async move |panel, cx| {
            let result = work.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.sound.codec_busy = false;
                match result {
                    Ok(choices) => {
                        panel.sound.codecs = Some(choices);
                        panel.sound.codec_error = None;
                    }
                    Err(error) => panel.sound.codec_error = Some(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}

/// Codec, DSEE and connection priority rows, for whichever the headphones report.
pub fn sound_rows(state: &DeviceState, ui: &SoundUi, cx: &mut Context<Panel>) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    if let Some(codec) = codec_row(state, ui, cx) {
        rows.push(codec.into_any_element());
    }
    if let Some(auto) = state.dsee() {
        rows.push(
            theme::row(
                "DSEE upscaling",
                Some("Upscales compressed music".into()),
                theme::switch("dsee", auto, true).on_click(
                    cx.listener(move |panel, _, _, cx| panel.send(Command::Dsee(!auto), cx)),
                ),
            )
            .into_any_element(),
        );
    }
    if let Some(priority) = state.connection_priority() {
        let choice = |id: &'static str, label: &'static str, option: ConnectionPriority| {
            theme::pill(id, label, priority == option, true).on_click(cx.listener(
                move |panel, _, _, cx| {
                    if priority != option {
                        panel.send(Command::Priority(option), cx);
                    }
                },
            ))
        };
        rows.push(
            theme::stacked(
                "Connection priority",
                None,
                theme::pills()
                    .child(choice(
                        "priority-quality",
                        "Sound quality",
                        ConnectionPriority::SoundQuality,
                    ))
                    .child(choice(
                        "priority-connection",
                        "Stable connection",
                        ConnectionPriority::ConnectionStability,
                    )),
            )
            .into_any_element(),
        );
    }
    rows
}

/// The codec in use: this computer's active profile, else what the headphones report.
pub fn codec_name(state: &DeviceState, ui: &SoundUi) -> Option<String> {
    ui.codecs
        .as_ref()
        .and_then(|choices| choices.active_profile())
        .map(|profile| profile.codec.clone())
        .or_else(|| state.codec().map(codec_label))
}

fn codec_row(state: &DeviceState, ui: &SoundUi, cx: &mut Context<Panel>) -> Option<gpui::Div> {
    let reported = state.codec();
    let Some(choices) = ui.codecs.as_ref().filter(|c| !c.profiles.is_empty()) else {
        let codec = reported?;
        return Some(theme::row(
            "Codec",
            ui.codec_error.clone().map(SharedString::from),
            theme::value(codec_label(codec)),
        ));
    };
    let busy = ui.codec_busy;
    let mut pills = theme::pills().when(busy, |d| d.opacity(0.6));
    for (index, profile) in choices.profiles.iter().enumerate() {
        let selected = profile.profile == choices.active;
        let target = profile.profile.clone();
        pills = pills.child(
            theme::pill(("codec", index), profile.codec.clone(), selected, !busy).on_click(
                cx.listener(move |panel, _, _, cx| {
                    if !selected {
                        panel.switch_codec(target.clone(), cx);
                    }
                }),
            ),
        );
    }
    let note = if let Some(error) = &ui.codec_error {
        error.clone()
    } else if choices.active_profile().is_none() {
        "This computer is using the headset (microphone) profile right now.".into()
    } else {
        let reported = reported.map_or(String::new(), |codec| {
            format!("Headphones report {}. ", codec_label(codec))
        });
        format!("{reported}Switching changes this computer's Bluetooth profile.")
    };
    Some(theme::stacked("Codec", Some(note.into()), pills))
}

pub fn alert_banner(alert: Alert, cx: &mut Context<Panel>) -> impl IntoElement {
    let answer = |id: &'static str, label: &'static str, positive: bool| {
        theme::pill(id, label, positive, true).on_click(
            cx.listener(move |panel, _, _, cx| panel.send(Command::AnswerAlert(positive), cx)),
        )
    };
    theme::card()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .border_color(rgb(theme::BORDER_STRONG))
        .child(div().text_sm().child(sound::alert_text(alert.message)))
        .when(alert.needs_answer(), |d| {
            d.child(
                div()
                    .flex()
                    .gap_2()
                    .child(answer("alert-continue", "Continue", true))
                    .child(answer("alert-cancel", "Cancel", false)),
            )
        })
}

fn band_label(label: Option<BandInfo>, index: usize) -> String {
    match label {
        Some(BandInfo::Hz(hz)) if hz >= 1000 => {
            let khz = f32::from(hz) / 1000.0;
            if khz.fract() == 0.0 {
                format!("{khz:.0} kHz")
            } else {
                format!("{khz:.1} kHz")
            }
        }
        Some(BandInfo::Hz(hz)) => format!("{hz} Hz"),
        Some(BandInfo::Khz(khz)) => format!("{khz} kHz"),
        _ => format!("Band {}", index + 1),
    }
}

pub fn codec_label(codec: Codec) -> String {
    match codec {
        Codec::Unsettled => "Not negotiated".into(),
        Codec::Sbc => "SBC".into(),
        Codec::Aac => "AAC".into(),
        Codec::Ldac => "LDAC".into(),
        Codec::AptX => "aptX".into(),
        Codec::AptXHd => "aptX HD".into(),
        Codec::Lc3 => "LC3".into(),
        Codec::Other(value) => format!("{value:#04x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_bands_from_the_device() {
        assert_eq!(band_label(Some(BandInfo::Hz(400)), 0), "400 Hz");
        assert_eq!(band_label(Some(BandInfo::Hz(1000)), 1), "1 kHz");
        assert_eq!(band_label(Some(BandInfo::Hz(2500)), 2), "2.5 kHz");
        assert_eq!(band_label(Some(BandInfo::Hz(6300)), 3), "6.3 kHz");
        assert_eq!(band_label(None, 4), "Band 5");
    }

    #[test]
    fn maps_pointer_height_to_levels() {
        let height = 180.0;
        assert_eq!(level_at(0.0, height, 10), 10);
        assert_eq!(level_at(height / 2.0, height, 10), 0);
        assert_eq!(level_at(height, height, 10), -10);
        // Outside the track clamps to the ends.
        assert_eq!(level_at(-50.0, height, 10), 10);
        assert_eq!(level_at(height + 50.0, height, 10), -10);
        for level in -10..=10 {
            assert_eq!(level_at(knob_centre(level, 10, height), height, 10), level);
        }
    }

    #[test]
    fn slider_writes_keep_the_other_bands() {
        use opensoni_proto::sound::EqualizerLayout;
        let eq = EqualizerState {
            available: true,
            preset: 0xA1,
            presets: vec![],
            layout: EqualizerLayout {
                offset: 10,
                max_level: 10,
                clear_bass: true,
            },
            clear_bass: Some(9),
            bands: [0, 0, 2, 4, 6].iter().map(|l| (None, *l)).collect(),
        };
        let Some(Command::EqBands(bass, bands)) = eq_command(&eq, 0, 3) else {
            panic!("expected a band write");
        };
        assert_eq!((bass, bands), (Some(3), vec![0, 0, 2, 4, 6]));
        let Some(Command::EqBands(bass, bands)) = eq_command(&eq, 2, -5) else {
            panic!("expected a band write");
        };
        assert_eq!((bass, bands), (Some(9), vec![0, -5, 2, 4, 6]));
        assert!(eq_command(&eq, 3, 2).is_none());
        assert!(eq_command(&eq, 9, 2).is_none());
        assert_eq!(eq_slots(&eq)[0], ("Clear bass".to_owned(), 9));
    }
}
