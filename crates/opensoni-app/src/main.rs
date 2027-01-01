//! OpenSoni desktop app.

mod ambient;
#[cfg(target_os = "linux")]
mod api;
mod assets;
#[cfg(target_os = "linux")]
mod automation;
#[cfg(target_os = "linux")]
mod autostart;
mod behaviour;
mod bluetooth;
mod credits;
mod layout;
#[cfg(target_os = "linux")]
mod low_battery;
mod panel;
mod picture;
mod prefs;
#[cfg(target_os = "linux")]
mod shortcuts;
mod sound;
mod theme;
#[cfg(target_os = "linux")]
mod tray;
#[cfg(target_os = "linux")]
mod tray_icon;
mod views;

use gpui::{
    App, Bounds, Entity, QuitMode, Task, TitlebarOptions, WindowBounds, WindowOptions, prelude::*,
    px, size,
};
use gpui_platform::application;
#[cfg(target_os = "linux")]
use opensoni_desktop::signals;

use crate::panel::Panel;

const APP_ID: &str = "io.github.opensoni";

fn main() {
    #[cfg(target_os = "linux")]
    let at_login = autostart::in_background();
    // The desktop may also have brought the app back from the last session.
    #[cfg(target_os = "linux")]
    if at_login && api::running() {
        return;
    }
    // Without the tray, there would be no way to reach the app.
    #[cfg(target_os = "linux")]
    let hidden = at_login && tray::preferred();
    #[cfg(not(target_os = "linux"))]
    let hidden = false;
    #[cfg(target_os = "linux")]
    let listener = match api::claim() {
        Some(api::Instance::Other) => {
            println!("OpenSoni is already running; showing its window.");
            return;
        }
        Some(api::Instance::First(listener)) => Some(listener),
        None => None,
    };
    // Before anything changes that has to be put back.
    #[cfg(target_os = "linux")]
    let quit_request = signals::quit_request()
        .inspect_err(|error| eprintln!("OpenSoni: could not listen for signals: {error}"))
        .ok();
    let (link, status) = bluetooth::start();
    #[cfg(target_os = "linux")]
    let (automation, automation_page) = automation::start(status.clone(), link.commands.clone());
    #[cfg(target_os = "linux")]
    let shows = listener.map(|listener| api::serve(listener, status, link.commands.clone()));
    #[cfg(not(target_os = "linux"))]
    drop(status);

    application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            theme::init(cx);
            let panel = cx.new(|cx| Panel::new(link, cx));
            #[cfg(target_os = "linux")]
            {
                panel.update(cx, |panel, cx| {
                    panel.connect_automation(automation_page, cx)
                });
                if tray::preferred() {
                    panel.update(cx, |panel, cx| panel.enable_tray(hidden, cx));
                }
                if shortcuts::previously_requested() {
                    panel.update(cx, |panel, cx| panel.start_shortcuts(false, cx));
                }
                // A second launch asks this app to show its window instead.
                if let Some(mut shows) = shows {
                    let panel = panel.downgrade();
                    cx.spawn(async move |cx| {
                        while shows.recv().await.is_some() {
                            let opening =
                                cx.update(|cx| panel.upgrade().map(|panel| show_panel(panel, cx)));
                            match opening {
                                Some(opening) => opening.await,
                                None => return,
                            }
                        }
                    })
                    .detach();
                }
                if let Some(quit_request) = quit_request {
                    cx.spawn(async move |cx| {
                        if quit_request.await.is_ok() {
                            cx.update(|cx| cx.quit());
                        }
                    })
                    .detach();
                }
            }

            cx.on_window_closed({
                let panel = panel.clone();
                move |cx, _| {
                    if cx.windows().is_empty() && !panel.read(cx).stays_in_tray() {
                        cx.quit();
                    }
                }
            })
            .detach();

            if !hidden {
                show_panel(panel, cx).detach();
            }
        });

    #[cfg(target_os = "linux")]
    if let Some(automation) = automation {
        automation.quit();
    }
}

fn show_panel(panel: Entity<Panel>, cx: &mut App) -> Task<()> {
    if let Some(window) = cx.windows().first() {
        window
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        return Task::ready(());
    }

    panel.update(cx, |panel, _| panel.forget_title());
    let (width, height) = layout::FULL_SIZE;
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("OpenSoni".into()),
                ..Default::default()
            }),
            app_id: Some(APP_ID.into()),
            window_min_size: Some(size(px(320.0), px(480.0))),
            ..Default::default()
        },
        |_, _| panel,
    );
    cx.spawn(async move |cx| match opening.await {
        Ok(handle) => {
            handle
                .update(cx, |_, window, cx| {
                    cx.activate(true);
                    window.activate_window();
                })
                .ok();
        }
        Err(error) => {
            eprintln!("Could not open OpenSoni: {error}");
            cx.update(|cx| cx.quit());
        }
    })
}
