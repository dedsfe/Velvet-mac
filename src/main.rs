mod alert;
mod chat;
mod assets;
mod config;
mod drive;
mod cookies;
mod glass;
mod history;
mod issues;
mod keys;
mod layout;
mod menubar;
mod overlay;
mod remote;
mod restore;
mod signature;
mod team;
mod terminal;
mod theme;
mod transcript;
mod usage;
mod voice;
mod web;
mod webagent;
mod whatsapp;
mod workspace;

use gpui::{
    point, px, size, App, AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowOptions,
};

fn main() {
    // `velvet who` & co. inside a pane: answer and quit, no window.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("team") {
        std::process::exit(team::client(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("celular") {
        std::process::exit(remote::cli(&args[2..]));
    }
    Application::new().with_assets(assets::Assets).run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
        let main = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Velvet".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(16.), px(20.))),
                }),
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(560.), px(360.))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| workspace::Velvet::new(window, cx)),
        )
        .expect("open window");
        let main: gpui::AnyWindowHandle = main.into();
        // Closing the main window quits; the menu-bar mini chat closes on its own.
        cx.on_window_closed(move |cx| {
            if !cx.windows().contains(&main) {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
