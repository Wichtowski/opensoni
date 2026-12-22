//! OpenSoni desktop app.

mod ambient;
#[cfg(target_os = "linux")]
mod api;
mod assets;
mod behaviour;
mod bluetooth;
mod credits;
#[cfg(target_os = "linux")]
mod focus;
mod layout;
#[cfg(target_os = "linux")]
mod low_battery;
mod panel;
mod picture;
mod prefs;
#[cfg(target_os = "linux")]
mod profiles;
#[cfg(target_os = "linux")]
mod profiles_page;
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

use crate::panel::Panel;

const APP_ID: &str = "io.github.opensoni";

fn main() {
    #[cfg(target_os = "linux")]
    let listener = match api::claim() {
        Some(api::Instance::Other) => {
            println!("OpenSoni is already running; showing its window.");
            return;
        }
        Some(api::Instance::First(listener)) => Some(listener),
        None => None,
    };
    let (link, status) = bluetooth::start();
    #[cfg(target_os = "linux")]
    let shows = listener.map(|listener| api::serve(listener, status, link.commands.clone()));
    #[cfg(not(target_os = "linux"))]
    drop(status);

    application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            theme::init(cx);
            let panel = cx.new(|cx| Panel::new(link, cx));
            #[cfg(target_os = "linux")]
            {
                if tray::preferred() {
                    panel.update(cx, Panel::enable_tray);
                }
                if shortcuts::previously_requested() {
                    panel.update(cx, |panel, cx| panel.start_shortcuts(false, cx));
                }
                panel.update(cx, Panel::start_profiles);
                // Take the script that reports the active app out of KWin again.
                cx.on_app_quit({
                    let panel = panel.clone();
                    move |cx| {
                        let watch = panel.update(cx, |panel, _| panel.profiles.stop_watching());
                        async move {
                            if let Some(watch) = watch {
                                watch.stop().await;
                            }
                        }
                    }
                })
                .detach();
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

            show_panel(panel, cx).detach();
        });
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
