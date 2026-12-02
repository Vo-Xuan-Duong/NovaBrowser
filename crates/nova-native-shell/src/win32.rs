//! Native Windows chrome. All HWND operations stay on the UI thread.
use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::{mpsc, Arc};
use serde::Serialize;
use serde_json::Value;
use windows_sys::Win32::Foundation::{HWND, HINSTANCE, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, GetSysColorBrush, COLOR_WINDOW, DEFAULT_GUI_FONT};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_RETURN, VK_SHIFT, VK_TAB};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::model::Model;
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
const CHROME_HEIGHT: f64 = 108.0;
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

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|c| *c != 0).chain(std::iter::once(0)).collect()
}

fn os_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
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
        unsafe fn child(parent: HWND, instance: HINSTANCE, class: &str, title: &str,
            id: u16, style: u32, ex: u32) -> Result<HWND, String> {
            let hwnd = CreateWindowExW(ex, wide(class).as_ptr(), wide(title).as_ptr(),
                WS_CHILD | style, 0, 0, 1, 1, parent, id as usize as HMENU,
                instance, null_mut());
            if hwnd.is_null() { return Err(os_error("CreateWindowExW (control)")); }
            SendMessageW(hwnd, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT as i32) as WPARAM, 1);
            Ok(hwnd)
        }
        let button = |title, id| child(parent, instance, "BUTTON", title, id,
            WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32, 0);
        let mut tabs = Vec::with_capacity(MAX_TABS);
        for index in 0..MAX_TABS {
            let tab = button("", TAB_BASE + index as u16)?;
            ShowWindow(tab, SW_HIDE);
            tabs.push(tab);
        }
        let address = child(parent, instance, "EDIT", "", ADDRESS,
            WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, WS_EX_CLIENTEDGE)?;
        SendMessageW(address, EM_LIMITTEXT, 4096, 0);
        Ok(Self {
            tabs,
            new_tab: button("+", NEW_TAB)?,
            close_tab: button("Close tab", CLOSE_TAB)?,
            back: button("Back", BACK)?,
            forward: button("Forward", FORWARD)?,
            reload: button("Reload", RELOAD)?,
            home: button("Home", HOME)?,
            address,
            go: button("Go", GO)?,
            status: child(parent, instance, "STATIC", "Starting Servo…", 0,
                WS_VISIBLE | SS_LEFT as u32, 0)?,
            welcome: child(parent, instance, "STATIC",
                "NovaBrowser • Native preview\r\nEnter a URL or search term above.\r\nCtrl+L: address · Ctrl+T: new tab · Ctrl+Shift+T: reopen tab\r\nSettings and data management remain in the compatibility shell.",
                0, WS_VISIBLE | SS_CENTER as u32, 0)?,
        })
    }
}

struct Ui {
    window: HWND,
    controls: Controls,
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
        self.send(Command::Navigate(raw));
    }

    fn focus_address(&self) {
        unsafe {
            SetFocus(self.controls.address);
            SendMessageW(self.controls.address, EM_SETSEL, 0, -1);
        }
    }

    fn command(&mut self, id: u16) {
        match id {
            NEW_TAB => self.send(Command::NewTab),
            CLOSE_TAB => self.close_tab(),
            BACK => self.send(Command::Back),
            FORWARD => self.send(Command::Forward),
            RELOAD => self.send(Command::Reload),
            HOME => self.send(Command::Navigate("nova://home".into())),
            GO => self.navigate(),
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
                replace_address |= old_id.as_deref() != self.model.active().map(|tab| tab.id.as_str());
            }
        }
        if changed {
            self.refresh(replace_address);
            self.layout(force_layout);
        }
    }

    fn refresh(&self, replace_address: bool) {
        unsafe {
            for (index, hwnd) in self.controls.tabs.iter().enumerate() {
                if let Some(tab) = self.model.tabs.get(index) {
                    let title: String = tab.title.chars().take(32).collect();
                    let marker = if tab.active { "● " } else if tab.sleeping { "◌ " } else { "" };
                    SetWindowTextW(*hwnd, wide(&format!("{marker}{title}")).as_ptr());
                    ShowWindow(*hwnd, SW_SHOWNA);
                } else {
                    ShowWindow(*hwnd, SW_HIDE);
                }
            }
            EnableWindow(self.controls.new_tab, (self.model.tabs.len() < MAX_TABS) as i32);
            EnableWindow(self.controls.close_tab, self.model.active().is_some_and(|tab| tab.closable) as i32);
            EnableWindow(self.controls.back, self.model.can_back as i32);
            EnableWindow(self.controls.forward, self.model.can_forward as i32);
            if replace_address || GetFocus() != self.controls.address {
                SetWindowTextW(self.controls.address, wide(&self.model.address).as_ptr());
            }
            SetWindowTextW(self.controls.status, wide(&self.model.status).as_ptr());
            let title = self.model.active().map(|tab| tab.title.chars().take(100).collect::<String>())
                .unwrap_or_else(|| "NovaBrowser".into());
            let mode = if self.private_mode { "Private native preview" } else { "Native preview" };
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
            let page_visible = self.model.show_page() && IsIconic(self.window) == 0 && self.renderer.is_running();
            let Ok(layout) = SurfaceLayout::from_css_boundary(width, height, scale, CHROME_HEIGHT, page_visible) else { return; };
            let px = |n: f64| (n * scale).round() as i32;
            let w = width as i32;
            let margin = px(6.0);
            let gap = px(4.0);
            let tab_row = px(30.0);
            let close_w = px(84.0);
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
            for (hwnd, logical_width) in [(self.controls.back, 55.0), (self.controls.forward, 65.0),
                (self.controls.reload, 62.0), (self.controls.home, 58.0)] {
                let bw = px(logical_width);
                MoveWindow(hwnd, x, y, bw, h, 1);
                x += bw + gap;
            }
            let go_w = px(48.0);
            let address_w = (w - x - go_w - margin - gap).max(1);
            MoveWindow(self.controls.address, x, y, address_w, h, 1);
            MoveWindow(self.controls.go, x + address_w + gap, y, go_w, h, 1);
            MoveWindow(self.controls.status, margin, px(80.0), (w - 2 * margin).max(1), px(22.0), 1);
            MoveWindow(self.controls.welcome, margin, px(146.0), (w - 2 * margin).max(1), px(120.0), 1);
            ShowWindow(self.controls.welcome, if layout.show_page { SW_HIDE } else { SW_SHOWNA });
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

    fn keyboard(&mut self, key: u32) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        if key == VK_RETURN as u32 && unsafe { GetFocus() } == self.controls.address {
            self.navigate();
            return true;
        }
        if !ctrl { return false; }
        match key {
            0x4C => self.focus_address(), // L
            0x54 if shift => self.send(Command::ReopenTab), // T
            0x54 => self.send(Command::NewTab),
            0x57 => self.close_tab(), // W
            0x52 => self.send(Command::Reload), // R
            n if n == VK_TAB as u32 => self.send(Command::ServoCycleTab(shift)),
            n @ 0x31..=0x38 => self.activate((n - 0x31) as usize),
            _ => return false,
        }
        true
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND => {
            if (wparam >> 16) & 0xffff == BN_CLICKED as usize {
                with_ui(|ui| ui.command((wparam & 0xffff) as u16));
            }
            0
        }
        WM_SIZE => { with_ui(|ui| ui.layout(false)); 0 }
        WM_TIMER if wparam == TIMER_ID => { with_ui(Ui::drain_events); 0 }
        WM_GETMINMAXINFO => {
            if !((lparam as *mut MINMAXINFO).is_null()) {
                let info = &mut *(lparam as *mut MINMAXINFO);
                let dpi = GetDpiForWindow(hwnd).max(96);
                info.ptMinTrackSize.x = (740 * dpi / 96) as i32;
                info.ptMinTrackSize.y = (440 * dpi / 96) as i32;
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

fn profile(private_mode: bool) -> Result<BrowserDataStore, String> {
    if private_mode { return Ok(BrowserDataStore::private()); }
    let appdata = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?;
    // Do not race writes from the current Tauri shell during migration.
    let path = PathBuf::from(appdata).join("com.novabrowser.desktop")
        .join("native-preview-browser-data.json");
    Ok(BrowserDataStore::load(path))
}

pub(crate) fn show_error(message: &str) {
    unsafe { MessageBoxW(null_mut(), wide(message).as_ptr(), wide("NovaBrowser").as_ptr(), MB_OK | MB_ICONERROR); }
}

pub(crate) fn run() -> Result<(), String> {
    let private_mode = std::env::args().any(|arg| arg == "--private");
    let browser_data = Arc::new(profile(private_mode)?);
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
        let (commands, receiver) = mpsc::channel();
        let (events, event_receiver) = mpsc::channel();
        let renderer = match servo_embed::start(window as isize, commands.clone(), private_mode) {
            Ok(renderer) => renderer,
            Err(error) => { DestroyWindow(window); return Err(error); }
        };
        let host = NativeHost { commands: commands.clone(), events, renderer: renderer.clone() };
        let worker = match std::thread::Builder::new().name("nova-engine".into()).stack_size(8 * 1024 * 1024)
            .spawn(move || crate::browser_runtime::engine_thread(host, browser_data, receiver)) {
            Ok(worker) => worker,
            Err(error) => { DestroyWindow(window); return Err(error.to_string()); }
        };
        UI.with(|slot| *slot.borrow_mut() = Some(Ui {
            window, controls, model: Model::default(), commands: commands.clone(),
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
        ShowWindow(window, SW_SHOW);
        with_ui(|ui| { ui.refresh(true); ui.layout(true); ui.focus_address(); });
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
