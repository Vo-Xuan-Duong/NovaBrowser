//! Win32 frontend for the existing NovaBrowser runtime. No embedded UI webview.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(all(windows, feature = "servo-embed")))]
compile_error!("Nova native shell requires Windows and the servo-embed feature.");

#[path = "../../nova-desktop/src/browser_runtime.rs"]
mod browser_runtime;
#[path = "../../nova-desktop/src/engine_api.rs"]
mod engine_api;
#[path = "../../nova-desktop/src/navigation.rs"]
mod navigation;
#[path = "../../nova-desktop/src/servo_embed.rs"]
mod servo_embed;
#[path = "../../nova-desktop/src/shell_host.rs"]
mod shell_host;
#[path = "../../nova-desktop/src/storage.rs"]
mod storage;
#[path = "../../nova-desktop/src/viewport.rs"]
mod viewport;
mod controls;
mod icons;
mod button_style;
mod locale;
mod theme;
mod model;
mod pages;
mod win32;

fn main() {
    if let Err(error) = win32::run() {
        win32::show_error(&error);
        std::process::exit(1);
    }
}
