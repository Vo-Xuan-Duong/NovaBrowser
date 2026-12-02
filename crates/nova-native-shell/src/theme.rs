//! Shared native color tokens and GDI resources. All handles stay on UI thread.
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use crate::controls;

const fn rgb(r: u32, g: u32, b: u32) -> u32 { r | (g << 8) | (b << 16) }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub background: u32, pub surface: u32, pub text: u32,
    pub border: u32, pub accent: u32, pub pressed: u32, pub disabled: u32,
}
impl Palette {
    pub fn resolve(preference: &str) -> Self {
        match preference {
            "dark" => Self {
                background: rgb(18, 22, 30), surface: rgb(30, 36, 47),
                text: rgb(233, 238, 245), border: rgb(61, 72, 89),
                accent: rgb(108, 168, 255), pressed: rgb(45, 62, 85), disabled: rgb(140, 151, 167),
            },
            "light" => Self {
                background: rgb(246, 248, 252), surface: rgb(255, 255, 255),
                text: rgb(28, 38, 53), border: rgb(209, 217, 229),
                accent: rgb(37, 99, 235), pressed: rgb(224, 235, 252), disabled: rgb(106, 117, 135),
            },
            _ => unsafe { Self {
                background: GetSysColor(COLOR_WINDOW), surface: GetSysColor(COLOR_BTNFACE),
                text: GetSysColor(COLOR_WINDOWTEXT), border: GetSysColor(COLOR_BTNSHADOW),
                accent: GetSysColor(COLOR_HIGHLIGHT), pressed: GetSysColor(COLOR_BTNFACE),
                disabled: GetSysColor(COLOR_GRAYTEXT),
            }},
        }
    }
}

pub struct Theme {
    pub palette: Palette,
    background: HBRUSH,
    surface: HBRUSH,
}
impl Theme {
    pub fn new(preference: &str) -> Result<Self, String> {
        let palette = Palette::resolve(preference);
        unsafe {
            let background = CreateSolidBrush(palette.background);
            let surface = CreateSolidBrush(palette.surface);
            if background.is_null() || surface.is_null() {
                if !background.is_null() { DeleteObject(background); }
                if !surface.is_null() { DeleteObject(surface); }
                return Err(controls::os_error("CreateSolidBrush"));
            }
            Ok(Self { palette, background, surface })
        }
    }
    pub unsafe fn control_color(&self, dc: HDC, surface: bool) -> isize {
        SetTextColor(dc, self.palette.text);
        SetBkColor(dc, if surface { self.palette.surface } else { self.palette.background });
        if surface { self.surface as isize } else { self.background as isize }
    }
    pub unsafe fn erase(&self, dc: HDC, rect: &RECT) {
        FillRect(dc, rect, self.background);
    }
}
impl Drop for Theme {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.background); DeleteObject(self.surface); }
    }
}
pub unsafe fn repaint(hwnd: HWND) {
    RedrawWindow(hwnd, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_and_dark_tokens_are_distinct() {
        let a = Palette::resolve("light");
        let b = Palette::resolve("dark");
        assert_ne!(a.background, b.background);
        assert_ne!(a.text, b.text);
        assert_eq!(rgb(255, 0, 0), 0xff);
    }
}
