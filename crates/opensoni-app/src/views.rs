//! The four layouts from the design, and the pieces they share.
//!
//! [`crate::layout::Layout`] picks one from the window size. Every control
//! appears at most once per layout, because sliders remember their track's
//! position from the last frame.

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, SharedString, Window, div, prelude::*, px,
    rgb, rgba, size,
};
use opensoni_proto::command::NoiseMode;

use crate::assets::Icon;
use crate::layout::{COMPACT_SIZE, FULL_SIZE, Section};
use crate::panel::Panel;
use crate::theme::{self, BORDER, DIVIDER, FAINT, HIGHLIGHT, MUTED, SIDEBAR, SURFACE, TEXT};

const EQ_HEIGHT_PAGE: f32 = 200.0;
const EQ_HEIGHT_TILE: f32 = 150.0;

impl Panel {
    // Shared pieces

    pub(crate) fn display_name(&self) -> SharedString {
        self.snapshot
            .as_ref()
            .and_then(|state| state.model.clone())
            .or_else(|| self.device.as_ref().map(|device| device.name.clone()))
            .unwrap_or_else(|| "No headphones".into())
            .into()
    }

    fn status_label(&self) -> &'static str {
        match (&self.device, &self.snapshot) {
            (Some(_), Some(_)) => "Connected",
            (Some(_), None) => "Connecting",
            _ => "Searching",
        }
    }

    fn battery(&self) -> Option<u8> {
        self.snapshot.as_ref()?.battery_percent
    }

    fn codec(&self) -> Option<String> {
        crate::sound::codec_name(self.snapshot.as_ref()?, &self.sound)
    }

    /// "LDAC · 2 devices", from what is known.
    fn connection_line(&self) -> Option<String> {
        let devices = self
            .snapshot
            .as_ref()
            .and_then(|state| state.paired_devices())
            .and_then(|(_, connected)| match connected {
                0 => None,
                1 => Some("1 device".to_owned()),
                n => Some(format!("{n} devices")),
            });
        let parts: Vec<String> = self.codec().into_iter().chain(devices).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    fn select_noise_mode(&mut self, choice: NoiseChoice, cx: &mut Context<Self>) {
        let mode = match choice {
            NoiseChoice::Cancel => Some(NoiseMode::NoiseCancelling),
            NoiseChoice::Ambient => self.ambient(),
            NoiseChoice::Off => Some(NoiseMode::Off),
        };
        if let Some(mode) = mode {
            self.set_mode(mode, cx);
        }
    }

    fn toggle_voice_focus(&mut self, cx: &mut Context<Self>) {
        if let Some(NoiseMode::Ambient { level, voice_focus }) = self.noise().map(|s| s.mode) {
            self.set_mode(
                NoiseMode::Ambient {
                    level,
                    voice_focus: !voice_focus,
                },
                cx,
            );
        }
    }

    pub(crate) fn resize_to(
        &mut self,
        (width, height): (f32, f32),
        section: Option<Section>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(section) = section {
            self.section = section;
        }
        window.resize(size(px(width), px(height)));
        cx.notify();
    }

    /// Cancelling / Ambient / Off. `vertical` stacks them, for the dashboard tile.
    fn noise_selector(&self, short: bool, vertical: bool, cx: &mut Context<Self>) -> Div {
        let mode = self.noise().map(|status| status.mode);
        let enabled = mode.is_some();
        let options = [
            (
                NoiseChoice::Cancel,
                if short {
                    "Cancelling"
                } else {
                    "Noise cancelling"
                },
                mode == Some(NoiseMode::NoiseCancelling),
            ),
            (
                NoiseChoice::Ambient,
                if short { "Ambient" } else { "Ambient sound" },
                matches!(mode, Some(NoiseMode::Ambient { .. })),
            ),
            (NoiseChoice::Off, "Off", mode == Some(NoiseMode::Off)),
        ];
        let mut group = if vertical {
            div().flex().flex_col().gap(px(6.0))
        } else {
            theme::segmented()
        };
        for (index, (choice, label, selected)) in options.into_iter().enumerate() {
            let segment = theme::segment(("noise-mode", index), label, selected, enabled).on_click(
                cx.listener(move |panel, _, _, cx| {
                    if !selected {
                        panel.select_noise_mode(choice, cx);
                    }
                }),
            );
            group = group.child(if vertical {
                segment
                    .flex_none()
                    .when(!selected, |d| d.border_1().border_color(rgb(BORDER)))
            } else {
                segment
            });
        }
        group.when(!enabled, |d| d.opacity(0.5))
    }

    fn voice_focus_row(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = self.noise()?;
        let ambient = matches!(status.mode, NoiseMode::Ambient { .. });
        Some(
            theme::row(
                "Focus on voices",
                Some("Let speech through in Ambient sound".into()),
                theme::switch("voice-focus-switch", status.voice_focus, ambient),
            )
            .id("voice-focus")
            .when(ambient, |d| d.cursor_pointer())
            .on_click(cx.listener(|panel, _, _, cx| panel.toggle_voice_focus(cx)))
            .into_any_element(),
        )
    }

    /// The level label and slider; `ring` is the background they sit on.
    fn ambient_control(&self, title: &'static str, ring: u32, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_sm().child(title))
                    .child(theme::value(crate::ambient::level_text(self))),
            )
            .child(crate::ambient::slider(self, ring, cx))
    }

    /// Battery outline with a fill, as in the compact header.
    fn battery_glyph(&self) -> Div {
        let fraction = self.battery().map_or(0.0, |level| f32::from(level) / 100.0);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(26.0))
                    .h(px(13.0))
                    .p(px(1.5))
                    .border(px(1.5))
                    .border_color(rgb(MUTED))
                    .rounded(px(4.0))
                    .child(
                        div()
                            .w(gpui::relative(fraction))
                            .h_full()
                            .rounded(px(1.5))
                            .bg(rgb(TEXT)),
                    ),
            )
            .child(
                div().text_sm().child(
                    self.battery()
                        .map_or("–".to_owned(), |level| format!("{level}%")),
                ),
            )
    }

    /// The status message and the headphones' question, when there is one.
    fn notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notices = Vec::new();
        if let Some(message) = self.message.clone() {
            notices.push(theme::hint(message).into_any_element());
        }
        // Otherwise it looks as if the headphones changed their settings themselves.
        // The Automation page says so next to the profile.
        #[cfg(target_os = "linux")]
        if (self.page_width == 0.0 || self.section != Section::Automation)
            && let Some(profile) = self.active_profile()
        {
            notices.push(theme::hint(profile).into_any_element());
        }
        if let Some(alert) = self.snapshot.as_ref().and_then(|state| state.alert) {
            notices.push(crate::sound::alert_banner(alert, cx).into_any_element());
        }
        notices
    }

    fn this_computer_row(&self) -> Option<AnyElement> {
        self.device.as_ref()?;
        let detail = match self.codec() {
            Some(codec) => format!("Connected over Bluetooth · {codec}"),
            None => "Connected over Bluetooth".to_owned(),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(theme::icon(Icon::Laptop, 20.0, rgb(TEXT)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().font_weight(FontWeight::MEDIUM).child("This computer"))
                        .child(div().text_sm().text_color(rgb(MUTED)).child(detail)),
                )
                .into_any_element(),
        )
    }

    fn device_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = self.this_computer_row().into_iter().collect();
        if let Some(state) = self.snapshot.clone() {
            rows.extend(crate::behaviour::device_rows(&state, cx));
        }
        rows
    }

    fn headphone_rows(&self) -> Vec<AnyElement> {
        let Some(state) = self.snapshot.as_ref() else {
            return Vec::new();
        };
        let mut rows = vec![theme::row("Model", None, theme::value(self.display_name()))];
        for (label, cell) in [
            ("Battery", state.batteries.headset),
            ("Left", state.batteries.left),
            ("Right", state.batteries.right),
            ("Case", state.batteries.case),
        ] {
            if let Some(cell) = cell {
                rows.push(theme::row(label, None, theme::value(battery_text(cell))));
            }
        }
        if let Some(firmware) = state.firmware.clone() {
            rows.push(theme::row("Firmware", None, theme::value(firmware)));
        }
        if let Some(protocol) = state.protocol {
            rows.push(theme::row(
                "MDR protocol",
                None,
                theme::value(format!("{:08X}", protocol.revision)),
            ));
        }
        rows.into_iter()
            .map(IntoElement::into_any_element)
            .collect()
    }

    /// What OpenSoni does by itself, one group of rows per feature.
    fn automation_page(&self, cx: &mut Context<Self>) -> Vec<Vec<AnyElement>> {
        #[cfg(target_os = "linux")]
        {
            self.automation_groups(cx)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = cx;
            vec![vec![
                theme::hint("Automation requires Linux.").into_any_element(),
            ]]
        }
    }

    fn page_header(&self, section: Section, eyebrow: bool, title_size: f32) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(eyebrow, |d| {
                d.child(
                    theme::mono(div())
                        .text_size(px(12.0))
                        .text_color(rgb(FAINT))
                        .child(section.eyebrow().to_uppercase()),
                )
            })
            .child(
                div()
                    .text_size(px(title_size))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section.title()),
            )
            .child(div().text_color(rgb(MUTED)).child(section.description()))
    }

    /// A section's content as stacked cards, for the sidebar and split layouts.
    fn section_page(&self, section: Section, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = Vec::new();
        let state = self.snapshot.clone();
        match section {
            Section::Noise => {
                if self.noise().is_none() {
                    page.extend(unavailable(state.is_some(), "Noise settings"));
                    return page;
                }
                page.push(
                    self.noise_selector(false, false, cx)
                        .max_w(px(560.0))
                        .into_any_element(),
                );
                page.push(
                    theme::card()
                        .p_6()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(self.ambient_control("Ambient sound level", SURFACE, cx))
                        .child(theme::hint("Used when you switch to Ambient sound."))
                        .into_any_element(),
                );
                page.extend(
                    theme::row_card(self.voice_focus_row(cx).into_iter().collect())
                        .map(IntoElement::into_any_element),
                );
            }
            Section::Sound => {
                let Some(state) = state.filter(crate::sound::has_sound) else {
                    page.extend(unavailable(self.snapshot.is_some(), "Sound settings"));
                    return page;
                };
                if let Some(eq) = state.equalizer() {
                    page.push(
                        theme::card()
                            .p_6()
                            .flex()
                            .flex_col()
                            .gap_5()
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Equaliser"),
                            )
                            .child(crate::sound::eq_presets(&eq, cx))
                            .child(crate::sound::eq_sliders(
                                &eq,
                                &self.sound,
                                EQ_HEIGHT_PAGE,
                                SURFACE,
                                cx,
                            ))
                            .when_some(crate::sound::eq_hint(&eq), |d, hint| {
                                d.child(theme::hint(hint))
                            })
                            .into_any_element(),
                    );
                }
                page.extend(
                    theme::row_card(crate::sound::sound_rows(&state, &self.sound, cx))
                        .map(IntoElement::into_any_element),
                );
            }
            Section::Behaviour => {
                let Some(state) = state.filter(crate::behaviour::has_behaviour) else {
                    page.extend(unavailable(self.snapshot.is_some(), "Behaviour settings"));
                    return page;
                };
                page.extend(self.picture(self.page_width, cx));
                for rows in [
                    crate::behaviour::speak_to_chat_rows(&state, cx),
                    crate::behaviour::behaviour_rows(&state, cx),
                ] {
                    page.extend(theme::row_card(rows).map(IntoElement::into_any_element));
                }
            }
            Section::Devices => {
                let rows = self.device_rows(cx);
                page.extend(theme::row_card(rows).map(IntoElement::into_any_element));
            }
            Section::Automation => {
                for rows in self.automation_page(cx) {
                    page.extend(theme::row_card(rows).map(IntoElement::into_any_element));
                }
            }
            Section::About => {
                for rows in [self.headphone_rows(), self.app_rows(cx)] {
                    page.extend(theme::row_card(rows).map(IntoElement::into_any_element));
                }
            }
            Section::Credits => {
                page.extend(
                    theme::row_card(crate::credits::rows()).map(IntoElement::into_any_element),
                );
                page.push(
                    theme::outline_button("credits-back", None, "Back to About")
                        .on_click(cx.listener(|panel, _, _, cx| {
                            panel.section = Section::About;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
        page
    }

    // Compact

    /// The tray-sized column. `standalone` adds "Open full window" and makes the
    /// equaliser row open the full window; inside the split layout it switches tabs.
    pub(crate) fn compact(&self, standalone: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let mut column = div()
            .id("compact")
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(17.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(self.display_name()),
                            )
                            .child(status_line(
                                self.snapshot.is_some(),
                                self.status_label().to_owned(),
                            )),
                    )
                    .when(self.battery().is_some(), |d| d.child(self.battery_glyph())),
            )
            .children(self.notices(cx));

        if self.noise().is_some() {
            column = column
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(theme::eyebrow("Noise control"))
                        .child(self.noise_selector(true, false, cx).text_sm()),
                )
                .child(self.ambient_control("Ambient level", SIDEBAR, cx));
        }

        if let Some(state) = self.snapshot.clone() {
            let mut rows = Vec::new();
            if let Some(eq) = state.equalizer() {
                rows.push(
                    div()
                        .id("compact-eq")
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child(div().text_sm().child("Equaliser"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child(opensoni_proto::sound::preset_name(eq.preset))
                                .child(theme::icon(Icon::Chevron, 14.0, rgb(MUTED))),
                        )
                        .on_click(cx.listener(move |panel, _, window, cx| {
                            if standalone {
                                panel.resize_to(FULL_SIZE, Some(Section::Sound), window, cx);
                            } else {
                                panel.section = Section::Sound;
                                cx.notify();
                            }
                        }))
                        .into_any_element(),
                );
            }
            if let Some(stc) = state.speak_to_chat() {
                let enabled = stc.enabled;
                rows.push(
                    div()
                        .id("compact-stc")
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .child(div().text_sm().child("Speak-to-Chat"))
                        .child(theme::switch("compact-stc-switch", enabled, true))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            panel.send(crate::bluetooth::Command::SpeakToChat(!enabled), cx)
                        }))
                        .into_any_element(),
                );
            }
            if let Some(codec) = self.codec() {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_sm().child("Codec"))
                        .child(theme::value(codec))
                        .into_any_element(),
                );
            }
            if !rows.is_empty() {
                let mut list = theme::card().flex().flex_col();
                for (index, row) in rows.into_iter().enumerate() {
                    list = list.child(
                        div()
                            .h(px(52.0))
                            .px_4()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .when(index > 0, |d| d.border_t_1().border_color(rgb(DIVIDER)))
                            .child(row),
                    );
                }
                column = column.child(list);
            }
        }

        column = column.child(div().flex_1());
        if standalone {
            column = column.child(
                div()
                    .id("open-full")
                    .h(px(44.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .rounded_full()
                    .bg(rgb(theme::TRACK))
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme::BORDER)))
                    .child(theme::icon(Icon::Window, 16.0, rgb(TEXT)))
                    .child("Open full window")
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.resize_to(FULL_SIZE, None, window, cx)
                    })),
            );
        }
        column
    }

    // Split

    pub(crate) fn split(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.section.in_split();
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .border_b_1()
            .border_color(rgb(BORDER));
        for (index, section) in Section::ALL
            .into_iter()
            .filter(|section| *section != Section::Noise)
            .enumerate()
        {
            let selected = section == current.nav();
            tabs = tabs.child(
                div()
                    .id(("split-tab", index))
                    .h(px(44.0))
                    .px(px(14.0))
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if selected {
                        rgb(TEXT).into()
                    } else {
                        gpui::transparent_black()
                    })
                    .cursor_pointer()
                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!selected, |d| d.text_color(rgb(MUTED)))
                    .child(section.title())
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.section = section;
                        cx.notify();
                    })),
            );
        }
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .w(px(COMPACT_SIZE.0))
                    .h_full()
                    .flex_shrink_0()
                    .bg(rgb(SIDEBAR))
                    .border_r_1()
                    .border_color(rgb(BORDER))
                    .child(self.compact(false, cx)),
            )
            .child(
                div()
                    .id("split-detail")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(px(36.0))
                    .py(px(28.0))
                    .flex()
                    .flex_col()
                    .gap_6()
                    .child(tabs)
                    .child(self.page_header(current, false, 24.0))
                    .children(self.section_page(current, cx)),
            )
    }

    // Sidebar

    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = div().flex().flex_col().gap(px(2.0));
        for (index, section) in Section::ALL.into_iter().enumerate() {
            let selected = section == self.section.nav();
            nav = nav.child(
                div()
                    .id(("nav", index))
                    .h(px(44.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_full()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(rgba(HIGHLIGHT)).font_weight(FontWeight::MEDIUM)
                    })
                    .when(!selected, |d| {
                        d.text_color(rgb(MUTED))
                            .hover(|s| s.bg(rgba(HIGHLIGHT)).text_color(rgb(TEXT)))
                    })
                    .child(theme::icon(
                        section.icon(),
                        18.0,
                        rgb(if selected { TEXT } else { MUTED }),
                    ))
                    .child(section.title())
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.section = section;
                        cx.notify();
                    })),
            );
        }

        let aside = div()
            .w(px(280.0))
            .h_full()
            .flex_shrink_0()
            .px_4()
            .py_5()
            .flex()
            .flex_col()
            .gap_5()
            .bg(rgb(SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px_2()
                    .py_1()
                    .child(theme::icon(Icon::Headphones, 22.0, rgb(TEXT)))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("OpenSoni"),
                    ),
            )
            .child(self.device_card())
            .child(nav)
            .child(div().flex_1())
            .child(
                theme::outline_button("compact-view", Some(Icon::Phone), "Compact view").on_click(
                    cx.listener(|panel, _, window, cx| {
                        panel.resize_to(COMPACT_SIZE, None, window, cx)
                    }),
                ),
            );

        let content = div()
            .max_w(px(720.0))
            .flex()
            .flex_col()
            .gap(px(20.0))
            .children(self.notices(cx))
            .children(self.section_page(self.section, cx));

        div().size_full().flex().child(aside).child(
            div()
                .id("sidebar-main")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .px_12()
                .py_10()
                .flex()
                .flex_col()
                .gap(px(28.0))
                .child(self.page_header(self.section, true, 30.0))
                .child(content),
        )
    }

    /// Name, live state, battery bar and connection line, for the sidebar.
    fn device_card(&self) -> impl IntoElement {
        let live = self.snapshot.is_some();
        let fraction = self.battery().map_or(0.0, |level| f32::from(level) / 100.0);
        theme::card()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.display_name()),
                    )
                    .child(status_line(
                        live,
                        if live { "Live" } else { self.status_label() }.to_owned(),
                    )),
            )
            .when_some(self.battery(), |d, level| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(theme::TRACK))
                                .overflow_hidden()
                                .child(div().w(gpui::relative(fraction)).h_full().bg(rgb(TEXT))),
                        )
                        .child(div().text_sm().child(format!("{level}%"))),
                )
            })
            .when_some(self.connection_line(), |d, line| {
                d.child(theme::eyebrow(line))
            })
    }

    // Dashboard

    pub(crate) fn dashboard(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = match self.codec() {
            Some(codec) if self.snapshot.is_some() => format!("{} · {codec}", self.status_label()),
            _ => self.status_label().to_owned(),
        };
        let header = div()
            .flex()
            .items_end()
            .justify_between()
            .gap_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(status_line(self.snapshot.is_some(), status))
                    .child(
                        div()
                            .text_size(px(30.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.display_name()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_5()
                    .when_some(self.battery(), |d, level| {
                        d.child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(44.0))
                                        .font_weight(FontWeight::EXTRA_BOLD)
                                        .child(format!("{level}%")),
                                )
                                .child(theme::eyebrow("Battery")),
                        )
                    })
                    .child(
                        theme::icon_button("dashboard-compact", Icon::Phone).on_click(cx.listener(
                            |panel, _, window, cx| panel.resize_to(COMPACT_SIZE, None, window, cx),
                        )),
                    )
                    .child(
                        theme::icon_button("dashboard-sidebar", Icon::Window).on_click(
                            cx.listener(|panel, _, window, cx| {
                                panel.resize_to(FULL_SIZE, None, window, cx)
                            }),
                        ),
                    ),
            );

        let mut grid = div().grid().grid_cols(3).gap_4();
        if self.noise().is_some() {
            grid = grid.child(
                tile("Noise control")
                    .child(self.noise_selector(false, true, cx))
                    .child(self.ambient_control("Ambient level", SURFACE, cx))
                    .children(self.voice_focus_row(cx)),
            );
        }
        if let Some(state) = self.snapshot.clone() {
            if let Some(eq) = state.equalizer() {
                grid = grid.child(
                    tile("Equaliser")
                        .col_span(2)
                        .child(crate::sound::eq_presets(&eq, cx))
                        .child(crate::sound::eq_sliders(
                            &eq,
                            &self.sound,
                            EQ_HEIGHT_TILE,
                            SURFACE,
                            cx,
                        ))
                        .when_some(crate::sound::eq_hint(&eq), |d, hint| {
                            d.child(theme::hint(hint))
                        }),
                );
            }
            let groups = [
                (
                    "Speak-to-Chat",
                    crate::behaviour::speak_to_chat_rows(&state, cx),
                ),
                ("Behaviour", crate::behaviour::behaviour_rows(&state, cx)),
                ("Connection", {
                    let mut rows = self.device_rows(cx);
                    rows.extend(crate::sound::sound_rows(&state, &self.sound, cx));
                    rows
                }),
            ];
            for (title, rows) in groups {
                if !rows.is_empty() {
                    grid = grid.child(tile(title).child(theme::rows(rows, false)));
                }
            }
        }
        let automation = div().grid().grid_cols(2).gap_x_8().gap_y_4().children(
            self.automation_page(cx)
                .into_iter()
                .filter(|rows| !rows.is_empty())
                .map(|rows| theme::rows(rows, false)),
        );
        grid = grid.child(tile("Automation").col_span(3).child(automation));
        grid = grid.child(
            tile("About").col_span(3).child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap_x_8()
                    .child(theme::rows(self.headphone_rows(), false))
                    .child(theme::rows(self.app_rows(cx), false)),
            ),
        );

        div()
            .id("dashboard")
            .size_full()
            .overflow_y_scroll()
            .px_10()
            .py_8()
            .flex()
            .flex_col()
            .gap_6()
            .child(header)
            .children(self.notices(cx))
            .child(grid)
    }
}

#[derive(Clone, Copy)]
enum NoiseChoice {
    Cancel,
    Ambient,
    Off,
}

/// A dot and an uppercase status, like "● CONNECTED".
fn status_line(live: bool, text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(theme::live_dot(live))
        .child(theme::eyebrow(text).text_color(rgb(if live { MUTED } else { FAINT })))
}

/// A dashboard tile: a card with an uppercase heading.
fn tile(title: &'static str) -> Div {
    theme::card()
        .p_5()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(theme::eyebrow(title))
}

/// Shown in place of a section the connected headphones don't offer. Without
/// headphones the status message above already explains, so nothing is shown.
fn unavailable(connected: bool, what: &'static str) -> Option<AnyElement> {
    connected.then(|| {
        theme::card()
            .p_6()
            .child(theme::hint(format!(
                "{what} aren't available on these headphones."
            )))
            .into_any_element()
    })
}

fn battery_text(cell: opensoni_proto::profile::Battery) -> String {
    use opensoni_proto::profile::ChargingStatus;
    let level = cell.percent.map_or("–".into(), |level| format!("{level}%"));
    match cell.charging {
        ChargingStatus::Charging => format!("{level}, charging"),
        ChargingStatus::Charged => format!("{level}, charged"),
        _ => level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensoni_proto::profile::{Battery, ChargingStatus};

    #[test]
    fn describes_battery_cells() {
        let cell = |percent, charging| Battery {
            percent,
            charging,
            threshold: None,
        };
        assert_eq!(
            battery_text(cell(Some(72), ChargingStatus::NotCharging)),
            "72%"
        );
        assert_eq!(
            battery_text(cell(Some(40), ChargingStatus::Charging)),
            "40%, charging"
        );
        assert_eq!(battery_text(cell(None, ChargingStatus::NotCharging)), "–");
    }
}
