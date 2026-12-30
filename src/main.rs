#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod app;
mod audio;
mod discord_rpc;
mod icon;
mod lyrics;
mod models;
mod platform;
mod storage;
mod ui;
mod updater;
mod webview_login;

use std::sync::Arc;

use eframe::egui;

fn main() -> eframe::Result<()> {
    // Subprocess mode: opens an on-demand native SoundCloud login/signup WebView window,
    // captures oauth_token from our own cookie jar, writes it to stdout pipe, and exits.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--login-webview") {
        let code = webview_login::run_login_webview(false);
        std::process::exit(code);
    }
    if args.iter().any(|a| a == "--signup-webview") {
        let code = webview_login::run_login_webview(true);
        std::process::exit(code);
    }

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let app_icon = Arc::new(icon::build_app_icon());

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SoundCloud — RustCloud")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([920.0, 600.0])
            .with_icon(app_icon)
            .with_app_id("rustcloud"),
        ..Default::default()
    };

    eframe::run_native(
        "RustCloud",
        native_options,
        Box::new(|cc| Ok(Box::new(app::RustCloudApp::new(cc)))),
    )
}
