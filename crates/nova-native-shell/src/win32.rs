//! Native Windows chrome. All HWND operations stay on the UI thread.
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::{mpsc, Arc};
use serde::Serialize;
use serde_json::Value;
use windows_sys::Win32::Foundation::{HWND, HINSTANCE, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetSysColorBrush, COLOR_WINDOW};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_RETURN, VK_SHIFT, VK_TAB};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT;

use crate::model::Model;
use crate::locale::Language;
use crate::theme::{Theme, repaint};
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
use windows_sys::Win32::Graphics::Gdi::HDC;
use crate::controls::{self as c, wide, os_error};
use crate::pages::{self, Page, Pages};
use crate::servo_embed::{self, Control, ServoBridge};
use crate::shell_host::{Command, ShellHost, SurfaceLayout};
use crate::storage::{BrowserDataStore, MAX_TABS};

const TAB_BASE: u16 = 100;
const NEW_TAB: u16 = 200;
const CLOSE_TAB: u16 = 201;
const BACK: u16 = 202;
const FORWARD: u16 = 203;
const RELOAD: u16 = 204;
const HOME: u16 = 205;
const GO: u16 = 206;
const ADDRESS: u16 = 207;
const TIMER_ID: usize = 1;
const CHROME_HEIGHT: f64 = 136.0;
// Win32 edit messages and static-control styles (winuser.h). Keep the
// basic controls independent of the common-controls binding feature.
const EM_LIMITTEXT: u32 = 0x00C5;
const EM_SETSEL: u32 = 0x00B1;
const SS_LEFT: u32 = 0x0000;
const SS_CENTER: u32 = 0x0001;

type UiEvent = (String, Value);

struct NativeHost {
    commands: mpsc::Sender<Command>,
    events: mpsc::Sender<UiEvent>,
    renderer: ServoBridge,
}

impl ShellHost for NativeHost {
    fn emit<T: Serialize + Clone>(&self, event: &str, payload: T) -> Result<(), String> {
        let value = serde_json::to_value(payload).map_err(|error| error.to_string())?;
        self.events.send((event.to_owned(), value)).map_err(|error| error.to_string())
    }
    fn commands(&self) -> &mpsc::Sender<Command> { &self.commands }
    fn renderer(&self) -> Option<&ServoBridge> { Some(&self.renderer) }
    // The runtime subsequently emits browser-focus-address; the UI thread
    // consumes that event and performs SetFocus, never the engine thread.
    fn focus_address(&self) {}
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn with_ui(f: impl FnOnce(&mut Ui)) {
    UI.with(|cell| {
        // Win32 may synchronously send notifications during control updates.
        if let Ok(mut slot) = cell.try_borrow_mut() {
            if let Some(ui) = slot.as_mut() { f(ui); }
        }
    });
}

struct Controls {
    tabs: Vec<HWND>,
    new_tab: HWND,
    close_tab: HWND,
    back: HWND,
    forward: HWND,
    reload: HWND,
    home: HWND,
    address: HWND,
    go: HWND,
    status: HWND,
    welcome: HWND,
}

impl Controls {
    unsafe fn create(parent: HWND, instance: HINSTANCE) -> Result<Self, String> {
        let button = |title, id| c::child(parent, instance, "BUTTON", title, id,
            WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32, 0);
        let mut tabs = Vec::with_capacity(MAX_TABS);
        for index in 0..MAX_TABS {
            let tab = button("", TAB_BASE + index as u16)?;
            ShowWindow(tab, SW_HIDE);
            tabs.push(tab);
        }
        let address = c::child(parent, instance, "EDIT", "", ADDRESS,
            WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE)?;
        SendMessageW(address, EM_LIMITTEXT, 4096, 0);
        Ok(Self {
            tabs,
            new_tab: button("New tab", NEW_TAB)?,
            close_tab: button("Close tab", CLOSE_TAB)?,
            back: button("Back", BACK)?,
            forward: button("Forward", FORWARD)?,
            reload: button("Reload", RELOAD)?,
            home: button("Home", HOME)?,
            address,
            go: button("Go", GO)?,
            status: c::child(parent, instance, "STATIC", "Starting Servo…", 0,
                WS_VISIBLE | SS_LEFT as u32, 0)?,
            welcome: c::child(parent, instance, "STATIC",
                "NovaBrowser • Native preview\r\nNo live website. Enter an address or open Home.",
                0, WS_VISIBLE | SS_CENTER as u32, 0)?,
        })
    }
}

struct Ui {
    window: HWND,
    controls: Controls,
    pages: Pages,
    store: Arc<BrowserDataStore>,
    locale: Language,
    theme: Theme,
    model: Model,
    commands: mpsc::Sender<Command>,
    events: mpsc::Receiver<UiEvent>,
    renderer: ServoBridge,
    last_layout: Option<SurfaceLayout>,
    private_mode: bool,
}

impl Ui {
    fn send(&mut self, command: Command) {
        if self.commands.send(command).is_err() {
            self.model.status = "Browser runtime stopped".into();
            self.refresh(false);
        }
    }

    fn activate(&mut self, index: usize) {
        self.open_page(Page::Browser);
        if let Some(tab) = self.model.tabs.get(index) {
            self.send(Command::ActivateTab(tab.id.clone()));
        }
    }

    fn close_tab(&mut self) {
        if let Some(tab) = self.model.active().filter(|tab| tab.closable) {
            self.send(Command::CloseTab(tab.id.clone()));
        }
    }

    fn navigate(&mut self) {
        let mut buf = [0u16; 4097];
        let n = unsafe { GetWindowTextW(self.controls.address, buf.as_mut_ptr(), buf.len() as i32) };
        let raw = String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(4096)]);
        if raw.trim().is_empty() { return; }
        unsafe { SetFocus(self.window); }
        self.navigate_to(raw);
    }

    fn focus_address(&self) {
        unsafe {
            SetFocus(self.controls.address);
            SendMessageW(self.controls.address, EM_SETSEL, 0, -1);
        }
    }

    fn open_page(&mut self, page: Page) {
        unsafe { self.pages.open_page(page, &self.store); }
        self.layout(true);
        self.refresh(false);
    }

    fn navigate_to(&mut self, raw: String) {
        if raw.trim().is_empty() { return; }
        self.open_page(Page::Browser);
        self.send(Command::Navigate(raw));
    }

    fn toggle_bookmark(&mut self) {
        let result = (|| {
            let url = crate::engine_api::external_page_url(&self.model.address)?.to_string();
            let title = self.model.active().map(|tab| tab.title.clone()).unwrap_or_else(|| url.clone());
            self.store.toggle_bookmark(title, url)
        })();
        self.model.status = match result {
            Ok(true) => "Bookmark saved".into(),
            Ok(false) => "Bookmark removed".into(),
            Err(error) => error,
        };
        if self.pages.page == Page::Bookmarks { unsafe { self.pages.refresh_library(&self.store); } }
        self.refresh(false);
    }

    fn apply_appearance(&mut self) -> Result<(), String> {
        let settings = self.store.settings();
        let theme = Theme::new(&settings.theme)?;
        self.locale = Language::resolve(&settings.language, &system_locale());
        self.theme = theme;
        crate::button_style::set_palette(self.theme.palette);
        unsafe {
            self.pages.localize(self.locale);
            for (hwnd, key) in [
                (self.controls.new_tab,"New tab"), (self.controls.back,"Back"), (self.controls.forward,"Forward"),
                (self.controls.reload,"Reload"), (self.controls.home,"Home"),
                (self.controls.go,"Go"), (self.controls.close_tab,"Close tab"),
                (self.controls.welcome,"No live website. Enter an address or open Home."),
            ] { c::set_text(hwnd, self.locale.t(key)); }
            repaint(self.window);
        }
        Ok(())
    }

    fn finish_action(&mut self, result: Result<(), String>, message: &str) {
        self.model.status = match result { Ok(()) => message.into(), Err(error) => error };
        self.refresh(false);
    }

    fn command(&mut self, id: u16) {
        match id {
            NEW_TAB => { self.open_page(Page::Browser); self.send(Command::NewTab); }
            CLOSE_TAB => { self.open_page(Page::Browser); self.close_tab(); }
            BACK => if self.pages.page != Page::Browser { self.open_page(Page::Browser); } else { self.send(Command::Back); },
            FORWARD => { self.open_page(Page::Browser); self.send(Command::Forward); }
            RELOAD => { self.open_page(Page::Browser); self.send(Command::Reload); }
            HOME => self.navigate_to("nova://home".into()),
            GO => self.navigate(),
            pages::SETTINGS | pages::GENERAL => self.open_page(Page::General),
            pages::PERFORMANCE => self.open_page(Page::Performance),
            pages::BOOKMARKS => self.open_page(Page::Bookmarks),
            pages::HISTORY => self.open_page(Page::History),
            pages::RETURN => self.open_page(Page::Browser),
            pages::BOOKMARK_CURRENT => self.toggle_bookmark(),
            pages::SAVE_SETTINGS if self.pages.page.settings() => {
                let result = unsafe { self.pages.save_settings(&self.store) }.and_then(|_| self.apply_appearance());
                self.finish_action(result, "Settings saved");
            }
            pages::RESET_SETTINGS if self.pages.page.settings() => {
                unsafe { self.pages.fill_settings(&self.store.settings(), self.store.is_private()); }
                self.finish_action(Ok(()), "Changes discarded");
            }
            pages::LIBRARY_FILTER if self.pages.page.library() => unsafe { self.pages.refresh_library(&self.store); }
            pages::LIBRARY_OPEN if self.pages.page.library() => {
                if let Some(url) = unsafe { self.pages.selected_url() } { self.navigate_to(url); }
            }
            pages::LIBRARY_REMOVE => {
                let result = unsafe { self.pages.remove_bookmark(&self.store) };
                self.finish_action(result, "Bookmark removed");
            }
            pages::LIBRARY_CLEAR => {
                let result = unsafe { self.pages.clear_library(self.window, &self.store) };
                self.finish_action(result, "");
            }
            pages::HOME_GO => { let query = unsafe { self.pages.home_query() }; self.navigate_to(query); }
            pages::HOME_GITHUB => self.navigate_to("https://github.com/".into()),
            pages::HOME_WIKI => self.navigate_to("https://www.wikipedia.org/".into()),
            n if n >= TAB_BASE && n < TAB_BASE + MAX_TABS as u16 => self.activate((n - TAB_BASE) as usize),
            _ => {}
        }
    }

    fn drain_events(&mut self) {
        let mut changed = false;
        let mut force_layout = false;
        let mut replace_address = false;
        // Bound work per UI tick so a busy engine cannot starve input.
        for _ in 0..128 {
            let (event, payload) = match self.events.try_recv() {
                Ok(event) => event,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.model.status != "Browser runtime stopped" {
                        self.model.status = "Browser runtime stopped".into();
                        changed = true;
                    }
                    break;
                }
            };
            if event == "browser-focus-address" {
                self.focus_address();
                continue;
            }
            let old_id = self.model.active().map(|tab| tab.id.clone());
            if self.model.apply(&event, payload) {
                changed = true;
                // After renderer recovery the same geometry must be sent to
                // the replacement child even if its dimensions did not change.
                force_layout |= event == "browser-tabs";
                let changed_tab = old_id.as_deref() != self.model.active().map(|tab| tab.id.as_str());
                replace_address |= changed_tab;
                if changed_tab && self.pages.page != Page::Browser {
                    unsafe { self.pages.open_page(Page::Browser, &self.store); }
                }
            }
        }
        if changed {
            self.refresh(replace_address);
            self.layout(force_layout);
        } else if self.last_layout.is_none() && self.renderer.is_running() {
            // A busy command queue must not permanently lose a layout update.
            self.layout(false);
        }
    }

    fn refresh(&self, replace_address: bool) {
        unsafe {
            for (index, hwnd) in self.controls.tabs.iter().enumerate() {
                if let Some(tab) = self.model.tabs.get(index) {
                    let title: String = if tab.address.is_empty() || tab.address == "nova://home" { self.locale.t(&tab.title) } else { &tab.title }.chars().take(32).collect();
                    let marker = if tab.sleeping { "◌ " } else { "" };
                    SetWindowTextW(*hwnd, wide(&format!("{marker}{title}")).as_ptr());
                    ShowWindow(*hwnd, SW_SHOWNA);
                } else {
                    ShowWindow(*hwnd, SW_HIDE);
                }
            }
            EnableWindow(self.controls.new_tab, (self.model.tabs.len() < MAX_TABS) as i32);
            EnableWindow(self.controls.close_tab, self.model.active().is_some_and(|tab| tab.closable) as i32);
            EnableWindow(self.controls.back, (self.model.can_back || self.pages.page != Page::Browser) as i32);
            EnableWindow(self.controls.forward, self.model.can_forward as i32);
            let bookmarkable = crate::engine_api::external_page_url(&self.model.address).is_ok();
            EnableWindow(self.pages.bookmark_current, bookmarkable as i32);
            let bookmarked = bookmarkable && self.store.is_bookmarked(&self.model.address);
            c::set_text(self.pages.bookmark_current, self.locale.t(if bookmarked { "Bookmarked" } else { "Bookmark" }));
            let mut active = Vec::with_capacity(4);
            if let Some(index) = self.model.tabs.iter().position(|tab| tab.active) {
                active.push(u32::from(TAB_BASE) + index as u32);
            }
            match self.pages.page {
                Page::General => active.extend([u32::from(pages::SETTINGS), u32::from(pages::GENERAL)]),
                Page::Performance => active.extend([u32::from(pages::SETTINGS), u32::from(pages::PERFORMANCE)]),
                Page::Bookmarks => active.push(u32::from(pages::BOOKMARKS)),
                Page::History => active.push(u32::from(pages::HISTORY)),
                Page::Browser => {}
            }
            if bookmarked { active.push(u32::from(pages::BOOKMARK_CURRENT)); }
            crate::button_style::active(self.window, &active);
            if replace_address || GetFocus() != self.controls.address {
                SetWindowTextW(self.controls.address, wide(&self.model.address).as_ptr());
            }
            SetWindowTextW(self.controls.status, wide(self.locale.t(&self.model.status)).as_ptr());
            let title = self.model.active().map(|tab| tab.title.chars().take(100).collect::<String>())
                .unwrap_or_else(|| "NovaBrowser".into());
            let mode = self.locale.t(if self.private_mode { "Private native preview" } else { "Native preview" });
            SetWindowTextW(self.window, wide(&format!("{title} — NovaBrowser ({mode})")).as_ptr());
        }
    }

    fn layout(&mut self, force: bool) {
        unsafe {
            let mut rect = RECT::default();
            if GetClientRect(self.window, &mut rect) == 0 { return; }
            let width = rect.right.saturating_sub(rect.left).max(0) as u32;
            let height = rect.bottom.saturating_sub(rect.top).max(0) as u32;
            let scale = f64::from(GetDpiForWindow(self.window).max(96)) / 96.0;
            let page_visible = self.pages.page == Page::Browser && self.model.show_page() && IsIconic(self.window) == 0 && self.renderer.is_running();
            let Ok(layout) = SurfaceLayout::from_css_boundary(width, height, scale, CHROME_HEIGHT, page_visible) else { return; };
            let px = |n: f64| (n * scale).round() as i32;
            let w = width as i32;
            let margin = px(6.0);
            let gap = px(4.0);
            let tab_row = px(30.0);
            let close_w = px(98.0);
            let plus_w = px(32.0);
            let count = self.model.tabs.len().max(1) as i32;
            let available = (w - margin * 2 - close_w - plus_w - gap * (count + 1)).max(1);
            let tab_w = (available / count).min(px(190.0)).max(1);
            for (index, hwnd) in self.controls.tabs.iter().enumerate().take(self.model.tabs.len()) {
                MoveWindow(*hwnd, margin + index as i32 * (tab_w + gap), margin, tab_w, tab_row, 1);
            }
            let plus_x = margin + self.model.tabs.len() as i32 * (tab_w + gap);
            MoveWindow(self.controls.new_tab, plus_x, margin, plus_w, tab_row, 1);
            MoveWindow(self.controls.close_tab, (w - margin - close_w).max(0), margin, close_w, tab_row, 1);
            let y = px(42.0);
            let h = px(30.0);
            let mut x = margin;
            for (hwnd, logical_width) in [(self.controls.back, 34.0), (self.controls.forward, 34.0),
                (self.controls.reload, 34.0), (self.controls.home, 34.0)] {
                let bw = px(logical_width);
                MoveWindow(hwnd, x, y, bw, h, 1);
                x += bw + gap;
            }
            let go_w = px(36.0);
            let address_w = (w - x - go_w - margin - gap).max(1);
            MoveWindow(self.controls.address, x, y, address_w, h, 1);
            MoveWindow(self.controls.go, x + address_w + gap, y, go_w, h, 1);
            MoveWindow(self.controls.status, margin, px(109.0), (w - 2 * margin).max(1), px(22.0), 1);
            MoveWindow(self.controls.welcome, margin, px(166.0), (w - 2 * margin).max(1), px(120.0), 1);
            let home = self.model.address.is_empty() || self.model.address == "nova://home";
            c::visible(self.controls.welcome, self.pages.page == Page::Browser && !home && !layout.show_page);
            self.pages.layout(w, height as i32, scale, px(CHROME_HEIGHT), home);
            if force || self.last_layout != Some(layout) {
                if self.renderer.send(Control::Layout {
                    top: layout.top, width: layout.width, height: layout.height, visible: layout.show_page,
                }).is_ok() {
                    self.last_layout = Some(layout);
                } else {
                    self.last_layout = None;
                }
            }
        }
    }

    fn tab_menu(&mut self, source: HWND, position: LPARAM) {
        let Some(index) = self.controls.tabs.iter().position(|hwnd| *hwnd == source) else { return; };
        let Some(tab) = self.model.tabs.get(index).cloned() else { return; };
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() { return; }
            let sleepable = !tab.active && !tab.sleeping &&
                crate::engine_api::external_page_url(&tab.address).is_ok();
            for (id, key, enabled) in [
                (1, "New tab", self.model.tabs.len() < MAX_TABS),
                (2, "Reopen closed tab", true),
                (3, "Close tab", tab.closable),
                (4, if tab.sleeping { "Wake tab" } else { "Sleep tab" }, tab.sleeping || sleepable),
            ] {
                AppendMenuW(menu, MF_STRING | if enabled { 0 } else { MF_GRAYED },
                    id, wide(self.locale.t(key)).as_ptr());
            }
            let (x, y) = if position == -1 {
                let mut rect = RECT::default();
                GetWindowRect(source, &mut rect);
                (rect.left, rect.bottom)
            } else {
                ((position as u16 as i16) as i32, ((position >> 16) as u16 as i16) as i32)
            };
            let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                x, y, 0, self.window, std::ptr::null());
            DestroyMenu(menu);
            match choice {
                1 => self.command(NEW_TAB),
                2 => { self.open_page(Page::Browser); self.send(Command::ReopenTab); }
                3 if tab.closable => self.send(Command::CloseTab(tab.id)),
                4 if tab.sleeping => self.activate(index),
                4 if sleepable => self.send(Command::SleepTab(tab.id)),
                _ => {}
            }
        }
    }

    fn keyboard(&mut self, key: u32) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        if key == VK_RETURN as u32 && unsafe { GetFocus() } == self.controls.address {
            self.navigate();
            return true;
        }
        if key == VK_RETURN as u32 && unsafe { GetFocus() } == self.pages.home_input {
            self.command(pages::HOME_GO);
            return true;
        }
        if key == VK_RETURN as u32 && self.pages.page.library() && unsafe { GetFocus() } == self.pages.filter_input() {
            self.command(pages::LIBRARY_FILTER);
            return true;
        }
        if key == 0x1B && self.pages.page != Page::Browser {
            self.open_page(Page::Browser);
            return true;
        }
        if !ctrl {
            if key == VK_TAB as u32 {
                unsafe {
                    let focused = GetFocus();
                    let next = GetNextDlgTabItem(self.window, focused, shift as i32);
                    if !next.is_null() { SetFocus(next); return true; }
                }
            }
            if key == 0x5D || (shift && key == 0x79) { // Context menu / Shift+F10
                let focused = unsafe { GetFocus() };
                if self.controls.tabs.contains(&focused) {
                    self.tab_menu(focused, -1);
                    return true;
                }
            }
            return false;
        }
        match key {
            0x4C => self.focus_address(), // L
            0x54 if shift => { self.open_page(Page::Browser); self.send(Command::ReopenTab); } // T
            0x54 => self.command(NEW_TAB),
            0x57 => self.command(CLOSE_TAB), // W
            0x48 => self.command(pages::HISTORY), // H
            0x44 => self.command(pages::BOOKMARK_CURRENT), // D
            0x42 if shift => self.command(pages::BOOKMARKS), // Shift+B
            0x52 => self.command(RELOAD), // R
            n if n == VK_TAB as u32 => self.send(Command::ServoCycleTab(shift)),
            n @ 0x31..=0x38 => self.activate((n - 0x31) as usize),
            _ => return false,
        }
        true
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_DRAWITEM if lparam != 0 => {
            if crate::button_style::draw(&*(lparam as *const DRAWITEMSTRUCT)) { 1 }
            else { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
            let mut brush = 0;
            with_ui(|ui| {
                brush = ui.theme.control_color(wparam as HDC,
                    matches!(message, WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX));
            });
            if brush != 0 { brush } else { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_ERASEBKGND => {
            let mut painted = false;
            with_ui(|ui| {
                let mut rect = RECT::default();
                if GetClientRect(hwnd, &mut rect) != 0 {
                    ui.theme.erase(wparam as HDC, &rect);
                    painted = true;
                }
            });
            if painted { 1 } else { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        WM_SYSCOLORCHANGE => {
            with_ui(|ui| {
                if ui.store.settings().theme == "system" { let _ = ui.apply_appearance(); }
            });
            0
        }
        WM_CONTEXTMENU => {
            let source = wparam as HWND;
            with_ui(|ui| ui.tab_menu(source, lparam));
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = (wparam >> 16) & 0xffff;
            if notification == BN_CLICKED as usize {
                with_ui(|ui| ui.command(id));
            } else if id == pages::LIBRARY_LIST && notification == 2 { // LBN_DBLCLK
                with_ui(|ui| ui.command(pages::LIBRARY_OPEN));
            }
            0
        }
        WM_SIZE => { with_ui(|ui| ui.layout(false)); 0 }
        WM_TIMER if wparam == TIMER_ID => {
            crate::button_style::update_hover(hwnd);
            with_ui(Ui::drain_events);
            0
        }
        WM_GETMINMAXINFO => {
            if !((lparam as *mut MINMAXINFO).is_null()) {
                let info = &mut *(lparam as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96);
                info.ptMinTrackSize.x = (740 * dpi / 96) as i32;
                info.ptMinTrackSize.y = (580 * dpi / 96) as i32;
            }
            0
        }
        WM_DPICHANGED => {
            let rect = &*(lparam as *const RECT);
            SetWindowPos(hwnd, null_mut(), rect.left, rect.top,
                rect.right - rect.left, rect.bottom - rect.top, SWP_NOZORDER | SWP_NOACTIVATE);
            with_ui(|ui| ui.layout(true));
            0
        }
        WM_CLOSE => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_ID);
            with_ui(|ui| { let _ = ui.commands.send(Command::Shutdown); });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn system_locale() -> String {
    let mut buffer = [0u16; 85];
    let count = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    if count <= 1 { return "en".into(); }
    String::from_utf16_lossy(&buffer[..((count-1) as usize).min(buffer.len())])
}

fn profile(private_mode: bool) -> Result<BrowserDataStore, String> {
    if private_mode { return Ok(BrowserDataStore::private()); }
    let appdata = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?;
    // Do not race writes from the current Tauri shell during migration.
    let path = PathBuf::from(appdata).join("com.novabrowser.desktop")
        .join("native-preview-browser-data.json");
    BrowserDataStore::load_exclusive(path)
}

pub(crate) fn show_error(message: &str) {
    unsafe { MessageBoxW(null_mut(), wide(message).as_ptr(), wide("NovaBrowser").as_ptr(), MB_OK | MB_ICONERROR); }
}

pub(crate) fn run() -> Result<(), String> {
    let private_mode = std::env::args().any(|arg| arg == "--private");
    let browser_data = Arc::new(profile(private_mode)?);
    let settings = browser_data.settings();
    let theme = Theme::new(&settings.theme)?;
    let locale = Language::resolve(&settings.language, &system_locale());
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        if instance.is_null() { return Err(os_error("GetModuleHandleW")); }
        let class = wide("NovaBrowserNativeShell");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 { return Err(os_error("RegisterClassW")); }
        let window = CreateWindowExW(0, class.as_ptr(), wide("NovaBrowser — Native preview").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 1280, 820,
            null_mut(), null_mut(), instance, null_mut());
        if window.is_null() { return Err(os_error("CreateWindowExW")); }
        let controls = match Controls::create(window, instance) {
            Ok(value) => value,
            Err(error) => { DestroyWindow(window); return Err(error); }
        };
        let pages = match Pages::create(window, instance) {
            Ok(value) => value,
            Err(error) => { DestroyWindow(window); return Err(error); }
        };
        let (commands, receiver) = mpsc::channel();
        let (events, event_receiver) = mpsc::channel();
        let renderer = match servo_embed::start(window as isize, commands.clone(), private_mode) {
            Ok(renderer) => renderer,
            Err(error) => { DestroyWindow(window); return Err(error); }
        };
        let host = NativeHost { commands: commands.clone(), events, renderer: renderer.clone() };
        let store = browser_data.clone();
        let worker = match std::thread::Builder::new().name("nova-engine".into()).stack_size(8 * 1024 * 1024)
            .spawn(move || crate::browser_runtime::engine_thread(host, browser_data, receiver)) {
            Ok(worker) => worker,
            Err(error) => { DestroyWindow(window); return Err(error.to_string()); }
        };
        UI.with(|slot| *slot.borrow_mut() = Some(Ui {
            window, controls, pages, store, locale, theme, model: Model::default(), commands: commands.clone(),
            events: event_receiver, renderer: renderer.clone(), last_layout: None, private_mode,
        }));
        let timer = SetTimer(window, TIMER_ID, 25, None);
        if timer == 0 {
            let error = os_error("SetTimer");
            DestroyWindow(window);
            let _ = commands.send(Command::Shutdown);
            let _ = worker.join();
            UI.with(|slot| { slot.borrow_mut().take(); });
            return Err(error);
        }
        with_ui(|ui| { let _ = ui.apply_appearance(); ui.refresh(true); ui.layout(true); });
        ShowWindow(window, SW_SHOW);
        with_ui(|ui| ui.focus_address());
        let _ = commands.send(Command::FrontendReady);
        let mut message = MSG::default();
        let result = loop {
            let status = GetMessageW(&mut message, null_mut(), 0, 0);
            if status == -1 { break Err(os_error("GetMessageW")); }
            if status == 0 { break Ok(()); }
            let mut handled = false;
            if message.message == WM_KEYDOWN {
                with_ui(|ui| handled = ui.keyboard(message.wParam as u32));
            }
            if !handled {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        };
        let _ = commands.send(Command::Shutdown);
        let _ = worker.join();
        let _ = renderer.send(Control::Shutdown);
        UI.with(|slot| { slot.borrow_mut().take(); });
        result
    }
}
