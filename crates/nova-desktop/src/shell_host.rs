//! Browser runtime contract shared by the compatibility chrome and future native shells.
use serde::Serialize;
use std::sync::mpsc;

pub(crate) enum Command {
    FrontendReady,
    Navigate(String),
    SearchWithProvider(String, String),
    DismissSearchBlock,
    NewTab,
    ReopenTab,
    CloseTab(String),
    SleepTab(String),
    ActivateTab(String),
    Back,
    Forward,
    Reload,
    Resize(f32, f32),
    Click(f32, f32),
    Scroll(f32, f32, f32, f32),
    Type(String),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoLocation(String, String),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoTitle(String, String),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoHistory(String, bool, bool),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoError(String, String),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoPermissionDenied(String),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoSiteData(serde_json::Value),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoConsole(serde_json::Value),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoExited(String),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoFocusAddress,
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoCycleTab(bool),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoActivateIndex(usize),
    Shutdown,
}


/// The engine loop depends on this interface, not a WebView or a UI framework.
/// Implementations must marshal UI updates onto their own UI thread.
pub(crate) trait ShellHost {
    fn emit<T: Serialize + Clone>(&self, event: &str, payload: T) -> Result<(), String>;
    fn commands(&self) -> &mpsc::Sender<Command>;
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn renderer(&self) -> Option<&crate::servo_embed::ServoBridge>;
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn focus_address(&self);
}
