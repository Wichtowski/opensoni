//! The window's state and its link to the device thread. What it looks like
//! lives in [`crate::views`], picked by [`crate::layout::Layout`].

#[cfg(target_os = "linux")]
use std::time::Duration;

use gpui::{AnyElement, Context, ElementId, Task, Window, div, prelude::*, px, rgb};
use opensoni_core::DeviceState;
use opensoni_proto::ProtocolVersion;
use opensoni_proto::command::{AMBIENT_LEVEL_MAX, AMBIENT_LEVEL_MIN, NoiseMode, NoiseStatus, v2};
use opensoni_transport::DeviceInfo;
use tokio::sync::mpsc;

use crate::bluetooth::{self, Command, Event, Request};
use crate::layout::{Layout, Section};
use crate::theme;
#[cfg(target_os = "linux")]
use crate::{
    autostart, shortcuts,
    tray::{self, NoiseChoice, Registration},
};

pub struct Panel {
    pub(crate) device: Option<DeviceInfo>,
    pub(crate) snapshot: Option<DeviceState>,
    pub(crate) message: Option<String>,
    /// The page shown by the sidebar and split layouts.
    pub(crate) section: Section,
    pub(crate) pending: bool,
    pub(crate) sound: crate::sound::SoundUi,
    pub(crate) ambient: crate::ambient::AmbientUi,
    /// The latest change asked for while another was being written.
    queued: Option<Command>,
    commands: mpsc::Sender<Request>,
    _updates: Task<()>,
    #[cfg(target_os = "linux")]
    tray: TraySettings,
    #[cfg(target_os = "linux")]
    autostart: AutostartSettings,
    #[cfg(target_os = "linux")]
    shortcut: ShortcutSettings,
    #[cfg(target_os = "linux")]
    low_battery: crate::low_battery::Watcher,
    /// The window title last set, which shows the battery.
    title: String,
    /// Which headphones picture to show.
    pub(crate) finish: crate::picture::Finish,
    /// Width the current layout gives a section page, set while rendering.
    pub(crate) page_width: f32,
    #[cfg(target_os = "linux")]
    pub(crate) automation: crate::automation::AutomationUi,
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct TraySettings {
    registration: Option<Registration>,
    task: Option<Task<()>>,
    starting: bool,
    error: Option<String>,
}

/// How often the app looks for a tray after login before it opens its window.
#[cfg(target_os = "linux")]
const TRAY_RETRIES: u32 = 20;
#[cfg(target_os = "linux")]
const TRAY_RETRY: Duration = Duration::from_secs(1);

#[cfg(target_os = "linux")]
struct AutostartSettings {
    enabled: bool,
    error: Option<String>,
}

#[cfg(target_os = "linux")]
impl AutostartSettings {
    fn saved() -> Self {
        Self {
            enabled: autostart::enabled(),
            error: None,
        }
    }
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct ShortcutSettings {
    commands: Option<mpsc::Sender<()>>,
    task: Option<Task<()>>,
    starting: bool,
    binding: Option<String>,
    error: Option<String>,
}

impl Panel {
    pub fn new(link: bluetooth::Link, cx: &mut Context<Self>) -> Self {
        let bluetooth::Link {
            commands,
            mut events,
        } = link;
        let updates = cx.spawn(async move |panel, cx| {
            while let Some(event) = events.recv().await {
                if panel
                    .update(cx, |panel, cx| {
                        panel.apply_event(event, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        });
        Self {
            device: None,
            snapshot: None,
            message: Some("Looking for Sony headphones…".into()),
            section: Section::default(),
            pending: false,
            sound: Default::default(),
            ambient: Default::default(),
            queued: None,
            commands,
            _updates: updates,
            #[cfg(target_os = "linux")]
            tray: TraySettings::default(),
            #[cfg(target_os = "linux")]
            autostart: AutostartSettings::saved(),
            #[cfg(target_os = "linux")]
            shortcut: ShortcutSettings::default(),
            #[cfg(target_os = "linux")]
            low_battery: crate::low_battery::Watcher::new(crate::low_battery::saved()),
            title: String::new(),
            finish: crate::picture::Finish::saved(),
            page_width: 720.0,
            #[cfg(target_os = "linux")]
            automation: Default::default(),
        }
    }

    pub fn stays_in_tray(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.tray
                .registration
                .as_ref()
                .is_some_and(Registration::is_active)
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// Puts the icon in the tray. When the app started hidden, it waits for a tray
    /// that is still starting, and opens the window if none turns up.
    #[cfg(target_os = "linux")]
    pub fn enable_tray(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.tray.starting = true;
        self.tray.error = None;
        let executor = cx.background_executor().clone();
        let registration = cx.background_spawn(async move {
            let mut retries = if hidden { TRAY_RETRIES } else { 0 };
            let tray = loop {
                match Registration::start() {
                    Ok(tray) => break tray,
                    Err(_) if retries > 0 => {
                        retries -= 1;
                        executor.timer(TRAY_RETRY).await;
                    }
                    Err(error) => return Err(format!("System tray unavailable: {error}")),
                }
            };
            tray::save_preference(true)
                .map_err(|error| format!("Could not save tray preference: {error}"))?;
            Ok::<_, String>(tray)
        });
        self.tray.task = Some(cx.spawn(async move |panel, cx| {
            let result = registration.await;
            let Ok(Some(mut actions)) = panel.update(cx, |panel, cx| {
                panel.tray.starting = false;
                cx.notify();
                match result {
                    Ok((registration, actions)) => {
                        registration.update(tray::Status::from_state(panel.snapshot.as_ref()));
                        panel.tray.registration = Some(registration);
                        Some(actions)
                    }
                    Err(error) => {
                        panel.tray.error = Some(error);
                        None
                    }
                }
            }) else {
                if hidden {
                    cx.update(|cx| {
                        if let Some(panel) = panel.upgrade()
                            && cx.windows().is_empty()
                        {
                            crate::show_panel(panel, cx).detach();
                        }
                    });
                }
                return;
            };

            while let Some(action) = actions.recv().await {
                match action {
                    tray::Action::Open => {
                        if let Some(opening) = cx
                            .update(|cx| panel.upgrade().map(|panel| crate::show_panel(panel, cx)))
                        {
                            opening.await;
                        }
                    }
                    tray::Action::Quit => {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                    tray::Action::Noise(choice) => {
                        let _ = panel.update(cx, |panel, cx| panel.select_noise(choice, cx));
                    }
                }
            }

            cx.update(|cx| {
                if let Some(panel) = panel.upgrade() {
                    panel.update(cx, |panel, cx| {
                        panel.tray.registration = None;
                        panel.tray.error = Some("System tray unavailable".into());
                        cx.notify();
                    });
                    if cx.windows().is_empty() {
                        crate::show_panel(panel, cx).detach();
                    }
                }
            });
        }));
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.autostart.enabled;
        match autostart::set(enabled) {
            Ok(()) => self.autostart = AutostartSettings::saved(),
            Err(error) => {
                self.autostart.error =
                    Some(format!("Could not change the autostart entry: {error}"))
            }
        }
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    fn toggle_tray(&mut self, cx: &mut Context<Self>) {
        if self.tray.starting {
            return;
        }
        if self.stays_in_tray() {
            match tray::save_preference(false) {
                Ok(()) => self.tray = TraySettings::default(),
                Err(error) => {
                    self.tray.error = Some(format!("Could not save tray preference: {error}"))
                }
            }
            cx.notify();
        } else {
            self.enable_tray(false, cx);
        }
    }

    fn apply_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Waiting(message) => {
                self.queued = None;
                self.device = None;
                self.snapshot = None;
                self.pending = false;
                self.message = Some(message);
            }
            Event::Connecting(device) => {
                self.queued = None;
                self.device = Some(device);
                self.snapshot = None;
                self.pending = false;
                self.message = Some("Connecting to noise controls…".into());
            }
            Event::Connected(device, snapshot) => {
                self.device = Some(device);
                if self.snapshot.is_none() {
                    self.message = None;
                }
                self.snapshot = Some(*snapshot);
            }
            Event::CommandFinished(result) => {
                self.pending = false;
                self.message = result.err();
                if let Some(command) = self.queued.take() {
                    self.send(command, cx);
                }
            }
        }
        if !self.busy() {
            self.sound.reset_edit();
            self.ambient.settle();
        }
        self.refresh_codecs(cx);
        #[cfg(target_os = "linux")]
        {
            if let Some(tray) = &self.tray.registration {
                tray.update(tray::Status::from_state(self.snapshot.as_ref()));
            }
            self.check_battery(cx);
        }
    }

    /// Warns once when the battery drops to the chosen level.
    #[cfg(target_os = "linux")]
    fn check_battery(&mut self, cx: &mut Context<Self>) {
        let Some(state) = &self.snapshot else {
            self.low_battery.reset();
            return;
        };
        let (percent, charging) = crate::low_battery::level(state);
        if let Some(percent) = self.low_battery.update(percent, charging) {
            let name = self.display_name().to_string();
            cx.background_spawn(async move {
                if let Err(error) = crate::low_battery::notify(&name, percent) {
                    eprintln!("OpenSoni: could not show the low battery notification: {error}");
                }
            })
            .detach();
        }
    }

    /// A newly opened window starts with the plain title; set ours on the next render.
    pub fn forget_title(&mut self) {
        self.title.clear();
    }

    /// "WH-1000XM5 · 42% — OpenSoni" while connected.
    fn window_title(&self) -> String {
        let percent = self.snapshot.as_ref().and_then(|state| {
            state.battery_percent.or_else(|| {
                [state.batteries.left, state.batteries.right]
                    .iter()
                    .flatten()
                    .filter_map(|battery| battery.percent)
                    .min()
            })
        });
        match percent {
            Some(percent) => format!("{} · {percent}% — OpenSoni", self.display_name()),
            None => "OpenSoni".into(),
        }
    }

    #[cfg(target_os = "linux")]
    fn select_noise(&mut self, choice: NoiseChoice, cx: &mut Context<Self>) {
        let mode = match choice {
            NoiseChoice::Cancel => Some(NoiseMode::NoiseCancelling),
            NoiseChoice::Ambient => self.ambient(),
            NoiseChoice::Off => Some(NoiseMode::Off),
        };
        if let Some(mode) = mode {
            self.set_mode(mode, cx);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn start_shortcuts(&mut self, configure: bool, cx: &mut Context<Self>) {
        let (commands, mut events) = shortcuts::start(configure);
        self.shortcut.commands = Some(commands);
        self.shortcut.starting = true;
        self.shortcut.error = None;
        self.shortcut.task = Some(cx.spawn(async move |panel, cx| {
            while let Some(event) = events.recv().await {
                if panel
                    .update(cx, |panel, cx| {
                        match event {
                            shortcuts::Event::Binding(binding) => {
                                panel.shortcut.starting = false;
                                panel.shortcut.binding = binding;
                                panel.shortcut.error = None;
                            }
                            shortcuts::Event::Error(error) => {
                                panel.shortcut.starting = false;
                                panel.shortcut.error = Some(error);
                            }
                            shortcuts::Event::Activated(action) => panel.shortcut(action, cx),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = panel.update(cx, |panel, cx| {
                panel.shortcut.starting = false;
                panel.shortcut.commands = None;
                panel.shortcut.binding = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    #[cfg(target_os = "linux")]
    fn shortcut(&mut self, action: shortcuts::Action, cx: &mut Context<Self>) {
        use shortcuts::Action;
        match action {
            Action::CycleNoise => {
                if let Some(status) = self.noise() {
                    self.select_noise(NoiseChoice::cycle(status.mode), cx);
                }
            }
            Action::NoiseCancelling => self.select_noise(NoiseChoice::Cancel, cx),
            Action::Ambient => self.select_noise(NoiseChoice::Ambient, cx),
            Action::NoiseOff => self.select_noise(NoiseChoice::Off, cx),
            Action::NextPreset => {
                let next = self
                    .snapshot
                    .as_ref()
                    .and_then(DeviceState::equalizer)
                    .filter(|eq| eq.available)
                    .and_then(|eq| next_preset(&eq.presets, eq.preset));
                if let Some(preset) = next {
                    self.send(Command::EqPreset(preset), cx);
                }
            }
            Action::SpeakToChat => {
                let enabled = self
                    .snapshot
                    .as_ref()
                    .and_then(DeviceState::speak_to_chat)
                    .map(|stc| stc.enabled);
                if let Some(enabled) = enabled {
                    self.send(Command::SpeakToChat(!enabled), cx);
                }
            }
        }
    }

    pub(crate) fn set_mode(&mut self, mode: NoiseMode, cx: &mut Context<Self>) {
        if self.noise().is_none_or(|status| status.mode == mode) {
            return;
        }
        self.send(Command::Noise(mode), cx);
    }

    /// Whether a change is being written or waiting to be.
    pub(crate) fn busy(&self) -> bool {
        self.pending || self.queued.is_some()
    }

    /// Sends one change to the device thread. While another is being written,
    /// the newest change waits and replaces any older waiting one.
    pub(crate) fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        let Some(device) = &self.device else { return };
        if self.pending {
            self.queued = Some(command);
            return;
        }
        let request = Request {
            address: Some(device.address.clone()),
            command,
            reply: None,
        };
        match self.commands.try_send(request) {
            Ok(()) => {
                self.pending = true;
                self.message = None;
            }
            Err(_) => self.message = Some("Bluetooth control is unavailable".into()),
        }
        cx.notify();
    }

    pub(crate) fn noise(&self) -> Option<NoiseStatus> {
        self.snapshot.as_ref()?.noise
    }

    pub(crate) fn ambient_range(&self) -> std::ops::RangeInclusive<u8> {
        let voice_focus = self.noise().is_some_and(|status| status.voice_focus);
        if let Some(range) = self
            .snapshot
            .as_ref()
            .and_then(|state| state.noise_capability)
            .and_then(|capability| capability.ambient_range(voice_focus))
        {
            return range.min..=range.max;
        }
        match self.device.as_ref().map(|device| device.version) {
            Some(ProtocolVersion::V2) => 0..=v2::AMBIENT_LEVEL_MAX,
            _ => AMBIENT_LEVEL_MIN..=AMBIENT_LEVEL_MAX,
        }
    }

    pub(crate) fn ambient(&self) -> Option<NoiseMode> {
        self.noise().map(|status| {
            let range = self.ambient_range();
            let level = if status.ambient_level == u8::MAX {
                10
            } else {
                status.ambient_level
            };
            NoiseMode::Ambient {
                level: level.clamp(*range.start(), *range.end()),
                voice_focus: status.voice_focus,
            }
        })
    }

    /// The app's own settings for the About page: tray, shortcut and version.
    pub(crate) fn app_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        #[cfg(target_os = "linux")]
        {
            rows.push(self.tray_row(cx));
            rows.push(self.autostart_row(cx));
            rows.push(self.shortcut_row(cx));
            rows.push(self.low_battery_row(cx));
        }
        #[cfg(not(target_os = "linux"))]
        let _ = cx;
        rows.push(self.finish_row(cx));
        rows.push(
            theme::row(
                "Credits & licences",
                Some("Protocol research, the headphone model and libraries".into()),
                theme::icon(crate::assets::Icon::Chevron, 18.0, rgb(theme::MUTED)),
            )
            .id("credits")
            .cursor_pointer()
            .on_click(cx.listener(|panel, _, window, cx| {
                // The compact and dashboard layouts have no pages, so open the full window.
                if panel.page_width > 0.0 {
                    panel.section = Section::Credits;
                    cx.notify();
                } else {
                    panel.resize_to(crate::layout::FULL_SIZE, Some(Section::Credits), window, cx);
                }
            }))
            .into_any_element(),
        );
        rows.push(
            theme::row(
                "OpenSoni",
                None,
                theme::value(concat!("Version ", env!("CARGO_PKG_VERSION"))),
            )
            .into_any_element(),
        );
        rows
    }

    #[cfg(target_os = "linux")]
    fn tray_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let subtitle = match (&self.tray.error, self.tray.starting) {
            (Some(error), _) => error.clone(),
            (None, true) => "Connecting to the system tray…".to_owned(),
            (None, false) => "Closing the window keeps OpenSoni in the tray".to_owned(),
        };
        theme::row(
            "Keep running in system tray",
            Some(subtitle.into()),
            theme::switch("tray-switch", self.stays_in_tray(), !self.tray.starting),
        )
        .id("stay-in-tray")
        .when(!self.tray.starting, |row| row.cursor_pointer())
        .on_click(cx.listener(|panel, _, _, cx| panel.toggle_tray(cx)))
        .into_any_element()
    }

    #[cfg(target_os = "linux")]
    fn autostart_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let subtitle = match &self.autostart.error {
            Some(error) => error.clone(),
            None if self.stays_in_tray() => "Starts in the tray when you log in".to_owned(),
            None => "Opens the window when you log in".to_owned(),
        };
        theme::row(
            "Start at login",
            Some(subtitle.into()),
            theme::switch("autostart-switch", self.autostart.enabled, true),
        )
        .id("autostart")
        .cursor_pointer()
        .on_click(cx.listener(|panel, _, _, cx| panel.toggle_autostart(cx)))
        .into_any_element()
    }

    fn finish_row(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::picture::Finish;
        let pills = theme::pills().children(Finish::ALL.map(|finish| {
            theme::pill(
                ElementId::from(("finish", finish as usize)),
                finish.label(),
                self.finish == finish,
                true,
            )
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.finish = finish;
                if let Err(error) = finish.save() {
                    panel.message = Some(format!("Could not save the colour: {error}"));
                }
                cx.notify();
            }))
        }));
        theme::row("Headphones colour", Some("For the picture".into()), pills).into_any_element()
    }

    #[cfg(target_os = "linux")]
    fn low_battery_row(&self, cx: &mut Context<Self>) -> AnyElement {
        use crate::low_battery::{self, CHOICES};
        let current = self.low_battery.threshold;
        let choices = std::iter::once(None).chain(CHOICES.map(Some));
        let pills = theme::pills().children(choices.map(|choice| {
            let label = choice.map_or("Off".to_owned(), |level| format!("{level}%"));
            let id = ElementId::from(("low-battery", choice.map_or(0, usize::from)));
            theme::pill(id, label, current == choice, true).on_click(cx.listener(
                move |panel, _, _, cx| {
                    panel.low_battery = low_battery::Watcher::new(choice);
                    if let Err(error) = low_battery::save(choice) {
                        panel.message =
                            Some(format!("Could not save the battery warning: {error}"));
                    }
                    panel.check_battery(cx);
                    cx.notify();
                },
            ))
        }));
        theme::stacked(
            "Low battery warning",
            Some("A desktop notification when the battery drops this low".into()),
            pills,
        )
        .into_any_element()
    }

    #[cfg(target_os = "linux")]
    fn shortcut_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let action = if self.shortcut.starting {
            "Opening…"
        } else {
            self.shortcut.binding.as_deref().unwrap_or("Set shortcut")
        };
        let subtitle = self.shortcut.error.clone().unwrap_or_else(|| {
            "Noise modes, next EQ preset and Speak-to-Chat. Change the keys in your desktop's shortcut settings".to_owned()
        });
        theme::row(
            "Keyboard shortcuts",
            Some(subtitle.into()),
            theme::pill(
                "noise-shortcut",
                action.to_owned(),
                false,
                !self.shortcut.starting,
            )
            .on_click(cx.listener(|panel, _, _, cx| {
                if panel.shortcut.starting {
                    return;
                }
                let sent = panel.shortcut.commands.as_ref().is_some_and(|commands| {
                    !matches!(
                        commands.try_send(()),
                        Err(mpsc::error::TrySendError::Closed(_))
                    )
                });
                if sent {
                    panel.shortcut.error = None;
                    cx.notify();
                } else {
                    panel.start_shortcuts(true, cx);
                }
            })),
        )
        .into_any_element()
    }
}

/// The preset after `current`, wrapping around; the first one if `current` isn't listed.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn next_preset(presets: &[(u8, String)], current: u8) -> Option<u8> {
    let index = presets.iter().position(|(id, _)| *id == current);
    let next = index.map_or(0, |index| (index + 1) % presets.len());
    presets.get(next).map(|(id, _)| *id)
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.window_title();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let viewport = window.viewport_size();
        let layout = Layout::for_size(f32::from(viewport.width), f32::from(viewport.height));
        // Matches the paddings in `views`: the sidebar's 280 px aside and 48 px sides,
        // the split's compact column and 36 px sides.
        self.page_width = match layout {
            Layout::Sidebar => (f32::from(viewport.width) - 280.0 - 96.0).min(720.0),
            Layout::Split => f32::from(viewport.width) - crate::layout::COMPACT_SIZE.0 - 72.0,
            Layout::Compact | Layout::Dashboard => 0.0,
        };
        let root = theme::sans(div())
            .id("opensoni")
            .size_full()
            .bg(rgb(if layout == Layout::Compact {
                theme::SIDEBAR
            } else {
                theme::INK
            }))
            .text_color(rgb(theme::TEXT))
            .text_size(px(15.0))
            // Sliders keep following the pointer outside their track.
            .on_mouse_move(cx.listener(|panel, event: &gpui::MouseMoveEvent, _, cx| {
                panel.eq_drag(event.position.y, cx);
                panel.ambient_drag(event.position.x, cx);
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|panel, _, _, cx| {
                    panel.eq_release(cx);
                    panel.ambient_release(cx);
                }),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|panel, _, _, cx| {
                    panel.eq_release(cx);
                    panel.ambient_release(cx);
                }),
            );
        match layout {
            Layout::Compact => root.child(self.compact(true, cx)),
            Layout::Split => root.child(self.split(cx)),
            Layout::Sidebar => root.child(self.sidebar(cx)),
            Layout::Dashboard => root.child(self.dashboard(cx)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::next_preset;

    #[test]
    fn next_preset_wraps_and_starts_over_from_unknown() {
        let presets = vec![
            (0x00, "Off".to_owned()),
            (0x10, "Bright".into()),
            (0xa0, "Custom".into()),
        ];
        assert_eq!(next_preset(&presets, 0x00), Some(0x10));
        assert_eq!(next_preset(&presets, 0xa0), Some(0x00));
        assert_eq!(next_preset(&presets, 0x42), Some(0x00));
        assert_eq!(next_preset(&[], 0x00), None);
    }
}
