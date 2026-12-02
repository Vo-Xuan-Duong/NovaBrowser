// Engine-agnostic contract for the Servo integration; not yet wired to the renderer.
#[allow(dead_code)]
mod engine_api;
#[cfg(not(feature = "servo-embed"))]
mod font_fallback;
#[cfg(not(feature = "servo-embed"))]
mod input;
mod browser_runtime;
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

use std::sync::{mpsc, Arc};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use browser_runtime::engine_thread;
use navigation::{build_search_url, normalize_address_with_search};
use storage::{Bookmark, BrowserDataStore, BrowserSettings, Visit};
use shell_host::{Command, ShellHost};

struct EngineState {
    commands: mpsc::Sender<Command>,
    browser_data: Arc<BrowserDataStore>,
}

// Compatibility UI adapter. The browser engine loop uses ShellHost only.
struct TauriShell {
    app: AppHandle,
    commands: mpsc::Sender<Command>,
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    renderer: servo_embed::ServoBridge,
}

impl ShellHost for TauriShell {
    fn emit<T: Serialize + Clone>(&self, event: &str, payload: T) -> Result<(), String> {
        self.app.emit(event, payload).map_err(|error| error.to_string())
    }

    fn commands(&self) -> &mpsc::Sender<Command> { &self.commands }

    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn renderer(&self) -> Option<&servo_embed::ServoBridge> { Some(&self.renderer) }

    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    fn focus_address(&self) {
        if let Some(chrome) = self.app.get_webview("main") {
            let _ = chrome.set_focus();
        }
    }
}

fn send_command(state: &State<'_, EngineState>, command: Command) -> Result<(), String> {
    state
        .commands
        .send(command)
        .map_err(|error| format!("Browser engine stopped: {error}"))
}

#[tauri::command]
fn browser_sleep_tab(state: State<'_, EngineState>, tab_id: String) -> Result<(), String> {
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
fn browser_frontend_ready(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::FrontendReady)
}

#[tauri::command]
fn browser_navigate(state: State<'_, EngineState>, address: String) -> Result<(), String> {
    send_command(&state, Command::Navigate(address))
}

#[tauri::command]
fn browser_search_with_provider(
    state: State<'_, EngineState>,
    query: String,
    provider: String,
) -> Result<(), String> {
    // Reject unsupported providers before enqueuing work.
    build_search_url(&query, &provider)?;
    send_command(&state, Command::SearchWithProvider(query, provider))
}

#[tauri::command]
fn browser_dismiss_search_notice(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::DismissSearchBlock)
}

#[tauri::command]
fn browser_new_tab(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::NewTab)
}

#[tauri::command]
fn browser_reopen_tab(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::ReopenTab)
}

#[tauri::command]
fn browser_close_tab(state: State<'_, EngineState>, tab_id: String) -> Result<(), String> {
    send_command(&state, Command::CloseTab(tab_id))
}

#[tauri::command]
fn browser_activate_tab(state: State<'_, EngineState>, tab_id: String) -> Result<(), String> {
    send_command(&state, Command::ActivateTab(tab_id))
}

#[tauri::command]
fn browser_back(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::Back)
}

#[tauri::command]
fn browser_forward(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::Forward)
}

#[tauri::command]
fn browser_reload(state: State<'_, EngineState>) -> Result<(), String> {
    send_command(&state, Command::Reload)
}

#[tauri::command]
fn browser_resize(state: State<'_, EngineState>, width: f32, height: f32) -> Result<(), String> {
    send_command(&state, Command::Resize(width, height))
}

#[tauri::command]
fn browser_click(state: State<'_, EngineState>, x: f32, y: f32) -> Result<(), String> {
    send_command(&state, Command::Click(x, y))
}

#[tauri::command]
fn browser_scroll(
    state: State<'_, EngineState>,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
) -> Result<(), String> {
    send_command(&state, Command::Scroll(x, y, dx, dy))
}

#[tauri::command]
fn browser_type(state: State<'_, EngineState>, key: String) -> Result<(), String> {
    send_command(&state, Command::Type(key))
}

#[tauri::command]
fn browser_toggle_bookmark(
    state: State<'_, EngineState>,
    title: String,
    url: String,
) -> Result<bool, String> {
    state.browser_data.toggle_bookmark(title, url)
}

#[tauri::command]
fn browser_is_bookmarked(state: State<'_, EngineState>, url: String) -> bool {
    state.browser_data.is_bookmarked(&url)
}

#[tauri::command]
fn browser_get_bookmarks(state: State<'_, EngineState>) -> Vec<Bookmark> {
    state.browser_data.bookmarks()
}

#[tauri::command]
fn browser_remove_bookmark(state: State<'_, EngineState>, url: String) -> Result<(), String> {
    state.browser_data.remove_bookmark(&url)
}

#[tauri::command]
fn browser_clear_bookmarks(state: State<'_, EngineState>) -> Result<(), String> {
    state.browser_data.clear_bookmarks()
}

#[tauri::command]
fn browser_get_history(state: State<'_, EngineState>) -> Vec<Visit> {
    state.browser_data.history()
}

#[tauri::command]
fn browser_clear_history(state: State<'_, EngineState>) -> Result<(), String> {
    state.browser_data.clear_history()
}

#[tauri::command]
fn browser_get_settings(state: State<'_, EngineState>) -> BrowserSettings {
    state.browser_data.settings()
}

#[tauri::command]
fn browser_save_settings(
    state: State<'_, EngineState>,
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
fn browser_get_engine_info(app: AppHandle) -> EngineInfo {
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        return EngineInfo {
            mode: "servo",
            running: app.try_state::<servo_embed::ServoBridge>()
                .map(|bridge| bridge.is_running()).unwrap_or(false),
            isolated: true,
        };
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = app;
        EngineInfo { mode: "obscura", running: true, isolated: false }
    }
}

/// Sends a bounded site-data operation to the renderer. Results carry a
/// correlation ID and are delivered only to the trusted browser chrome.
#[tauri::command]
fn browser_site_data(app: AppHandle, request_id: String, action: String,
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
        app.try_state::<servo_embed::ServoBridge>()
            .ok_or("Servo renderer unavailable")?
            .send(servo_embed::Control::SiteData {
                request_id, action, site, offset: offset.unwrap_or(0),
            })
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = (app, request_id, action, site, offset);
        Err("Site data management requires Servo".into())
    }
}

#[tauri::command]
fn browser_console(app: AppHandle, request_id: String, tab: String, action: String) -> Result<(), String> {
    if request_id.is_empty() || request_id.len() > 128 ||
        !request_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') ||
        tab.is_empty() || tab.len() > 128 || !tab.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') ||
        !matches!(action.as_str(), "start" | "stop" | "clear" | "list") {
        return Err("Invalid console request".into());
    }
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        app.try_state::<servo_embed::ServoBridge>().ok_or("Servo renderer unavailable")?
            .send(servo_embed::Control::Console { request_id, tab, action })
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    {
        let _ = (app, request_id, tab, action);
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
fn browser_surface_layout(app: AppHandle, top: f64, visible: bool) -> Result<(), String> {
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        if !top.is_finite() || top < 0.0 { return Err("Invalid chrome boundary".into()); }
        let window = app.get_webview_window("main").ok_or("Browser window unavailable")?;
        let full = window.inner_size().map_err(|error| error.to_string())?;
        let scale = window.scale_factor().map_err(|error| error.to_string())?;
        let top = (top * scale).round().clamp(0.0, f64::from(full.height)) as u32;
        let show_page = visible && top < full.height;
        let chrome_height = if show_page { top.max(1) } else { full.height.max(1) };
        let chrome = app.get_webview("main").ok_or("Browser chrome webview missing")?;
        chrome.set_bounds(tauri::Rect {
            position: tauri::PhysicalPosition::new(0, 0).into(),
            size: tauri::PhysicalSize::new(full.width.max(1), chrome_height).into(),
        }).map_err(|error| error.to_string())?;
        // If a native page is hidden for Home/Settings/History, restore
        // keyboard focus to trusted chrome rather than the invisible HWND.
        if !show_page {
            let _ = chrome.set_focus();
        }
        app.state::<servo_embed::ServoBridge>()
            .send(servo_embed::Control::Layout {
                top, width: full.width, height: full.height.saturating_sub(top),
                visible: show_page,
            })?;
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    let _ = (app, top, visible);
    Ok(())
}

#[tauri::command]
fn browser_is_private(state: State<'_, EngineState>) -> bool {
    state.browser_data.is_private()
}

#[tauri::command]
fn browser_open_private() -> Result<(), String> {
    if !cfg!(all(feature = "servo-embed", target_os = "windows")) {
        return Err("Private browsing requires Servo".into());
    }
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(executable).arg("--private").spawn()
        .map(|_| ()).map_err(|e| e.to_string())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let private_mode = std::env::args().any(|arg| arg == "--private");
    if private_mode && !cfg!(all(feature = "servo-embed", target_os = "windows")) {
        return Err(std::io::Error::other("Private browsing requires Servo").into());
    }
    tauri::Builder::default()
        .setup(move |app| {
            let (sender, receiver) = mpsc::channel();
            let browser_data = Arc::new(if private_mode {
                BrowserDataStore::private()
            } else {
                let data_path = app.path().app_local_data_dir()?.join("browser-data.json");
                BrowserDataStore::load(data_path)
            });
            if private_mode {
                if let Some(window) = app.get_webview_window("main") {
                    window.set_title("NovaBrowser — Private window")?;
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            let renderer = {
                let parent = app.get_webview_window("main")
                    .ok_or_else(|| std::io::Error::other("NovaBrowser window unavailable"))?
                    .hwnd()?.0 as isize;
                let bridge = servo_embed::start(parent, sender.clone(), private_mode)
                    .map_err(std::io::Error::other)?;
                app.manage(bridge.clone());
                bridge
            };
            app.manage(EngineState {
                commands: sender.clone(),
                browser_data: browser_data.clone(),
            });

            let engine_app = TauriShell {
                app: app.handle().clone(),
                commands: sender,
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                renderer,
            };
            std::thread::Builder::new()
                .name("nova-engine".into())
                // The old V8 renderer may require deep stacks. In native
                // Servo mode this thread only handles browser metadata/IPC.
                .stack_size(if cfg!(all(feature = "servo-embed", target_os = "windows")) {
                    8 * 1024 * 1024
                } else {
                    256 * 1024 * 1024
                })
                .spawn(move || engine_thread(engine_app, browser_data, receiver))?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            browser_frontend_ready,
            browser_navigate,
            browser_search_with_provider,
            browser_dismiss_search_notice,
            browser_new_tab,
            browser_reopen_tab,
            browser_close_tab,
            browser_sleep_tab,
            browser_activate_tab,
            browser_back,
            browser_forward,
            browser_reload,
            browser_resize,
            browser_click,
            browser_scroll,
            browser_type,
            browser_toggle_bookmark,
            browser_is_bookmarked,
            browser_get_bookmarks,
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
            browser_get_engine_mode,
            browser_get_engine_info,
            browser_surface_layout
        ])
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if let Some(bridge) = window.app_handle().try_state::<servo_embed::ServoBridge>() {
                    let _ = bridge.send(servo_embed::Control::Shutdown);
                }
                if let Some(state) = window.app_handle().try_state::<EngineState>() {
                    let _ = state.commands.send(Command::Shutdown);
                }
            }
        })
        .run(tauri::generate_context!())?;
    Ok(())
}
