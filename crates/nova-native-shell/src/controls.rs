//! Small shared Win32 control layer for trusted browser chrome.
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HWND, HINSTANCE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|c| *c != 0).chain(std::iter::once(0)).collect()
}
pub(crate) fn os_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}
pub(crate) unsafe fn child(parent: HWND, instance: HINSTANCE, class: &str, title: &str,
    id: u16, style: u32, ex: u32) -> Result<HWND, String> {
    let hwnd = CreateWindowExW(ex, wide(class).as_ptr(), wide(title).as_ptr(),
        WS_CHILD | style, 0, 0, 1, 1, parent, id as usize as HMENU, instance, null_mut());
    if hwnd.is_null() { return Err(os_error("CreateWindowExW (control)")); }
    SendMessageW(hwnd, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as WPARAM, 1);
    Ok(hwnd)
}
pub(crate) unsafe fn button(parent: HWND, instance: HINSTANCE, title: &str, id: u16) -> Result<HWND, String> {
    child(parent, instance, "BUTTON", title, id, WS_TABSTOP | BS_PUSHBUTTON as u32, 0)
}
pub(crate) unsafe fn label(parent: HWND, instance: HINSTANCE, title: &str) -> Result<HWND, String> {
    child(parent, instance, "STATIC", title, 0, 0, 0)
}
pub(crate) unsafe fn edit(parent: HWND, instance: HINSTANCE, id: u16, limit: usize) -> Result<HWND, String> {
    let hwnd = child(parent, instance, "EDIT", "", id, WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE)?;
    SendMessageW(hwnd, 0x00C5, limit, 0); // EM_LIMITTEXT
    Ok(hwnd)
}
pub(crate) unsafe fn checkbox(parent: HWND, instance: HINSTANCE, text: &str, id: u16) -> Result<HWND, String> {
    child(parent, instance, "BUTTON", text, id, WS_TABSTOP | 3, 0) // BS_AUTOCHECKBOX
}
pub(crate) unsafe fn combo(parent: HWND, instance: HINSTANCE, id: u16, choices: &[&str]) -> Result<HWND, String> {
    let hwnd = child(parent, instance, "COMBOBOX", "", id, WS_TABSTOP | WS_VSCROLL | 3, 0)?; // CBS_DROPDOWNLIST
    for value in choices {
        if SendMessageW(hwnd, 0x0143, 0, wide(value).as_ptr() as isize) < 0 {
            return Err("Cannot add combo choice".into());
        }
    }
    Ok(hwnd)
}
pub(crate) unsafe fn listbox(parent: HWND, instance: HINSTANCE, id: u16) -> Result<HWND, String> {
    child(parent, instance, "LISTBOX", "", id, WS_TABSTOP | WS_VSCROLL | 1, WS_EX_CLIENTEDGE) // LBS_NOTIFY
}
pub(crate) unsafe fn set_text(hwnd: HWND, text: &str) { SetWindowTextW(hwnd, wide(text).as_ptr()); }
pub(crate) unsafe fn text(hwnd: HWND) -> String {
    let mut buffer = [0u16; 4097];
    let count = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buffer[..count.min(4096)])
}
pub(crate) unsafe fn set_checked(hwnd: HWND, value: bool) { SendMessageW(hwnd, 0x00F1, value as usize, 0); }
pub(crate) unsafe fn checked(hwnd: HWND) -> bool { SendMessageW(hwnd, 0x00F0, 0, 0) == 1 }
pub(crate) unsafe fn select(hwnd: HWND, index: usize) { SendMessageW(hwnd, 0x014E, index, 0); }
pub(crate) unsafe fn selected(hwnd: HWND) -> Option<usize> {
    usize::try_from(SendMessageW(hwnd, 0x0147, 0, 0)).ok()
}
pub(crate) unsafe fn list_selected(hwnd: HWND) -> Option<usize> {
    usize::try_from(SendMessageW(hwnd, 0x0188, 0, 0)).ok()
}
pub(crate) unsafe fn set_list(hwnd: HWND, items: &[String]) -> usize {
    let mut inserted = 0;
    SendMessageW(hwnd, 0x0184, 0, 0);
    for item in items {
        if SendMessageW(hwnd, 0x0180, 0, wide(item).as_ptr() as isize) < 0 { break; }
        inserted += 1;
    }
    inserted
}
pub(crate) unsafe fn visible(hwnd: HWND, show: bool) {
    ShowWindow(hwnd, if show { SW_SHOWNA } else { SW_HIDE });
}
pub(crate) unsafe fn place(hwnd: HWND, x: i32, y: i32, width: i32, height: i32) {
    MoveWindow(hwnd, x, y, width.max(1), height.max(1), 1);
}

pub(crate) unsafe fn replace_choices(hwnd: HWND, choices: &[&str]) {
    let previous = selected(hwnd);
    SendMessageW(hwnd, 0x014B, 0, 0); // CB_RESETCONTENT
    for value in choices {
        if SendMessageW(hwnd, 0x0143, 0, wide(value).as_ptr() as isize) < 0 { break; }
    }
    if let Some(index) = previous.filter(|index| *index < choices.len()) {
        select(hwnd, index);
    }
}
