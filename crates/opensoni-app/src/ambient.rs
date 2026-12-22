//! Ambient level slider.
//!
//! The level follows the pointer and is written while dragging; the panel
//! queues writes, so the headphones always end on the last value.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui::{
    Bounds, Context, CursorStyle, IntoElement, MouseButton, MouseDownEvent, Pixels, canvas, div,
    prelude::*, px, rgb,
};
use opensoni_proto::command::NoiseMode;

use crate::bluetooth::Command;
use crate::panel::Panel;
use crate::theme::{MUTED, TEXT, TRACK};

const TRACK_HEIGHT: f32 = 24.0;
const GROOVE_HEIGHT: f32 = 4.0;
const KNOB_SIZE: f32 = 20.0;

/// A level the user picked that the headphones haven't confirmed yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Edit {
    level: u8,
    /// The mouse button is still down.
    held: bool,
}

#[derive(Default)]
pub struct AmbientUi {
    edit: Option<Edit>,
    track: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl AmbientUi {
    /// Drops a released edit once every write has finished.
    pub fn settle(&mut self) {
        if self.edit.is_some_and(|edit| !edit.held) {
            self.edit = None;
        }
    }
}

/// The current level, or the one being dragged to, and the range it sits in.
pub fn shown_level(panel: &Panel) -> Option<u8> {
    let range = panel.ambient_range();
    panel
        .ambient
        .edit
        .map(|edit| edit.level)
        .or_else(|| panel.ambient_level())
        .or_else(|| panel.noise().map(|status| status.ambient_level))
        .filter(|level| range.contains(level))
}

/// "14 / 20", or a dash before the level is known.
pub fn level_text(panel: &Panel) -> String {
    match shown_level(panel) {
        Some(level) => format!("{level} / {}", panel.ambient_range().end()),
        None => "–".to_owned(),
    }
}

/// Whether the slider responds: only in Ambient mode.
pub fn enabled(panel: &Panel) -> bool {
    panel.ambient_level().is_some()
}

/// The horizontal slider. `ring` is the background it sits on, drawn around the knob.
pub fn slider(panel: &Panel, ring: u32, cx: &mut Context<Panel>) -> impl IntoElement {
    let enabled = enabled(panel);
    let range = panel.ambient_range();
    let fraction = shown_level(panel).map_or(0.0, |level| fraction(level, &range));
    let track = panel.ambient.track.clone();

    div()
        .id("ambient-slider")
        .relative()
        .w_full()
        .h(px(TRACK_HEIGHT))
        .when(!enabled, |d| d.opacity(0.5))
        .when(enabled, |d| d.cursor(CursorStyle::ResizeLeftRight))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|panel, event: &MouseDownEvent, _, cx| {
                panel.ambient_press(event.position.x, cx);
            }),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px((TRACK_HEIGHT - GROOVE_HEIGHT) / 2.0))
                .h(px(GROOVE_HEIGHT))
                .rounded_full()
                .bg(rgb(TRACK)),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px((TRACK_HEIGHT - GROOVE_HEIGHT) / 2.0))
                .w(gpui::relative(fraction))
                .h(px(GROOVE_HEIGHT))
                .rounded_full()
                .bg(rgb(MUTED)),
        )
        .child(
            // The knob sits inside a box inset by half its size, so 0% and
            // 100% keep it inside the track.
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(KNOB_SIZE / 2.0))
                .right(px(KNOB_SIZE / 2.0))
                .child(
                    div()
                        .absolute()
                        .left(gpui::relative(fraction))
                        .ml(px(-KNOB_SIZE / 2.0))
                        .top(px((TRACK_HEIGHT - KNOB_SIZE) / 2.0))
                        .size(px(KNOB_SIZE))
                        .rounded_full()
                        .border(px(4.0))
                        .border_color(rgb(ring))
                        .bg(rgb(TEXT)),
                ),
        )
        .child(
            canvas(
                move |bounds, _, _| {
                    *track.borrow_mut() = Some(bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
}

fn fraction(level: u8, range: &RangeInclusive<u8>) -> f32 {
    let span = f32::from(range.end().saturating_sub(*range.start())).max(1.0);
    (f32::from(level.saturating_sub(*range.start())) / span).clamp(0.0, 1.0)
}

/// The level for a pointer `x` pixels from the left of a track `width` wide.
fn level_at(x: f32, width: f32, range: &RangeInclusive<u8>) -> u8 {
    let usable = (width - KNOB_SIZE).max(1.0);
    let fraction = ((x - KNOB_SIZE / 2.0) / usable).clamp(0.0, 1.0);
    let span = f32::from(range.end().saturating_sub(*range.start()));
    let level = f32::from(*range.start()) + (fraction * span).round();
    (level as u8).clamp(*range.start(), *range.end())
}

impl Panel {
    /// The current ambient level, only while Ambient mode is on.
    pub(crate) fn ambient_level(&self) -> Option<u8> {
        match self.noise()?.mode {
            NoiseMode::Ambient { level, .. } => Some(level),
            _ => None,
        }
    }

    fn ambient_level_at(&self, x: Pixels) -> Option<u8> {
        let bounds = (*self.ambient.track.borrow())?;
        Some(level_at(
            f32::from(x - bounds.left()),
            f32::from(bounds.size.width),
            &self.ambient_range(),
        ))
    }

    fn ambient_press(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if self.ambient_level().is_none() {
            return;
        }
        if let Some(level) = self.ambient_level_at(x) {
            self.ambient.edit = Some(Edit { level, held: true });
            self.write_ambient(level, cx);
            cx.notify();
        }
    }

    /// Follows the pointer anywhere in the window while the slider is held.
    pub(crate) fn ambient_drag(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(edit) = self.ambient.edit.filter(|edit| edit.held) else {
            return;
        };
        if let Some(level) = self.ambient_level_at(x)
            && level != edit.level
        {
            self.ambient.edit = Some(Edit { level, held: true });
            self.write_ambient(level, cx);
            cx.notify();
        }
    }

    pub(crate) fn ambient_release(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.ambient.edit.filter(|edit| edit.held) else {
            return;
        };
        self.ambient.edit = Some(Edit {
            held: false,
            ..edit
        });
        if !self.busy() {
            self.ambient.settle();
        }
        cx.notify();
    }

    fn write_ambient(&mut self, level: u8, cx: &mut Context<Self>) {
        let Some(status) = self.noise() else { return };
        let mode = NoiseMode::Ambient {
            level,
            voice_focus: status.voice_focus,
        };
        if status.mode != mode {
            self.send(Command::Noise(mode), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_pointer_position_to_levels() {
        let range = 1..=20;
        let width = 300.0;
        assert_eq!(level_at(0.0, width, &range), 1);
        assert_eq!(level_at(width, width, &range), 20);
        assert_eq!(level_at(-40.0, width, &range), 1);
        assert_eq!(level_at(width + 40.0, width, &range), 20);
        for level in 1..=20 {
            let x = KNOB_SIZE / 2.0 + fraction(level, &range) * (width - KNOB_SIZE);
            assert_eq!(level_at(x, width, &range), level);
        }
    }

    #[test]
    fn handles_ranges_starting_at_zero() {
        let range = 0..=20;
        assert_eq!(fraction(0, &range), 0.0);
        assert_eq!(fraction(20, &range), 1.0);
        assert_eq!(fraction(10, &range), 0.5);
        assert_eq!(level_at(150.0, 300.0, &range), 10);
    }
}
