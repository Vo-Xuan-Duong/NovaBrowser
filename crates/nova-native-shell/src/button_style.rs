//! Owner-drawn standard BUTTON controls retain Win32 input/accessibility semantics.
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODT_BUTTON, ODS_DISABLED, ODS_SELECTED, ODS_FOCUS};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use crate::{controls, icons::{self, Icon}, theme::Palette};

thread_local! {
    // Separate from Ui's RefCell: WM_DRAWITEM may be delivered synchronously
    // while the shell is updating a button or moving a child HWND.
    static PALETTE: Cell<Option<Palette>> = const { Cell::new(None) };
    static HOVER: Cell<HWND> = const { Cell::new(null_mut()) };
    static ACTIVE: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

pub fn set_palette(palette: Palette) { PALETTE.with(|p| p.set(Some(palette))); }

pub unsafe fn active(parent: HWND, ids: &[u32]) {
    ACTIVE.with(|slot| {
        let mut previous = slot.borrow_mut();
        if previous.as_slice() == ids { return; }
        let changed: Vec<_> = previous.iter().chain(ids).copied().collect();
        *previous = ids.to_vec();
        drop(previous);
        for id in changed {
            let hwnd = GetDlgItem(parent, id as i32);
            if !hwnd.is_null() { InvalidateRect(hwnd, null(), 0); }
        }
    });
}

/// Reuse the existing UI event timer; repaint only when the hovered button changes.
pub unsafe fn update_hover(parent: HWND) {
    let mut point = POINT::default();
    let next = if GetCursorPos(&mut point) != 0 {
        let candidate = WindowFromPoint(point);
        if !candidate.is_null() && GetParent(candidate) == parent &&
            GetWindowLongW(candidate, GWL_STYLE) as u32 & 0xf == BS_OWNERDRAW as u32 {
            candidate
        } else { null_mut() }
    } else { null_mut() };
    HOVER.with(|hover| {
        let previous = hover.replace(next);
        if previous == next { return; }
        for hwnd in [previous, next] {
            if !hwnd.is_null() && IsWindow(hwnd) != 0 { InvalidateRect(hwnd, null(), 0); }
        }
    });
}

fn icon_for(id: u32, selected: bool) -> Option<Icon> {
    match id {
        100..=107 => Some(Icon::Globe),
        200 => Some(Icon::Plus),
        201 => Some(Icon::Close),
        202 => Some(Icon::Back),
        203 | 206 => Some(Icon::Forward),
        204 => Some(Icon::Reload),
        205 => Some(Icon::Home),
        300 => Some(Icon::Settings),
        301 => Some(Icon::Bookmark),
        302 => Some(Icon::History),
        303 if selected => Some(Icon::BookmarkCheck),
        303 => Some(Icon::Bookmark),
        304 => Some(Icon::Back),
        307 => Some(Icon::Check),
        310 | 311 => Some(Icon::Trash),
        312 | 314 => Some(Icon::Search),
        _ => None,
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State { Normal, Hover, Pressed, Active, Disabled }
fn visual_state(disabled: bool, pressed: bool, active: bool, hover: bool) -> State {
    if disabled { State::Disabled } else if pressed { State::Pressed } else if active { State::Active }
    else if hover { State::Hover } else { State::Normal }
}

fn mix(a: u32, b: u32, percent: u32) -> u32 {
    [0,8,16].into_iter().fold(0, |color, shift| {
        let first = (a >> shift) & 255;
        let second = (b >> shift) & 255;
        color | (((first * (100-percent) + second * percent) / 100) << shift)
    })
}

pub unsafe fn draw(item: &DRAWITEMSTRUCT) -> bool {
    if item.CtlType != ODT_BUTTON || item.hwndItem.is_null() { return false; }
    let Some(palette) = PALETTE.with(Cell::get) else { return false; };
    let dc = item.hDC;
    let saved = SaveDC(dc);
    if saved == 0 { return false; }
    let selected = ACTIVE.with(|ids| ids.borrow().contains(&item.CtlID));
    let hovered = HOVER.with(|h| h.get() == item.hwndItem);
    let state = visual_state(item.itemState & ODS_DISABLED != 0,
        item.itemState & ODS_SELECTED != 0, selected, hovered);
    let focused = item.itemState & ODS_FOCUS != 0;
    let scale = GetDpiForWindow(item.hwndItem).max(96) as f64 / 96.;
    let px = |n: f64| (n * scale).round() as i32;
    let rect = item.rcItem;
    let background = match state {
        State::Hover => mix(palette.surface, palette.accent, 12),
        State::Pressed => mix(palette.surface, palette.accent, 30),
        State::Active => palette.pressed,
        _ => palette.surface,
    };
    let border = if focused || state == State::Active || state == State::Pressed { palette.accent } else { palette.border };
    let text_color = if state == State::Disabled { palette.disabled } else { palette.text };
    let outer = CreateSolidBrush(palette.background);
    let brush = CreateSolidBrush(background);
    let pen = CreatePen(PS_SOLID, px(1.).max(1), border);
    if outer.is_null() || brush.is_null() || pen.is_null() {
        RestoreDC(dc, saved);
        for handle in [outer, brush, pen] {
            if !handle.is_null() { DeleteObject(handle); }
        }
        return false;
    }
    FillRect(dc, &rect, outer);
    SelectObject(dc, brush);
    SelectObject(dc, pen);
    RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, px(9.), px(9.));
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, text_color);
    SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
    let icon = icon_for(item.CtlID, selected);
    // Keep the native accessible text even for visually icon-only toolbar buttons.
    let icon_only = matches!(item.CtlID, 200 | 202 | 203 | 204 | 205 | 206);
    let mut text = RECT { left: rect.left + px(8.), right: rect.right - px(8.), ..rect };
    if let Some(icon) = icon {
        let size = px(18.).min((rect.bottom-rect.top-4).max(0)).min((rect.right-rect.left-4).max(0));
        let x = if icon_only { rect.left + (rect.right-rect.left-size)/2 } else { text.left };
        icons::draw(dc, icon, x, rect.top+(rect.bottom-rect.top-size)/2, size, text_color);
        text.left += size + px(6.);
    }
    if !icon_only && text.right > text.left {
        let mut label = controls::wide(&controls::text(item.hwndItem));
        DrawTextW(dc, label.as_mut_ptr(), -1, &mut text,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX |
            if (100..=107).contains(&item.CtlID) { DT_LEFT } else { DT_CENTER });
    }
    RestoreDC(dc, saved);
    DeleteObject(outer);
    DeleteObject(brush);
    DeleteObject(pen);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_and_pressed_take_precedence() {
        assert_eq!(mix(0, 0xffffff, 50), 0x7f7f7f);
        assert_eq!(visual_state(true,true,true,true), State::Disabled);
        assert_eq!(visual_state(false,true,true,true), State::Pressed);
        assert_eq!(visual_state(false,false,true,true), State::Active);
        assert_eq!(visual_state(false,false,false,true), State::Hover);
        assert_eq!(visual_state(false,false,false,false), State::Normal);
    }
}
