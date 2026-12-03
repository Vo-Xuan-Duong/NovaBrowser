//! Servo render-only process, attached to NovaBrowser's native HWND.
//! This intentionally uses an independent Cargo workspace and Cargo.lock:
//! Servo/SpiderMonkey and the legacy Obscura/V8 dependency trees cannot
//! resolve their incompatible ICU native bindings in a single lockfile.
//! The website engine owns no NovaBrowser chrome, profile or Settings.

use std::collections::{HashMap, VecDeque};
use std::cell::RefCell;
use std::num::NonZeroIsize;
use std::rc::Rc;
use std::io::{self, Write};
#[path = "../../../crates/nova-desktop/src/ipc_line.rs"]
mod ipc_line;
use ipc_line::{read_frame, Frame, MAX_PAYLOAD};
use serde::Deserialize;
use serde_json::json;

#[cfg(not(target_os = "windows"))]
compile_error!("The native Servo child-window helper currently supports Windows only.");

use servo::{
    CompositionEvent, CompositionState, ImeEvent, InputEvent, Key, KeyState, KeyboardEvent, MouseButton, NavigationRequest,
    MouseButtonAction, MouseButtonEvent, MouseMoveEvent, RenderingContext,
    Servo, ServoBuilder, WebView, WebViewBuilder, WheelDelta, WheelEvent,
    WheelMode, WindowRenderingContext,
};
use embedder_traits::EventLoopWaker;
use url::Url;
use webrender_api::units::DevicePoint;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton as WinitButton, MouseScrollDelta, Ime, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WinitKey, KeyCode, ModifiersState, PhysicalKey};
use winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawWindowHandle, Win32WindowHandle,
};
use winit::window::Window;

/// Only messages received from the trusted NovaBrowser parent pipe.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Control {
    Navigate { tab: String, url: String },
    Select { tab: String },
    Close { tab: String },
    Back { tab: String },
    Forward { tab: String },
    Reload { tab: String },
    Zoom { tab: String, percent: u16 },
    Find { tab: String, request: u32, query: String, index: i32 },
    Layout { top: u32, width: u32, height: u32, visible: bool },
    ResourceBlocking { enabled: bool, extra_domains: String },
    SiteData { request_id: String, action: String, site: Option<String>, offset: usize },
    Console { request_id: String, tab: String, action: String },
    Shutdown,
}

fn emit(event: serde_json::Value) {
    // Distinct prefix distinguishes protocol events from engine log messages.
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "NOVA\t{event}");
    let _ = stdout.flush();
}

fn main() {
    // Match the Servo upstream minimal embedder: choose the rustls provider
    // before initializing networking and the WebView engine.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut args = std::env::args().skip(1);
    let parent = match (args.next().as_deref(), args.next()) {
        (Some("--parent-hwnd"), Some(value)) => value.parse::<isize>().unwrap_or(0),
        _ => 0,
    };
    if parent == 0 {
        emit(json!({"event":"fatal","message":"Invalid or missing native parent HWND"}));
        std::process::exit(2);
    }
    let event_loop = match EventLoop::<Event>::with_user_event().build() {
        Ok(loop_) => loop_,
        Err(error) => {
            emit(json!({"event":"fatal","message":format!("winit event loop: {error}")}));
            std::process::exit(3);
        }
    };
    let proxy = event_loop.create_proxy();
    let input_proxy = proxy.clone();
    // Blocking stdin is read on a separate thread; all Servo handles stay on
    // the native event loop main thread.
    std::thread::spawn(move || {
        let stdin = io::stdin();
        let mut reader = stdin.lock();
        while let Ok(Some(frame)) = read_frame(&mut reader, MAX_PAYLOAD) {
            let Frame::Data(line) = frame else { continue };
            match serde_json::from_slice::<Control>(&line) {
                Ok(command) => {
                    if input_proxy.send_event(Event::Control(command)).is_err() {
                        break;
                    }
                }
                Err(error) => eprintln!("Invalid NovaBrowser renderer command: {error}"),
            }
        }
        let _ = input_proxy.send_event(Event::Control(Control::Shutdown));
    });
    let private_mode = args.any(|arg| arg == "--private");
    let mut app = Embedder { parent, proxy, state: None, private_mode };
    if let Err(error) = event_loop.run_app(&mut app) {
        emit(json!({"event":"fatal","message":format!("Servo event loop: {error}")}));
    }
}

#[derive(Debug)]
enum Event {
    Wake,
    Control(Control),
}

#[derive(Clone)]
struct Wake(EventLoopProxy<Event>);
impl EventLoopWaker for Wake {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        let _ = self.0.send_event(Event::Wake);
    }
}

fn allowed_web_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= 4096
}

// A small, opt-in domain filter; no regex engine or downloaded filter database.
const TRACKER_DOMAINS: &[&str] = &[
    "doubleclick.net", "googlesyndication.com", "google-analytics.com",
    "adnxs.com", "scorecardresearch.com",
];

#[derive(Default)]
struct ResourceBlocking {
    enabled: bool,
    domains: Vec<String>,
}
impl ResourceBlocking {
    fn configure(&mut self, enabled: bool, extra: &str) {
        self.enabled = enabled;
        self.domains = TRACKER_DOMAINS.iter().map(|s| (*s).to_owned()).collect();
        for token in extra.split(|c: char| c.is_whitespace() || c == ',').take(128) {
            let token = token.trim_end_matches('.').to_ascii_lowercase();
            if token.len() > 253 || !token.contains('.') ||
                !token.split('.').all(|part| !part.is_empty() && part.len() <= 63 &&
                    !part.starts_with('-') && !part.ends_with('-') &&
                    part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
                continue;
            }
            if !self.domains.contains(&token) { self.domains.push(token); }
        }
    }
    fn blocks(&self, url: &Url, main_frame: bool) -> bool {
        if !self.enabled || main_frame || !matches!(url.scheme(), "http" | "https") {
            return false;
        }
        let Some(host) = url.host_str() else { return false };
        let host = host.trim_end_matches('.');
        self.domains.iter().any(|domain| {
            host == domain.as_str() ||
                host.strip_suffix(domain.as_str()).is_some_and(|prefix| prefix.ends_with('.'))
        })
    }
}

// Keep one explicit capture target per renderer, with a hard memory and IPC limit.
const CONSOLE_LIMIT: usize = 60;
const CONSOLE_MESSAGE_BYTES: usize = 256;
#[derive(Default)]
struct ConsoleCapture {
    tab: Option<String>,
    enabled: bool,
    entries: VecDeque<serde_json::Value>,
    dropped: u64,
}
impl ConsoleCapture {
    fn reset(&mut self) {
        self.tab = None;
        self.enabled = false;
        self.entries.clear();
        self.dropped = 0;
    }
    fn push(&mut self, tab: &str, level: servo::ConsoleLogLevel, message: &str) {
        if !self.enabled || self.tab.as_deref() != Some(tab) { return; }
        let mut safe = String::new();
        for ch in message.chars() {
            let ch = if ch.is_control() { ' ' } else { ch };
            if safe.len() + ch.len_utf8() > CONSOLE_MESSAGE_BYTES { break; }
            safe.push(ch);
        }
        if self.entries.len() >= CONSOLE_LIMIT {
            self.entries.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.entries.push_back(json!({"level":level,"message":safe}));
    }
}

struct Delegate {
    window: Rc<Window>,
    tab: String,
    resource_blocking: Rc<RefCell<ResourceBlocking>>,
    console: Rc<RefCell<ConsoleCapture>>,
}

impl servo::WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, _view: WebView) {
        self.window.request_redraw();
    }
    fn notify_url_changed(&self, _view: WebView, url: Url) {
        emit(json!({"event":"location","tab":self.tab,"url":url.to_string()}));
    }
    fn notify_page_title_changed(&self, _view: WebView, title: Option<String>) {
        emit(json!({"event":"title","tab":self.tab,"title":title.unwrap_or_default()}));
    }
    fn notify_history_changed(&self, _view: WebView, entries: Vec<Url>, current: usize) {
        emit(json!({"event":"history","tab":self.tab,
            "back":current > 0,"forward":current + 1 < entries.len()}));
    }
    fn notify_crashed(&self, _view: WebView, reason: String, _: Option<String>) {
        emit(json!({"event":"error","tab":self.tab,"message":reason}));
    }

    fn show_console_message(&self, _view: WebView, level: servo::ConsoleLogLevel, message: String) {
        self.console.borrow_mut().push(&self.tab, level, &message);
    }

    fn load_web_resource(&self, _view: WebView, load: servo::WebResourceLoad) {
        let request = load.request();
        let url = request.url.as_url();
        if self.resource_blocking.borrow().blocks(url, request.is_for_main_frame) {
            let response = servo::WebResourceResponse::new(url.clone());
            load.intercept(response).cancel();
        }
        // Dropping an unhandled load resumes Servo's normal network request.
    }

    fn request_permission(&self, _view: WebView, request: servo::PermissionRequest) {
        // Until the trusted chrome can present and resolve permission prompts,
        // never silently grant a website access to a protected feature.
        request.deny();
        emit(json!({"event":"permission_denied","tab":self.tab}));
    }

    fn request_navigation(&self, _view: WebView, request: NavigationRequest) {
        // A remote document must not navigate its view to privileged local
        // schemes. In particular, file:// must never become a browser tab.
        if allowed_web_url(&request.url)
            || request.url.as_str() == "about:blank"
        {
            request.allow();
        } else {
            request.deny();
        }
    }
}

struct State {
    window: Rc<Window>,
    context: Rc<WindowRenderingContext>,
    engine: Servo,
    pages: HashMap<String, WebView>,
    active: Option<String>,
    visible: bool,
    cursor: DevicePoint,
    modifiers: ModifiersState,
    composition_active: bool,
    resource_blocking: Rc<RefCell<ResourceBlocking>>,
    console: Rc<RefCell<ConsoleCapture>>,
}

impl State {
    fn active_page(&self) -> Option<&WebView> {
        self.active.as_ref().and_then(|id| self.pages.get(id))
    }

    fn show_active(&self) {
        for (id, page) in &self.pages {
            if self.visible && self.active.as_ref() == Some(id) {
                page.resize(self.window.inner_size());
                page.show();
            } else {
                page.hide();
            }
        }
        self.window.set_visible(self.visible && self.active_page().is_some());
        if self.visible && self.active_page().is_some() { self.window.request_redraw(); }
    }

    fn console_command(&self, request_id: String, tab: String, action: String) {
        if request_id.is_empty() || request_id.len() > 128 { return; }
        let mut capture = self.console.borrow_mut();
        let result = if !self.pages.contains_key(&tab) {
            json!({"ok":false,"error":"No live website in this tab"})
        } else {
            match action.as_str() {
                "start" => {
                    if capture.tab.as_deref() != Some(tab.as_str()) { capture.reset(); }
                    capture.tab = Some(tab.clone());
                    capture.enabled = true;
                }
                "stop" if capture.tab.as_deref() == Some(tab.as_str()) => capture.enabled = false,
                "clear" if capture.tab.as_deref() == Some(tab.as_str()) => {
                    capture.entries.clear();
                    capture.dropped = 0;
                }
                _ => {}
            }
            let same_tab = capture.tab.as_deref() == Some(tab.as_str());
            json!({"ok":true,"enabled":same_tab && capture.enabled,
                "entries":if same_tab { capture.entries.iter().cloned().collect::<Vec<_>>() } else { Vec::new() },
                "dropped":if same_tab { capture.dropped } else { 0 }})
        };
        emit(json!({"event":"console_result","request_id":request_id,"tab":tab,"action":action,"result":result}));
    }

    fn site_data(&self, request_id: String, action: String, site: Option<String>, offset: usize) {
        if request_id.is_empty() || request_id.len() > 128 { return; }
        let manager = self.engine.site_data_manager();
        let types = servo::StorageType::Cookies | servo::StorageType::Local | servo::StorageType::Session;
        let result = match action.as_str() {
            "list" => {
                let sites = manager.site_data(types);
                let total = sites.len();
                let entries: Vec<_> = sites.iter().skip(offset).take(100).map(|site| {
                    let flags = site.storage_types();
                    json!({"name":site.name(),
                        "cookies":flags.contains(servo::StorageType::Cookies),
                        "local":flags.contains(servo::StorageType::Local),
                        "session":flags.contains(servo::StorageType::Session)})
                }).collect();
                json!({"ok":true,"entries":entries,"total":total,"offset":offset})
            }
            "clear_site" => {
                if let Some(site) = site.filter(|s| !s.is_empty() && s.len() <= 253) {
                    // Accept only a site returned by the engine's own registry.
                    if manager.site_data(types).iter().any(|entry| entry.name() == site) {
                        manager.clear_site_data(&[site.as_str()], types);
                        json!({"ok":true})
                    } else {
                        json!({"ok":false,"error":"Site data not found"})
                    }
                } else {
                    json!({"ok":false,"error":"Invalid site"})
                }
            }
            "clear_cookies" => {
                // Synchronous API waits for both cookie stores to respond.
                manager.clear_cookies(None);
                json!({"ok":true})
            }
            "clear_session_cookies" => {
                manager.clear_session_cookies(None);
                json!({"ok":true})
            }
            "clear_cache" => {
                self.engine.network_manager().clear_cache();
                json!({"ok":true})
            }
            _ => json!({"ok":false,"error":"Unknown site data operation"}),
        };
        emit(json!({"event":"site_data_result","request_id":request_id,"action":action,"result":result}));
    }

    fn control(&mut self, control: Control) -> bool {
        match control {
            Control::Navigate { tab, url } => {
                let url = match Url::parse(&url) {
                    Ok(url) if allowed_web_url(&url) => url,
                    _ => {
                        emit(json!({"event":"error","tab":tab,
                            "message":"Blocked or invalid website URL"}));
                        return false;
                    }
                };
                if let Some(page) = self.pages.get(&tab) {
                    page.load(url);
                } else {
                    let delegate = Rc::new(Delegate {
                        window: self.window.clone(),
                        tab: tab.clone(),
                        resource_blocking: self.resource_blocking.clone(),
                        console: self.console.clone(),
                     });
                    let page = WebViewBuilder::new(&self.engine, self.context.clone())
                        .url(url)
                        .hidpi_scale_factor(euclid::Scale::new(self.window.scale_factor() as f32))
                        .delegate(delegate)
                        .build();
                    page.resize(self.window.inner_size());
                    self.pages.insert(tab.clone(), page);
                }
                self.active = Some(tab);
                self.show_active();
            }
            Control::Select { tab } => {
                self.active = self.pages.contains_key(&tab).then_some(tab);
                self.show_active();
            }
            Control::Close { tab } => {
                self.pages.remove(&tab);
                if self.console.borrow().tab.as_deref() == Some(tab.as_str()) {
                    self.console.borrow_mut().reset();
                }
                if self.active.as_ref() == Some(&tab) {
                    self.active = None;
                }
                self.show_active();
            }
            Control::Back { tab } => {
                if let Some(page) = self.pages.get(&tab) { page.go_back(1); }
            }
            Control::Forward { tab } => {
                if let Some(page) = self.pages.get(&tab) { page.go_forward(1); }
            }
            Control::Reload { tab } => {
                if let Some(page) = self.pages.get(&tab) { page.reload(); }
            }
            Control::Zoom { tab, percent } => {
                if let Some(page) = self.pages.get(&tab).filter(|_| (75..=200).contains(&percent)) {
                    page.set_page_zoom(f32::from(percent) / 100.0);
                }
            }
            Control::Find { tab, request, query, index } => {
                if query.len() > 512 { return false; }
                if let Some(page) = self.pages.get(&tab) {
                    let query = serde_json::to_string(&query).expect("serializing a string");
                    let source = include_str!("../../../crates/nova-desktop/src/page_find.js").trim();
                    page.evaluate_javascript(format!("JSON.stringify(({source})({query}, {index}))"), move |result| {
                        let values = match result {
                            Ok(embedder_traits::JSValue::String(value)) => serde_json::from_str::<[u16; 2]>(&value).unwrap_or([0, 0]),
                            _ => [0, 0],
                        };
                        emit(json!({"event":"find_result","tab":tab,"request":request,"result":values}));
                    });
                }
            }
            Control::Layout { top, width, height, visible } => {
                self.window.set_outer_position(PhysicalPosition::new(0, top as i32));
                let size = PhysicalSize::new(width.max(1), height.max(1));
                let _ = self.window.request_inner_size(size);
                // All WebViews share one rendering context. Resizing one
                // active view updates the context used by every tab.
                if let Some(page) = self.active_page() { page.resize(size); }
                self.visible = visible;
                self.show_active();
            }
            Control::ResourceBlocking { enabled, extra_domains } => {
                self.resource_blocking.borrow_mut().configure(enabled, &extra_domains);
            }
            Control::SiteData { request_id, action, site, offset } => {
                self.site_data(request_id, action, site, offset);
            }
            Control::Console { request_id, tab, action } => self.console_command(request_id, tab, action),
            Control::Shutdown => return true,
        }
        self.engine.spin_event_loop();
        false
    }

    fn input(&self, event: InputEvent) {
        if self.visible {
            if let Some(page) = self.active_page() {
                page.notify_input_event(event);
            }
        }
    }
}

struct Embedder {
    parent: isize,
    private_mode: bool,
    proxy: EventLoopProxy<Event>,
    state: Option<State>,
}

impl Embedder {
    fn fail_start(&mut self, error: String) {
        emit(json!({"event":"fatal","message":error}));
    }
}

impl ApplicationHandler<Event> for Embedder {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_some() { return; }
        let Some(hwnd) = NonZeroIsize::new(self.parent) else {
            self.fail_start("Missing native NovaBrowser parent HWND".into());
            event_loop.exit();
            return;
        };
        let parent = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        let attrs = Window::default_attributes()
            .with_title("NovaBrowser page")
            .with_decorations(false)
            .with_visible(false)
            .with_position(PhysicalPosition::new(0, 120))
            .with_inner_size(PhysicalSize::new(1100, 650));
        // SAFETY: the trusted NovaBrowser parent process provides a live
        // HWND and keeps it alive until this helper receives Shutdown.
        // Windows permits cross-process native child windows, subject to
        // DPI-awareness restrictions verified during local integration.
        let attrs = unsafe { attrs.with_parent_window(Some(parent)) };
        let window = match event_loop.create_window(attrs) {
            Ok(window) => Rc::new(window),
            Err(error) => {
                self.fail_start(format!("Servo child HWND creation failed: {error}"));
                event_loop.exit();
                return;
            }
        };
        let Ok(display) = event_loop.display_handle() else {
            self.fail_start("Servo display handle is unavailable".into());
            event_loop.exit();
            return;
        };
        let Ok(handle) = window.window_handle() else {
            self.fail_start("Servo child window handle is unavailable".into());
            event_loop.exit();
            return;
        };
        let context = match WindowRenderingContext::new(display, handle, window.inner_size()) {
            Ok(context) => Rc::new(context),
            Err(error) => {
                self.fail_start(format!("Servo graphics context failed: {error:?}"));
                event_loop.exit();
                return;
            }
        };
        let _ = context.make_current();
        let mut builder = ServoBuilder::default()
            .event_loop_waker(Box::new(Wake(self.proxy.clone())));
        if self.private_mode {
            builder = builder.opts(servo::Opts {
                temporary_storage: true,
                config_dir: None,
                ..servo::Opts::default()
            });
        }
        let engine = builder.build();
        self.state = Some(State {
            window, context, engine,
            pages: HashMap::new(), active: None, visible: false,
            cursor: DevicePoint::new(0.0, 0.0),
            modifiers: ModifiersState::empty(),
            composition_active: false,
            resource_blocking: Rc::new(RefCell::new(ResourceBlocking::default())),
            console: Rc::new(RefCell::new(ConsoleCapture::default())),
        });
        emit(json!({"event":"ready","private_mode":self.private_mode}));
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Event) {
        let Some(state) = self.state.as_mut() else { return; };
        match event {
            Event::Wake => state.engine.spin_event_loop(),
            Event::Control(control) => {
                if state.control(control) {
                    state.pages.clear();
                    self.state = None;
                    event_loop.exit();
                }
            }
        }
    }

    fn window_event(
        &mut self, _event_loop: &ActiveEventLoop,
        _window: winit::window::WindowId, event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else { return; };
        match event {
            WindowEvent::CloseRequested => state.window.set_visible(false),
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    if let Some(page) = state.active_page() { page.resize(size); }
                }
            }
            WindowEvent::RedrawRequested => {
                if state.visible {
                    if let Some(page) = state.active_page() {
                        page.paint();
                        state.context.present();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor = DevicePoint::new(position.x as f32, position.y as f32);
                state.input(InputEvent::MouseMove(MouseMoveEvent::new(state.cursor.into())));
            }
            WindowEvent::MouseInput { state: pressed, button, .. } => {
                if button == WinitButton::Middle || (button == WinitButton::Left && state.modifiers.control_key()) {
                    if pressed == ElementState::Released && state.visible {
                        if let Some(page) = state.active_page() {
                            let scale = page.device_pixels_per_css_pixel().get();
                            let x = state.cursor.x / scale;
                            let y = state.cursor.y / scale;
                            let script = format!("document.elementFromPoint({x}, {y})?.closest('a[href]')?.href");
                            page.evaluate_javascript(script, |result| {
                                if let Ok(embedder_traits::JSValue::String(url)) = result {
                                    if Url::parse(&url).ok().is_some_and(|url| allowed_web_url(&url)) {
                                        emit(json!({"event":"open_link","url":url}));
                                    }
                                }
                            });
                        }
                    }
                    return;
                }
                let button = match button {
                    WinitButton::Left => MouseButton::Primary,
                    WinitButton::Right => MouseButton::Secondary,
                    WinitButton::Middle => MouseButton::Auxiliary,
                    WinitButton::Back => MouseButton::Back,
                    WinitButton::Forward => MouseButton::Forward,
                    WinitButton::Other(n) => MouseButton::Other(n),
                };
                let action = if pressed == ElementState::Pressed {
                    MouseButtonAction::Down
                } else { MouseButtonAction::Up };
                state.input(InputEvent::MouseButton(MouseButtonEvent::new(
                    action, button, state.cursor.into(),
                )));
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y, mode) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        ((x * 76.0) as f64, (y * 76.0) as f64, WheelMode::DeltaLine)
                    }
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y, WheelMode::DeltaPixel),
                };
                state.input(InputEvent::Wheel(WheelEvent::new(
                    WheelDelta { x, y, z: 0.0, mode },
                    state.cursor.into(),
                )));
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers = modifiers.state();
            }
            WindowEvent::Ime(ime) => {
                if !state.visible || state.active_page().is_none() { return; }
                let (kind, data) = match ime {
                    Ime::Preedit(text, _) => (CompositionState::Update, text),
                    Ime::Commit(text) => (CompositionState::End, text),
                    Ime::Disabled => {
                        if state.composition_active {
                            state.input(InputEvent::Ime(ImeEvent::Composition(CompositionEvent {
                                state: CompositionState::End, data: String::new(),
                            })));
                            state.composition_active = false;
                        }
                        state.input(InputEvent::Ime(ImeEvent::Dismissed));
                        return;
                    }
                    Ime::Enabled => return,
                };
                if !state.composition_active {
                    state.input(InputEvent::Ime(ImeEvent::Composition(CompositionEvent {
                        state: CompositionState::Start, data: String::new(),
                    })));
                    state.composition_active = true;
                }
                if kind == CompositionState::End { state.composition_active = false; }
                state.input(InputEvent::Ime(ImeEvent::Composition(CompositionEvent { state: kind, data })));
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if !state.visible || state.active_page().is_none() { return; }
                if event.state == ElementState::Pressed {
                    let control = state.modifiers.control_key();
                    let alt = state.modifiers.alt_key();
                    // Physical key codes are stable for browser accelerators,
                    // even when Ctrl changes the logical text value.
                    let key_code = match event.physical_key {
                        PhysicalKey::Code(code) => Some(code),
                        _ => None,
                    };
                    if control && !alt && key_code == Some(KeyCode::KeyF) {
                        emit(json!({"event":"find_shortcut"}));
                        return;
                    }
                    if control && key_code == Some(KeyCode::Tab) {
                        emit(json!({"event":"cycle_tab",
                            "backwards":state.modifiers.shift_key()}));
                        return;
                    }
                    if control && !state.modifiers.shift_key() && !alt {
                        let index = match key_code {
                            Some(KeyCode::Digit1) => Some(0),
                            Some(KeyCode::Digit2) => Some(1),
                            Some(KeyCode::Digit3) => Some(2),
                            Some(KeyCode::Digit4) => Some(3),
                            Some(KeyCode::Digit5) => Some(4),
                            Some(KeyCode::Digit6) => Some(5),
                            Some(KeyCode::Digit7) => Some(6),
                            Some(KeyCode::Digit8) => Some(7),
                            _ => None,
                        };
                        if let Some(index) = index {
                            emit(json!({"event":"activate_tab_index","index":index}));
                            return;
                        }
                    }
                    if control && key_code == Some(KeyCode::KeyL) {
                        emit(json!({"event":"focus_address"}));
                        return;
                    }
                    if control && key_code == Some(KeyCode::KeyT) {
                        let event = if state.modifiers.shift_key() {
                            "reopen_tab"
                        } else {
                            "new_tab"
                        };
                        emit(json!({"event":event}));
                        return;
                    }
                    if control && key_code == Some(KeyCode::KeyW) {
                        if let Some(tab) = state.active.as_ref() {
                            emit(json!({"event":"close_tab","tab":tab}));
                        }
                        return;
                    }
                    if control && key_code == Some(KeyCode::KeyR) {
                        emit(json!({"event":"reload"}));
                        return;
                    }
                    if alt && key_code == Some(KeyCode::ArrowLeft) {
                        emit(json!({"event":"back"}));
                        return;
                    }
                    if alt && key_code == Some(KeyCode::ArrowRight) {
                        emit(json!({"event":"forward"}));
                        return;
                    }
                }
                // Winit's Key type is not Display; keep the original text
                // and named-key variant instead of calling to_string() on it.
                let key: Key = match event.logical_key.as_ref() {
                    WinitKey::Character(text) => text.parse().unwrap_or_default(),
                    WinitKey::Named(named) => format!("{named:?}").parse().unwrap_or_default(),
                    _ => Key::default(),
                };
                let pressed = if event.state == ElementState::Pressed {
                    KeyState::Down
                } else { KeyState::Up };
                state.input(InputEvent::Keyboard(KeyboardEvent::from_state_and_key(pressed, key)));
            }
            WindowEvent::Focused(focused) => {
                state.window.set_ime_allowed(focused && state.visible);
                if !focused { state.composition_active = false; }
                if !focused { state.modifiers = ModifiersState::empty(); }
                if let Some(page) = state.active_page() { page.set_focused(focused && state.visible); }
            }
            _ => {}
        }
        state.engine.spin_event_loop();
    }
}

#[cfg(test)]
mod protocol_tests {
    use super::*;
    #[test]
    fn resource_filter_is_opt_in_and_preserves_main_frame_navigation() {
        let mut rules = ResourceBlocking::default();
        let url = |value: &str| Url::parse(value).unwrap();
        assert!(!rules.blocks(&url("https://doubleclick.net/ad"), false));
        rules.configure(true, "tracker.example, BAD.example. https://invalid.example *.wild.example");
        assert!(rules.blocks(&url("https://a.doubleclick.net/ad"), false));
        assert!(rules.blocks(&url("https://tracker.example/"), false));
        assert!(rules.blocks(&url("https://bad.example./"), false));
        assert!(!rules.blocks(&url("https://notdoubleclick.net/"), false));
        assert!(!rules.blocks(&url("https://doubleclick.net.example.org/"), false));
        assert!(!rules.blocks(&url("https://invalid.example/"), false));
        assert!(!rules.blocks(&url("https://doubleclick.net/"), true));
        rules.configure(false, "");
        assert!(!rules.blocks(&url("https://doubleclick.net/"), false));
    }

    #[test]
    fn rejects_privileged_and_credential_bearing_urls() {
        for value in ["file:///C:/Windows", "nova://settings", "https://user:secret@example.org/", "https://user@example.org/"] {
            assert!(!allowed_web_url(&Url::parse(value).unwrap()));
        }
        assert!(allowed_web_url(&Url::parse("https://example.org/").unwrap()));
    }

    #[test]
    fn console_capture_is_opt_in_bounded_and_tab_scoped() {
        let mut capture = ConsoleCapture::default();
        capture.push("a", servo::ConsoleLogLevel::Log, "ignored");
        assert!(capture.entries.is_empty());
        capture.tab = Some("a".into());
        capture.enabled = true;
        capture.push("b", servo::ConsoleLogLevel::Log, "ignored");
        assert!(capture.entries.is_empty());
        for _ in 0..=CONSOLE_LIMIT {
            capture.push("a", servo::ConsoleLogLevel::Warn, &"é".repeat(200));
        }
        assert_eq!(capture.entries.len(), CONSOLE_LIMIT);
        assert_eq!(capture.dropped, 1);
        assert!(capture.entries[0]["message"].as_str().unwrap().len() <= CONSOLE_MESSAGE_BYTES);
        capture.reset();
        assert!(capture.entries.is_empty() && !capture.enabled);
    }

    #[test]
    fn decodes_site_data_request() {
        let command: Control = serde_json::from_str(
            r#"{"op":"site_data","request_id":"site-1","action":"list","site":null,"offset":100}"#
        ).unwrap();
        assert!(matches!(command, Control::SiteData { offset: 100, action, .. } if action == "list"));
    }

    #[test]
    fn decodes_browser_commands_without_running_a_window() {
        let command = serde_json::from_str::<Control>(
            r#"{"op":"navigate","tab":"nova-tab-3","url":"https://example.org/"}"#
        ).unwrap();
        assert!(matches!(command, Control::Navigate { tab, url }
            if tab == "nova-tab-3" && url == "https://example.org/"));
        let stop = serde_json::from_str::<Control>(r#"{"op":"shutdown"}"#).unwrap();
        assert!(matches!(stop, Control::Shutdown));
        assert!(serde_json::from_str::<Control>(r#"{"op":"run_code"}"#).is_err());
    }
}
