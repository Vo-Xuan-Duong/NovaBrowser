//! Browser runtime contract shared by the compatibility chrome and future native shells.
use serde::Serialize;
use std::sync::mpsc;

pub(crate) enum Command {
    FrontendReady,
    Navigate(String),
    SearchWithProvider(String, String),
    DismissSearchBlock,
    NewTab,
    NewTabAt(String),
    ReopenTab,
    CloseTab(String),
    SleepTab(String),
    ActivateTab(String),
    Back,
    Forward,
    Reload,
    Zoom(u16),
    Find { tab: String, request: u32, query: String, index: i32 },
    OpenLinkAt(f32, f32),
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
    ServoFind(serde_json::Value),
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    ServoFindShortcut,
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
    #[cfg(not(feature = "servo-embed"))]
    fn browser_context(&self) -> Option<std::sync::Arc<obscura_browser::BrowserContext>> { None }
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn renderer(&self) -> Option<&crate::servo_embed::ServoBridge>;
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn focus_address(&self);
}

/// Physical-pixel layout shared by native and compatibility shell adapters.
/// A hidden or minimized window must never expose a zero-sized native page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SurfaceLayout {
    pub top: u32,
    pub width: u32,
    pub height: u32,
    pub chrome_height: u32,
    pub show_page: bool,
}

impl SurfaceLayout {
    pub fn from_css_boundary(
        width: u32, height: u32, scale: f64, top: f64, visible: bool,
    ) -> Result<Self, &'static str> {
        if !top.is_finite() || top < 0.0 || !scale.is_finite() || scale <= 0.0 {
            return Err("Invalid chrome boundary or display scale");
        }
        let top = (top * scale).round().clamp(0.0, f64::from(height)) as u32;
        let show_page = visible && width > 0 && top < height;
        Ok(Self {
            top,
            width,
            height: height.saturating_sub(top),
            chrome_height: if show_page { top.max(1) } else { height.max(1) },
            show_page,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_scales_css_boundary_and_reserves_remaining_pixels() {
        let layout = SurfaceLayout::from_css_boundary(1920, 1080, 1.5, 120.0, true).unwrap();
        assert_eq!(layout, SurfaceLayout {
            top: 180, width: 1920, height: 900, chrome_height: 180, show_page: true,
        });
    }

    #[test]
    fn hidden_and_minimized_layouts_never_show_native_page() {
        let hidden = SurfaceLayout::from_css_boundary(1280, 800, 1.0, 100.0, false).unwrap();
        assert!(!hidden.show_page);
        assert_eq!(hidden.chrome_height, 800);
        let minimized = SurfaceLayout::from_css_boundary(0, 0, 1.0, 100.0, true).unwrap();
        assert!(!minimized.show_page);
        assert_eq!(minimized.chrome_height, 1);
        let zero_width = SurfaceLayout::from_css_boundary(0, 800, 1.0, 100.0, true).unwrap();
        assert!(!zero_width.show_page);
    }

    #[test]
    fn invalid_layout_inputs_are_rejected_and_boundary_is_clamped() {
        assert!(SurfaceLayout::from_css_boundary(800, 600, 0.0, 100.0, true).is_err());
        assert!(SurfaceLayout::from_css_boundary(800, 600, f64::NAN, 100.0, true).is_err());
        assert!(SurfaceLayout::from_css_boundary(800, 600, 1.0, -1.0, true).is_err());
        let layout = SurfaceLayout::from_css_boundary(800, 600, 2.0, 500.0, true).unwrap();
        assert_eq!(layout.top, 600);
        assert_eq!(layout.height, 0);
        assert!(!layout.show_page);
    }
}
