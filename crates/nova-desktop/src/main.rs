// Engine-agnostic contract for the Servo integration; not yet wired to the renderer.
#[allow(dead_code)]
mod engine_api;
#[cfg(not(feature = "servo-embed"))]
mod font_fallback;
#[cfg(not(feature = "servo-embed"))]
mod input;
mod browser_runtime;
mod download;
mod navigation;
mod shell_host;
mod storage;
mod viewport;
#[cfg(all(feature = "servo-embed", feature = "legacy-engine"))]
compile_error!("Servo and legacy-engine are mutually exclusive; use --no-default-features --features servo-embed.");
#[cfg(not(any(feature = "servo-embed", feature = "legacy-engine")))]
compile_error!("Select either servo-embed or legacy-engine.");
#[cfg(all(feature = "servo-embed", target_os = "windows"))]
mod servo_embed;
#[cfg(all(feature = "servo-embed", not(target_os = "windows")))]
compile_error!("The native Servo child-window integration currently requires Windows.");

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex};
#[cfg(not(feature = "servo-embed"))]
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri::ipc::{CommandArg, CommandItem, InvokeError};

use browser_runtime::engine_thread;
use navigation::{build_search_url, normalize_address_with_search};
use storage::{Bookmark, BrowserDataStore, BrowserSettings, Visit};
use shell_host::{Command, ShellHost};

struct EngineState {
    commands: mpsc::Sender<Command>,
    browser_data: Arc<BrowserDataStore>,
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    renderer: servo_embed::ServoBridge,
    #[cfg(not(feature = "servo-embed"))]
    context: Arc<obscura_browser::BrowserContext>,
}

#[derive(Default)]
struct BrowserWindows(Mutex<HashMap<String, Arc<EngineState>>>);

struct WindowState(Arc<EngineState>);

impl std::ops::Deref for WindowState {
    type Target = EngineState;
    fn deref(&self) -> &Self::Target { &self.0 }
}

impl<'de, R: tauri::Runtime> CommandArg<'de, R> for WindowState {
    fn from_command(command: CommandItem<'de, R>) -> Result<Self, InvokeError> {
        let webview = command.message.webview();
        let registry = webview.state::<BrowserWindows>();
        let states = registry.0.lock().map_err(|_| InvokeError::from("Browser windows unavailable"))?;
        states.get(webview.label()).cloned().map(Self)
            .ok_or_else(|| InvokeError::from("Browser window unavailable"))
    }
}

// Compatibility UI adapter. The browser engine loop uses ShellHost only.
struct TauriShell {
    window: WebviewWindow,
    state: Arc<EngineState>,
}

impl ShellHost for TauriShell {
    fn emit<T: Serialize + Clone>(&self, event: &str, payload: T) -> Result<(), String> {
        self.window.emit_to(tauri::EventTarget::webview_window(self.window.label()), event, payload)
            .map_err(|error| error.to_string())
    }

    fn commands(&self) -> &mpsc::Sender<Command> { &self.state.commands }

    #[cfg(not(feature = "servo-embed"))]
    fn browser_context(&self) -> Option<Arc<obscura_browser::BrowserContext>> { Some(self.state.context.clone()) }

    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn renderer(&self) -> Option<&servo_embed::ServoBridge> { Some(&self.state.renderer) }

    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn focus_address(&self) {
        if let Some(chrome) = self.window.app_handle().get_webview(self.window.label()) {
            let _ = chrome.set_focus();
        }
    }
}

fn send_command(state: &WindowState, command: Command) -> Result<(), String> {
    state
        .commands
        .send(command)
        .map_err(|error| format!("Browser engine stopped: {error}"))
}

#[tauri::command]
fn browser_sleep_tab(state: WindowState, tab_id: String) -> Result<(), String> {
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        return send_command(&state, Command::SleepTab(tab_id));
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = (state, tab_id);
        Err("Sleeping tabs requires native Servo rendering".into())
    }
}

#[tauri::command]
fn browser_frontend_ready(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::FrontendReady)
}

#[tauri::command]
fn browser_navigate(state: WindowState, address: String) -> Result<(), String> {
    send_command(&state, Command::Navigate(address))
}

#[tauri::command]
fn browser_search_with_provider(
    state: WindowState,
    query: String,
    provider: String,
) -> Result<(), String> {
    // Reject unsupported providers before enqueuing work.
    build_search_url(&query, &provider)?;
    send_command(&state, Command::SearchWithProvider(query, provider))
}

#[tauri::command]
fn browser_dismiss_search_notice(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::DismissSearchBlock)
}

#[tauri::command]
fn browser_new_tab(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::NewTab)
}

#[tauri::command]
fn browser_new_tab_at(state: WindowState, address: String) -> Result<(), String> {
    if address != "nova://settings" {
        engine_api::external_page_url(&address)?;
    }
    send_command(&state, Command::NewTabAt(address))
}

#[tauri::command]
fn browser_reopen_tab(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::ReopenTab)
}

#[tauri::command]
fn browser_close_tab(state: WindowState, tab_id: String) -> Result<(), String> {
    send_command(&state, Command::CloseTab(tab_id))
}

#[tauri::command]
fn browser_activate_tab(state: WindowState, tab_id: String) -> Result<(), String> {
    send_command(&state, Command::ActivateTab(tab_id))
}

#[tauri::command]
fn browser_back(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::Back)
}

#[tauri::command]
fn browser_forward(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::Forward)
}

#[tauri::command]
fn browser_reload(state: WindowState) -> Result<(), String> {
    send_command(&state, Command::Reload)
}

#[tauri::command]
fn browser_zoom(state: WindowState, percent: u16) -> Result<(), String> {
    if !(75..=200).contains(&percent) { return Err("Invalid zoom".into()); }
    send_command(&state, Command::Zoom(percent))
}

#[tauri::command]
fn browser_find(state: WindowState, tab: String, request: u32, query: String, index: i32) -> Result<(), String> {
    if query.len() > 512 { return Err("Find text is too long".into()); }
    send_command(&state, Command::Find { tab, request, query, index })
}

#[tauri::command]
fn browser_open_link_at(state: WindowState, x: f32, y: f32) -> Result<(), String> {
    send_command(&state, Command::OpenLinkAt(x, y))
}

#[tauri::command]
async fn browser_download(app: AppHandle, address: String) -> Result<String, String> {
    let url = engine_api::external_page_url(address.trim())?;
    let directory = app.path().download_dir().map_err(|error| error.to_string())?;
    download::save(&url, &directory).await
}

#[tauri::command]
fn browser_resize(state: WindowState, width: f32, height: f32) -> Result<(), String> {
    send_command(&state, Command::Resize(width, height))
}

#[tauri::command]
fn browser_click(state: WindowState, x: f32, y: f32) -> Result<(), String> {
    send_command(&state, Command::Click(x, y))
}

#[tauri::command]
fn browser_scroll(
    state: WindowState,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
) -> Result<(), String> {
    send_command(&state, Command::Scroll(x, y, dx, dy))
}

#[tauri::command]
fn browser_type(state: WindowState, key: String) -> Result<(), String> {
    send_command(&state, Command::Type(key))
}

#[tauri::command]
fn browser_toggle_bookmark(
    state: WindowState,
    title: String,
    url: String,
) -> Result<bool, String> {
    state.browser_data.toggle_bookmark(title, url)
}

#[tauri::command]
fn browser_is_bookmarked(state: WindowState, url: String) -> bool {
    state.browser_data.is_bookmarked(&url)
}

#[tauri::command]
fn browser_get_bookmarks(state: WindowState) -> Vec<Bookmark> {
    state.browser_data.bookmarks()
}

#[tauri::command]
fn browser_get_home_shortcuts(state: WindowState) -> Vec<Bookmark> {
    state.browser_data.home_shortcuts()
}

#[tauri::command]
fn browser_save_home_shortcuts(state: WindowState, shortcuts: Vec<Bookmark>) -> Result<(), String> {
    state.browser_data.save_home_shortcuts(shortcuts)
}

#[tauri::command]
fn browser_remove_bookmark(state: WindowState, url: String) -> Result<(), String> {
    state.browser_data.remove_bookmark(&url)
}

#[tauri::command]
fn browser_clear_bookmarks(state: WindowState) -> Result<(), String> {
    state.browser_data.clear_bookmarks()
}

#[tauri::command]
fn browser_get_history(state: WindowState) -> Vec<Visit> {
    state.browser_data.history()
}

#[tauri::command]
fn browser_clear_history(state: WindowState) -> Result<(), String> {
    state.browser_data.clear_history()
}

#[tauri::command]
fn browser_get_settings(state: WindowState) -> BrowserSettings {
    state.browser_data.settings()
}

#[tauri::command]
fn browser_save_settings(
    state: WindowState,
    theme: String,
    homepage: String,
    startup: String,
    new_tab: String,
    search_engine: String,
    save_history: bool,
    show_home_button: bool,
    show_bookmarks_bar: bool,
    language: String,
    memory_saver: Option<bool>,
    sleep_minutes: Option<u32>,
    sleep_exclusions: Option<String>,
    block_trackers: Option<bool>,
    blocked_domains: Option<String>,
) -> Result<BrowserSettings, String> {
    if !matches!(theme.as_str(), "light" | "dark" | "system") {
        return Err("Choose a valid appearance".to_string());
    }
    if !matches!(startup.as_str(), "restore" | "homepage") {
        return Err("Choose a valid startup behavior".to_string());
    }
    if !matches!(new_tab.as_str(), "nova" | "homepage" | "blank") {
        return Err("Choose a valid new tab behavior".to_string());
    }
    if !matches!(search_engine.as_str(), "google" | "bing" | "duckduckgo") {
        return Err("Choose a valid search engine".to_string());
    }
    if !matches!(language.as_str(), "system" | "en" | "vi") {
        return Err("Choose a supported interface language".to_string());
    }
    if homepage.len() > 4096 {
        return Err("The homepage must be 4,096 bytes or fewer".to_string());
    }
    let homepage = normalize_address_with_search(&homepage, &search_engine)
        .map_err(|error| error.to_string())?;
    let previous = state.browser_data.settings();
    let settings = BrowserSettings {
        theme, homepage, startup, new_tab, search_engine, save_history,
        show_home_button, show_bookmarks_bar, language,
        memory_saver: memory_saver.unwrap_or(previous.memory_saver),
        sleep_minutes: sleep_minutes.unwrap_or(previous.sleep_minutes),
        sleep_exclusions: sleep_exclusions.unwrap_or(previous.sleep_exclusions),
        block_trackers: block_trackers.unwrap_or(previous.block_trackers),
        blocked_domains: blocked_domains.unwrap_or(previous.blocked_domains),
    }.sanitized();
    state.browser_data.save_settings(settings.clone())?;
    Ok(state.browser_data.settings())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EngineInfo {
    mode: &'static str,
    running: bool,
    isolated: bool,
}

#[tauri::command]
fn browser_get_engine_info(state: WindowState) -> EngineInfo {
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        return EngineInfo {
            mode: "servo",
            running: state.renderer.is_running(),
            isolated: true,
        };
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = state;
        EngineInfo { mode: "obscura", running: true, isolated: false }
    }
}

/// Sends a bounded site-data operation to the renderer. Results carry a
/// correlation ID and are delivered only to the trusted browser chrome.
#[tauri::command]
fn browser_site_data(state: WindowState, request_id: String, action: String,
    site: Option<String>, offset: Option<usize>) -> Result<(), String> {
    if request_id.is_empty() || request_id.len() > 128 ||
        !request_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("Invalid request ID".into());
    }
    if !matches!(action.as_str(), "list" | "clear_site" | "clear_cookies" |
        "clear_session_cookies" | "clear_cache") {
        return Err("Unknown site data operation".into());
    }
    if action == "clear_site" && !site.as_ref().is_some_and(|s|
        !s.is_empty() && s.len() <= 253 && !s.chars().any(char::is_control)) {
        return Err("Invalid site".into());
    }
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        state.renderer
            .send(servo_embed::Control::SiteData {
                request_id, action, site, offset: offset.unwrap_or(0),
            })
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = (state, request_id, action, site, offset);
        Err("Site data management requires Servo".into())
    }
}

#[tauri::command]
fn browser_console(state: WindowState, request_id: String, tab: String, action: String) -> Result<(), String> {
    if request_id.is_empty() || request_id.len() > 128 ||
        !request_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') ||
        tab.is_empty() || tab.len() > 128 || !tab.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') ||
        !matches!(action.as_str(), "start" | "stop" | "clear" | "list") {
        return Err("Invalid console request".into());
    }
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        state.renderer
            .send(servo_embed::Control::Console { request_id, tab, action })
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = (state, request_id, tab, action);
        Err("Developer console requires Servo".into())
    }
}

#[tauri::command]
fn browser_get_engine_mode() -> &'static str {
    if cfg!(all(feature = "servo-embed", target_os = "windows")) {
        "servo"
    } else {
        "obscura"
    }
}

/// Trusted chrome reports its vertical content boundary in CSS pixels.
/// The native host uses the actual parent client size to avoid shrinking the
/// website when the WebView2 chrome itself is clipped to the toolbar height.
#[tauri::command]
fn browser_surface_layout(window: WebviewWindow, state: WindowState, top: f64, visible: bool) -> Result<(), String> {
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        let full = window.inner_size().map_err(|error| error.to_string())?;
        let scale = window.scale_factor().map_err(|error| error.to_string())?;
        let layout = shell_host::SurfaceLayout::from_css_boundary(
            full.width, full.height, scale, top, visible,
        ).map_err(str::to_owned)?;
        let show_page = layout.show_page;
        let chrome_height = layout.chrome_height;
        let chrome = window.app_handle().get_webview(window.label()).ok_or("Browser chrome webview missing")?;
        chrome.set_bounds(tauri::Rect {
            position: tauri::PhysicalPosition::new(0, 0).into(),
            size: tauri::PhysicalSize::new(full.width.max(1), chrome_height).into(),
        }).map_err(|error| error.to_string())?;
        // If a native page is hidden for Home/Settings/History, restore
        // keyboard focus to trusted chrome rather than the invisible HWND.
        if !show_page {
            let _ = chrome.set_focus();
        }
        state.renderer
            .send(servo_embed::Control::Layout {
                top: layout.top, width: layout.width, height: layout.height,
                visible: show_page,
            })?;
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    let _ = (window, state, top, visible);
    Ok(())
}

#[tauri::command]
fn browser_is_private(state: WindowState) -> bool {
    state.browser_data.is_private()
}

#[tauri::command]
async fn browser_open_private(app: AppHandle, state: WindowState) -> Result<(), String> {
    #[cfg(not(feature = "servo-embed"))]
    { open_window(app, state, true).await }
    #[cfg(feature = "servo-embed")]
    {
        let _ = (app, state);
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        std::process::Command::new(executable).arg("--private").spawn()
            .map(|_| ()).map_err(|e| e.to_string())
    }
}

#[cfg(not(feature = "servo-embed"))]
static WINDOW_SEQUENCE: AtomicUsize = AtomicUsize::new(1);

#[tauri::command]
async fn browser_open_window(app: AppHandle, state: WindowState) -> Result<(), String> {
    #[cfg(feature = "servo-embed")]
    {
        let _ = (app, state);
        Err("Additional normal windows are available in the default renderer".into())
    }
    #[cfg(not(feature = "servo-embed"))]
    {
        if state.browser_data.is_private() { return Err("Use New private window from this window".into()); }
        open_window(app, state, false).await
    }
}

#[cfg(not(feature = "servo-embed"))]
async fn open_window(app: AppHandle, source: WindowState, private: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let label = format!("nova-{}", WINDOW_SEQUENCE.fetch_add(1, Ordering::Relaxed));
        let title = if private { "NovaBrowser — Private window" } else { "NovaBrowser" };
        let window = WebviewWindow::builder(&app, label, tauri::WebviewUrl::App("index.html".into()))
            .title(title).inner_size(1280., 820.).min_inner_size(740., 500.)
            .decorations(false).visible(false).build().map_err(|error| error.to_string())?;
        let (profile, context) = if private {
            (BrowserDataStore::private(), Arc::new(obscura_browser::BrowserContext::new("nova-private".into())))
        } else {
            (source.browser_data.secondary_window(), source.context.clone())
        };
        if let Err(error) = start_window(window.clone(), Arc::new(profile), context) {
            let _ = window.destroy();
            return Err(error.to_string());
        }
        window.show().map_err(|error| error.to_string())
    }).await.map_err(|error| error.to_string())?
}

fn start_window(
    window: WebviewWindow,
    browser_data: Arc<BrowserDataStore>,
    #[cfg(not(feature = "servo-embed"))] context: Arc<obscura_browser::BrowserContext>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (commands, receiver) = mpsc::channel();
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    let renderer = servo_embed::start(window.hwnd()?.0 as isize, commands.clone(), browser_data.is_private())
        .map_err(std::io::Error::other)?;
    let state = Arc::new(EngineState {
        commands,
        browser_data: browser_data.clone(),
        #[cfg(all(feature = "servo-embed", target_os = "windows"))]
        renderer,
        #[cfg(not(feature = "servo-embed"))]
        context,
    });
    let registry = window.state::<BrowserWindows>();
    registry.0.lock().map_err(|_| std::io::Error::other("Browser windows unavailable"))?
        .insert(window.label().into(), state.clone());
    let host = TauriShell { window: window.clone(), state };
    let result = std::thread::Builder::new().name("nova-engine".into())
        .stack_size(if cfg!(feature = "servo-embed") { 8 * 1024 * 1024 } else { 256 * 1024 * 1024 })
        .spawn(move || engine_thread(host, browser_data, receiver));
    if let Err(error) = result {
        if let Ok(mut states) = registry.0.lock() { states.remove(window.label()); }
        return Err(error.into());
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let private_mode = std::env::args().any(|arg| arg == "--private");
    tauri::Builder::default()
        .manage(BrowserWindows::default())
        .setup(move |app| {
            let browser_data = Arc::new(if private_mode {
                BrowserDataStore::private()
            } else {
                let data_path = app.path().app_local_data_dir()?.join("browser-data.json");
                BrowserDataStore::load_exclusive(data_path).map_err(std::io::Error::other)?
            });
            let window = app.get_webview_window("main")
                .ok_or_else(|| std::io::Error::other("Browser window unavailable"))?;
            if private_mode { window.set_title("NovaBrowser — Private window")?; }
            start_window(window, browser_data,
                #[cfg(not(feature = "servo-embed"))]
                Arc::new(obscura_browser::BrowserContext::new("nova-default".into())),
            )
        })
        .invoke_handler(tauri::generate_handler![
            browser_frontend_ready,
            browser_navigate,
            browser_search_with_provider,
            browser_dismiss_search_notice,
            browser_new_tab,
            browser_new_tab_at,
            browser_reopen_tab,
            browser_close_tab,
            browser_sleep_tab,
            browser_activate_tab,
            browser_back,
            browser_forward,
            browser_reload,
            browser_zoom,
            browser_find,
            browser_open_link_at,
            browser_download,
            browser_resize,
            browser_click,
            browser_scroll,
            browser_type,
            browser_toggle_bookmark,
            browser_is_bookmarked,
            browser_get_bookmarks,
            browser_get_home_shortcuts,
            browser_save_home_shortcuts,
            browser_remove_bookmark,
            browser_clear_bookmarks,
            browser_get_history,
            browser_clear_history,
            browser_get_settings,
            browser_save_settings,
            browser_site_data,
            browser_console,
            browser_is_private,
            browser_open_private,
            browser_open_window,
            browser_get_engine_mode,
            browser_get_engine_info,
            browser_surface_layout
        ])
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                let registry = window.state::<BrowserWindows>();
                let state = registry.0.lock().ok().and_then(|mut states| states.remove(window.label()));
                if let Some(state) = state {
                    let _ = state.commands.send(Command::Shutdown);
                }
            }
        })
        .run(tauri::generate_context!())?;
    Ok(())
}
