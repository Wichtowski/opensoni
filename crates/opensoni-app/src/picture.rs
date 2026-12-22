//! The headphones picture with callouts, in the style of a product page.
//!
//! The renders and their callout targets come from `tools/render/render.py`,
//! from "Sony wh 1000xm5" by Angelica_Andreasson and "SONY headphone WH-1000XM4"
//! by Chizuko V (both CC BY 4.0).

use gpui::{
    AnyElement, Context, ElementId, FontWeight, PathBuilder, canvas, div, img, point, prelude::*,
    px, rgb, rgba,
};
use opensoni_core::DeviceState;
use opensoni_proto::profile::ChargingStatus;

use crate::bluetooth::Command;
use crate::panel::Panel;
use crate::theme::{self, BORDER, FAINT, INK, MUTED, SURFACE, TEXT};

/// Which render to show. The app's colours stay dark either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Finish {
    #[default]
    Black,
    White,
}

impl Finish {
    pub const ALL: [Self; 2] = [Self::Black, Self::White];

    pub fn label(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::White => "White",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::White => "white",
        }
    }

    /// The saved choice, black when there is none.
    pub fn saved() -> Self {
        crate::prefs::config_file("headphones-colour")
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| Self::ALL.into_iter().find(|f| f.word() == text.trim()))
            .unwrap_or_default()
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = crate::prefs::config_file("headphones-colour")
            .ok_or_else(|| std::io::Error::other("no configuration directory"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, format!("{}\n", self.word()))
    }
}

/// A rendered model: its pictures and where its parts are.
pub struct Picture {
    /// Model names the headphones report for this render.
    model: &'static str,
    black: &'static str,
    white: &'static str,
    /// Width over height of the renders.
    aspect: f32,
    hotspots: &'static str,
}

pub const PICTURES: [Picture; 2] = [
    Picture {
        model: "WH-1000XM5",
        black: "headphones/wh-1000xm5-black.png",
        white: "headphones/wh-1000xm5-white.png",
        aspect: 921.0 / 1166.0,
        hotspots: include_str!("../assets/headphones/wh-1000xm5.hotspots"),
    },
    Picture {
        model: "WH-1000XM4",
        black: "headphones/wh-1000xm4-black.png",
        white: "headphones/wh-1000xm4-white.png",
        aspect: 935.0 / 1165.0,
        hotspots: include_str!("../assets/headphones/wh-1000xm4.hotspots"),
    },
];

/// The renders' bytes, served by [`crate::assets::Assets`].
pub const FILES: [(&str, &[u8]); 4] = [
    (
        "headphones/wh-1000xm5-black.png",
        include_bytes!("../assets/headphones/wh-1000xm5-black.png"),
    ),
    (
        "headphones/wh-1000xm5-white.png",
        include_bytes!("../assets/headphones/wh-1000xm5-white.png"),
    ),
    (
        "headphones/wh-1000xm4-black.png",
        include_bytes!("../assets/headphones/wh-1000xm4-black.png"),
    ),
    (
        "headphones/wh-1000xm4-white.png",
        include_bytes!("../assets/headphones/wh-1000xm4-white.png"),
    ),
];

impl Picture {
    pub fn for_model(model: &str) -> Option<&'static Self> {
        PICTURES.iter().find(|picture| picture.model == model)
    }

    pub fn path(&self, finish: Finish) -> &'static str {
        match finish {
            Finish::Black => self.black,
            Finish::White => self.white,
        }
    }

    /// Where a part is, from 0 to 1 across and down the picture.
    pub fn hotspot(&self, name: &str) -> Option<(f32, f32)> {
        self.hotspots
            .lines()
            .filter(|line| !line.starts_with('#'))
            .find_map(|line| {
                let mut fields = line.split_whitespace();
                (fields.next()? == name)
                    .then(|| Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?)))
                    .flatten()
            })
    }
}

/// Picture height in the callout layout.
const HEIGHT: f32 = 340.0;
const CARD_WIDTH: f32 = 220.0;
const CARD_HEIGHT: f32 = 60.0;
const CARD_GAP: f32 = 12.0;
/// Room between the cards and the picture for the leader lines.
const LINES: f32 = 64.0;
const LINE: u32 = 0x8a867d99;

/// One setting the picture points at.
struct Callout {
    id: &'static str,
    spot: &'static str,
    title: &'static str,
    value: String,
    /// The switch state and the change a click makes.
    toggle: Option<(bool, Command)>,
}

fn callouts(state: &DeviceState) -> Vec<Callout> {
    let mut callouts = Vec::new();
    let on_off = |on: bool| if on { "On" } else { "Off" }.to_owned();
    if let Some(stc) = state.speak_to_chat() {
        callouts.push(Callout {
            id: "speak-to-chat",
            spot: "microphone",
            title: "Speak-to-Chat",
            value: on_off(stc.enabled),
            toggle: Some((stc.enabled, Command::SpeakToChat(!stc.enabled))),
        });
    }
    if let Some(touch) = state.general_setting("TOUCH_PANEL_SETTING") {
        callouts.push(Callout {
            id: "touch-panel",
            spot: "touch_panel",
            title: "Touch panel",
            value: on_off(touch.enabled),
            toggle: Some((touch.enabled, Command::General(touch.slot, !touch.enabled))),
        });
    }
    if let Some(enabled) = state.auto_pause() {
        callouts.push(Callout {
            id: "auto-pause",
            spot: "wear_sensor",
            title: "Pause when taken off",
            value: on_off(enabled),
            toggle: Some((enabled, Command::AutoPause(!enabled))),
        });
    }
    if let Some(battery) = state.batteries.headset {
        let charging = match battery.charging {
            ChargingStatus::Charging => " · charging",
            ChargingStatus::Charged => " · charged",
            ChargingStatus::NotCharging | ChargingStatus::Unknown => "",
        };
        callouts.push(Callout {
            id: "battery",
            spot: "battery",
            title: "Battery",
            value: battery
                .percent
                .map_or("Unknown".into(), |percent| format!("{percent}%{charging}")),
            toggle: None,
        });
    }
    callouts
}

/// A short straight stub out of each card before its line turns to the target.
const STUB: f32 = 18.0;

type Point = (f32, f32);

/// Card centre heights, top to bottom.
fn slots(count: usize) -> Vec<f32> {
    let stack = count as f32 * CARD_HEIGHT + count.saturating_sub(1) as f32 * CARD_GAP;
    let top = ((HEIGHT - stack) / 2.0).max(0.0);
    (0..count)
        .map(|index| top + index as f32 * (CARD_HEIGHT + CARD_GAP) + CARD_HEIGHT / 2.0)
        .collect()
}

/// The leader line from a card at height `slot` to `target`.
fn leader(slot: f32, target: Point) -> [Point; 3] {
    [(CARD_WIDTH, slot), (CARD_WIDTH + STUB, slot), target]
}

/// Whether segments `a`–`b` and `c`–`d` cross.
fn crosses(a: Point, b: Point, c: Point, d: Point) -> bool {
    let side = |p: Point, q: Point, r: Point| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    let (d1, d2) = (side(c, d, a), side(c, d, b));
    let (d3, d4) = (side(a, b, c), side(a, b, d));
    d1 * d2 < 0.0 && d3 * d4 < 0.0
}

fn crossings(lines: &[[Point; 3]]) -> usize {
    let mut count = 0;
    for (index, first) in lines.iter().enumerate() {
        for second in &lines[index + 1..] {
            for a in first.windows(2) {
                for b in second.windows(2) {
                    count += usize::from(crosses(a[0], a[1], b[0], b[1]));
                }
            }
        }
    }
    count
}

/// Which target each card slot points at: the order with the fewest crossing
/// lines, then the shortest. Returns target indices, top card first.
fn assign(targets: &[Point]) -> Vec<usize> {
    let slots = slots(targets.len());
    let mut order: Vec<usize> = (0..targets.len()).collect();
    let mut best = (usize::MAX, f32::MAX, order.clone());
    permute(&mut order, 0, &mut |order| {
        let lines: Vec<_> = order
            .iter()
            .zip(&slots)
            .map(|(&target, &slot)| leader(slot, targets[target]))
            .collect();
        let length: f32 = lines
            .iter()
            .map(|line| {
                line.windows(2)
                    .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
                    .sum::<f32>()
            })
            .sum();
        let score = (crossings(&lines), length);
        if score.0 < best.0 || (score.0 == best.0 && score.1 < best.1) {
            best = (score.0, score.1, order.to_vec());
        }
    });
    best.2
}

fn permute(items: &mut [usize], start: usize, visit: &mut impl FnMut(&[usize])) {
    if start == items.len() {
        visit(items);
        return;
    }
    for index in start..items.len() {
        items.swap(start, index);
        permute(items, start + 1, visit);
        items.swap(start, index);
    }
}

impl Panel {
    /// The picture of the connected headphones, with callouts when there is room.
    /// `width` is the space the page has.
    pub(crate) fn picture(&self, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.snapshot.as_ref()?;
        let picture = Picture::for_model(state.model.as_deref()?)?;
        let picture_width = HEIGHT * picture.aspect;
        let path = picture.path(self.finish);
        let layout_width = CARD_WIDTH + LINES + picture_width;
        if width < layout_width {
            // Too narrow for callouts: just the picture.
            return Some(
                div()
                    .flex()
                    .justify_center()
                    .child(img(path).w(px(picture_width * 0.8)).h(px(HEIGHT * 0.8)))
                    .into_any_element(),
            );
        }

        let picture_left = (width.min(640.0) - picture_width).max(CARD_WIDTH + LINES);
        let callouts: Vec<(Callout, Point)> = callouts(state)
            .into_iter()
            .filter_map(|callout| {
                let (x, y) = picture.hotspot(callout.spot)?;
                Some((callout, (picture_left + x * picture_width, y * HEIGHT)))
            })
            .collect();
        let targets: Vec<Point> = callouts.iter().map(|(_, target)| *target).collect();
        let order = assign(&targets);
        let lines: Vec<[Point; 3]> = order
            .iter()
            .zip(slots(targets.len()))
            .map(|(&target, slot)| leader(slot, targets[target]))
            .collect();

        let mut area = div()
            .relative()
            .w(px(picture_left + picture_width))
            .h(px(HEIGHT))
            .flex_shrink_0()
            .child(
                img(path)
                    .absolute()
                    .left(px(picture_left))
                    .top(px(0.0))
                    .w(px(picture_width))
                    .h(px(HEIGHT)),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        let at = |(x, y): Point| bounds.origin + point(px(x), px(y));
                        for line in &lines {
                            let mut path = PathBuilder::stroke(px(1.0));
                            path.move_to(at(line[0]));
                            for &corner in &line[1..] {
                                path.line_to(at(corner));
                            }
                            if let Ok(path) = path.build() {
                                window.paint_path(path, rgba(LINE));
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        for &(x, y) in &targets {
            area = area.child(
                div()
                    .absolute()
                    .left(px(x - 6.0))
                    .top(px(y - 6.0))
                    .size(px(12.0))
                    .rounded_full()
                    .bg(rgb(INK))
                    .border_2()
                    .border_color(rgb(TEXT)),
            );
        }
        let mut callouts: Vec<Option<Callout>> = callouts
            .into_iter()
            .map(|(callout, _)| Some(callout))
            .collect();
        for (&target, slot) in order.iter().zip(slots(targets.len())) {
            if let Some(callout) = callouts[target].take() {
                area = area.child(card(callout, slot - CARD_HEIGHT / 2.0, cx));
            }
        }
        Some(area.into_any_element())
    }
}

fn card(callout: Callout, top: f32, cx: &mut Context<Panel>) -> AnyElement {
    let id = ElementId::from((ElementId::from("callout"), callout.id));
    let toggle = callout.toggle.clone();
    div()
        .id(id.clone())
        .absolute()
        .left(px(0.0))
        .top(px(top))
        .w(px(CARD_WIDTH))
        .h(px(CARD_HEIGHT))
        .px_4()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .rounded(px(14.0))
        .bg(rgb(SURFACE))
        .border_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED))
                        .child(callout.title),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(callout.value),
                ),
        )
        .when_some(toggle, |card, (on, command)| {
            card.cursor_pointer()
                .hover(|style| style.border_color(rgb(FAINT)))
                .child(theme::switch(ElementId::from((id, "switch")), on, true))
                .on_click(cx.listener(move |panel, _, _, cx| panel.send(command.clone(), cx)))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_callout_has_a_hotspot_inside_the_picture() {
        for model in ["WH-1000XM5", "WH-1000XM4"] {
            let picture = Picture::for_model(model).unwrap_or_else(|| panic!("{model}"));
            for spot in ["touch_panel", "microphone", "wear_sensor", "battery"] {
                let (x, y) = picture
                    .hotspot(spot)
                    .unwrap_or_else(|| panic!("{model} {spot}"));
                assert!(
                    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y),
                    "{model} {spot}"
                );
            }
            assert_eq!(picture.hotspot("missing"), None);
        }
        assert!(Picture::for_model("WH-1000XM3").is_none());
    }

    #[test]
    fn serves_both_finishes_as_png() {
        for (_, bytes) in FILES {
            assert!(bytes.starts_with(b"\x89PNG"));
        }
        for picture in &PICTURES {
            for finish in Finish::ALL {
                assert!(
                    FILES.iter().any(|(path, _)| *path == picture.path(finish)),
                    "{} {finish:?}",
                    picture.model
                );
            }
        }
    }

    #[test]
    fn picks_a_card_order_without_crossing_lines() {
        // Two targets at almost the same height, the further one first: sorting by
        // height alone would cross these lines.
        let targets = [
            (520.0, 250.0),
            (450.0, 245.0),
            (480.0, 320.0),
            (600.0, 200.0),
        ];
        let order = assign(&targets);
        let lines: Vec<_> = order
            .iter()
            .zip(slots(targets.len()))
            .map(|(&target, slot)| leader(slot, targets[target]))
            .collect();
        assert_eq!(crossings(&lines), 0);
        let mut seen = order.clone();
        seen.sort_unstable();
        assert_eq!(seen, [0, 1, 2, 3]);
    }

    #[test]
    fn detects_crossing_segments() {
        assert!(crosses((0.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0)));
        assert!(!crosses((0.0, 0.0), (10.0, 0.0), (0.0, 5.0), (10.0, 5.0)));
    }
}
