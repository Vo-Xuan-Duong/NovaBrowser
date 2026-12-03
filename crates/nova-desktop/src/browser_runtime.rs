//! Browser runtime shared by desktop shells. No Tauri window or command API.
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
#[cfg(not(feature = "servo-embed"))]
use obscura_browser::lifecycle::WaitUntil;
#[cfg(not(feature = "servo-embed"))]
use obscura_browser::{BrowserContext, Page};
use serde::Serialize;

use crate::engine_api;
#[cfg(not(feature = "servo-embed"))]
use crate::{font_fallback, input};
#[cfg(all(feature = "servo-embed", target_os = "windows"))]
use crate::servo_embed;
use crate::navigation::{blocked_google_search_query, build_search_url, normalize_address_with_search, NavigationHistory};
use crate::storage::{BrowserDataStore, BrowserSession, SessionTab, MAX_TABS};
use crate::viewport::Viewport;
use crate::shell_host::{Command, ShellHost};

struct BrowserTab {
    id: String,
    title: String,
    address: String,
    // The native Servo mode owns webpage JS; the legacy V8 page is absent.
#[cfg(not(feature = "servo-embed"))]
    page: Option<Page>,
    history: NavigationHistory,
    last_frame: Option<u64>,
    restore_url: Option<String>,
    blocked_search: Option<String>,
    zoom: u16,
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    servo_can_back: bool,
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    servo_can_forward: bool,
    // Preserve the live Servo page when user visits Nova's internal Home.
    // Back restores the same WebView (scroll/forms), not a new network load.
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    servo_home_back: Option<(String, String)>,
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    servo_home_forward: bool,
    // Track visits independently of tab.address: the address is already
    // set during navigation, before Servo reports the completed URL.
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    servo_last_recorded_url: Option<String>,
}

#[cfg(feature = "servo-embed")]
type BrowserContext = ();

impl BrowserTab {
    fn new(id: String, context: Option<Arc<BrowserContext>>, viewport: Viewport) -> Self {
        #[cfg(feature = "servo-embed")]
        let _ = (context, viewport);
        #[cfg(not(feature = "servo-embed"))]
        let page = context.map(|context| {
            let mut page = Page::new(id.clone(), context);
            page.set_viewport(viewport.css_size());
            page
        });
        Self {
            id,
            title: "New tab".to_string(),
            address: String::new(),
            #[cfg(not(feature = "servo-embed"))]
            page,
            history: NavigationHistory::default(),
            last_frame: None,
            restore_url: None,
            blocked_search: None,
            zoom: 100,
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            servo_can_back: false,
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            servo_can_forward: false,
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            servo_home_back: None,
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            servo_home_forward: false,
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            servo_last_recorded_url: None,
        }
    }

    fn restored(id: String, context: Option<Arc<BrowserContext>>, viewport: Viewport, saved: SessionTab) -> Self {
        let mut tab = Self::new(id, context, viewport);
        tab.title = if saved.title.is_empty() { "Untitled page".into() } else { saved.title };
        tab.address = saved.url.clone();
        if !saved.url.is_empty() {
            tab.restore_url = Some(saved.url);
        }
        tab
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusUpdate {
    address: Option<String>,
    message: String,
    loading: bool,
    show_status: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryUpdate {
    can_back: bool,
    can_forward: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TabInfo {
    id: String,
    title: String,
    address: String,
    active: bool,
    closable: bool,
    sleeping: bool,
    zoom: u16,
}

fn report(app: &impl ShellHost, address: Option<String>, message: String, loading: bool) {
    let show_status = message.starts_with("Navigation error:")
        || message.starts_with("Engine startup failed:")
        || message.starts_with("Invalid")
        || message.starts_with("Only ")
        || message.starts_with("Too many tabs");
    let _ = app.emit(
        "browser-status",
        StatusUpdate {
            address,
            message,
            loading,
            show_status,
        },
    );
}


fn persist_session(browser_data: &BrowserDataStore, tabs: &[BrowserTab], active_id: &str) {
    let session = BrowserSession {
        active_index: tabs.iter().position(|tab| tab.id == active_id).unwrap_or(0),
        tabs: tabs.iter().map(|tab| SessionTab {
            title: tab.title.clone(),
            url: tab.address.clone(),
        }).collect(),
    };
    if let Err(error) = browser_data.save_session(session) {
        eprintln!("NovaBrowser could not save the tab session: {error}");
    }
}

fn publish_tab_list(app: &impl ShellHost, tabs: &[BrowserTab], active_id: &str) {
    let closable = tabs.len() > 1;
    let items: Vec<TabInfo> = tabs
        .iter()
        .map(|tab| TabInfo {
            id: tab.id.clone(),
            title: tab.title.clone(),
            address: tab.address.clone(),
            active: tab.id == active_id,
            closable,
            zoom: tab.zoom,
            sleeping: tab.restore_url.is_some()
                && (tab.address.starts_with("https://") || tab.address.starts_with("http://")),
        })
        .collect();
    let _ = app.emit("browser-tabs", items);
}

fn publish_search_blocked(app: &impl ShellHost, tab: &BrowserTab) {
    // Only the search query is sent to the trusted UI. A null payload clears
    // the notice; no challenge tokens, IPs or cookies are exposed.
    let _ = app.emit("browser-search-blocked", tab.blocked_search.clone());
}

fn publish_buttons(app: &impl ShellHost, tab: &BrowserTab) {
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    {
        let _ = app.emit("browser-history", HistoryUpdate {
            can_back: if tab.address == "nova://home" {
                tab.servo_home_back.is_some()
            } else {
                tab.servo_can_back
            },
            can_forward: if tab.address == "nova://home" {
                false
            } else {
                tab.servo_home_forward || tab.servo_can_forward
            },
        });
        return;
    }
    #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
    let _ = app.emit(
        "browser-history",
        HistoryUpdate {
            can_back: tab.history.previous().is_some(),
            can_forward: tab.history.next().is_some(),
        },
    );
}

#[cfg(not(feature = "servo-embed"))]
fn document_title(page: &mut Page) -> String {
    let title = page.evaluate("document.title");
    title.as_str().unwrap_or("").trim().to_string()
}

fn publish_tab_title(app: &impl ShellHost, title: &str) {
    let title = if title.is_empty() { "Untitled page" } else { title };
    let _ = app.emit("browser-title", title.to_string());
}

fn publish_frame(app: &impl ShellHost, png: Vec<u8>) {
    let _ = app.emit("browser-frame", BASE64.encode(png));
}

/// Frame comparisons avoid redundant updates on visually static pages.
#[cfg(not(feature = "servo-embed"))]
fn capture(page: &Page, viewport: Viewport, app: &impl ShellHost, hash: &mut Option<u64>) {
    if cfg!(all(feature = "servo-embed", target_os = "windows")) {
        let _ = (page, viewport, app, hash);
        return; // Never transport PNG frames when the native Servo surface is active.
    }
    let Some(png) = page.screenshot(viewport.css_size()) else {
        let _ = app.emit("browser-frame", String::new());
        return;
    };
    let mut hasher = DefaultHasher::new();
    png.hash(&mut hasher);
    let fingerprint = hasher.finish();
    if *hash == Some(fingerprint) {
        return;
    }
    *hash = Some(fingerprint);
    publish_frame(app, png);
}

fn navigate(
    tab: &mut BrowserTab,
    runtime: &tokio::runtime::Runtime,
    viewport: Viewport,
    app: &impl ShellHost,
    browser_data: &BrowserDataStore,
    target: &str,
    history_index: Option<usize>,
) {
    tab.blocked_search = None;
    publish_search_blocked(app, tab);
    // Internal Home is part of the trusted Tauri chrome, never a network page
    // or JavaScript payload passed to the Obscura engine.
    if matches!(target, "nova://home" | "nova://settings") {
        #[cfg(all(feature = "servo-embed", target_os = "windows"))]
        {
            if tab.address.starts_with("http://") || tab.address.starts_with("https://") {
                tab.servo_home_back = Some((tab.address.clone(), tab.title.clone()));
            }
            tab.servo_home_forward = false;
        }
        if let Some(index) = history_index {
            tab.history.select(index);
        } else {
            tab.history.record(target.to_string());
        }
        tab.address = target.to_string();
        tab.title = if target == "nova://settings" { "Settings" } else { "New tab" }.into();
        tab.last_frame = None;
        tab.restore_url = None;
        let _ = app.emit("browser-frame", String::new());
        report(app, Some(target.to_string()), tab.title.clone(), false);
        publish_tab_title(app, &tab.title);
        publish_buttons(app, tab);
        return;
    }
    // All external navigation crosses the same engine-independent scheme
    // gate, whether the current renderer is Obscura or a future Servo view.
    // Internal NovaBrowser routes stay in the trusted browser shell.
    if let Err(error) = engine_api::external_page_url(target) {
        report(app, None, format!("Navigation error: {error}"), false);
        return;
    }
    // In native mode this tab owns a real Servo WebView. Do not render its
    // document a second time with Obscura/V8 or generate PNG frame events.
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    if let Some(bridge) = app.renderer() {
        let url = match engine_api::external_page_url(target) {
            Ok(url) => url,
            Err(error) => {
                report(app, None, format!("Navigation error: {error}"), false);
                return;
            }
        };
        if let Err(error) = bridge.send(servo_embed::Control::Navigate {
            tab: tab.id.clone(), url,
        }) {
            report(app, None, format!("Navigation error: {error}"), false);
            return;
        }
        if let Some(index) = history_index {
            tab.history.select(index);
        } else {
            tab.history.record(target.to_string());
        }
        tab.servo_home_back = None;
        tab.servo_home_forward = false;
        tab.servo_last_recorded_url = None;
        tab.address = target.to_owned();
        tab.title = "Loading...".to_string();
        tab.restore_url = None;
        tab.last_frame = None;
        report(app, Some(target.to_owned()), format!("Loading {target}"), true);
        publish_tab_title(app, &tab.title);
        publish_buttons(app, tab);
        return;
    }
    #[cfg(feature = "servo-embed")]
    report(app, None, "Navigation error: Servo renderer unavailable".into(), false);
    #[cfg(not(feature = "servo-embed"))]
    {
    report(app, None, format!("Loading {target}"), true);
    let result: Result<(), String> = runtime.block_on(async {
        tab.page.as_mut().expect("legacy page only")
            .navigate_with_wait(target, WaitUntil::Load)
            .await
            .map_err(|error| error.to_string())?;
        tab.page.as_mut().expect("legacy page only").settle(180).await;
        tab.page.as_mut().expect("legacy page only").prepare_screenshot_resources(300).await;
        Ok(())
    });

    match result {
        Ok(()) => {
            let url = tab.page.as_mut().expect("legacy page only").url_string();
            let title = document_title(tab.page.as_mut().expect("legacy page only"));
            let blocked_query = blocked_google_search_query(target, &url);
            if let Some(index) = history_index {
                tab.history.select(index);
            } else {
                tab.history.record(url.clone());
            }
            tab.address = url.clone();
            tab.title = if blocked_query.is_some() {
                "Google search unavailable".to_string()
            } else if title.is_empty() {
                "Untitled page".into()
            } else {
                title.clone()
            };
            tab.blocked_search = blocked_query;
            tab.last_frame = None;
            if tab.blocked_search.is_none() && browser_data.settings().save_history {
                let _ = browser_data.record_visit(title.clone(), url.clone());
            }
            let message = if tab.blocked_search.is_some() {
                "Google requested traffic verification".to_string()
            } else if title.is_empty() {
                "Page loaded".to_string()
            } else {
                format!("Page loaded: {title}")
            };
            report(app, Some(url), message, false);
            publish_tab_title(app, &tab.title);
            publish_buttons(app, tab);
            publish_search_blocked(app, tab);
            if tab.blocked_search.is_some() {
                let _ = app.emit("browser-frame", String::new());
            } else {
                capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), app, &mut tab.last_frame);
            }
        }
        Err(error) => report(app, None, format!("Navigation error: {error}"), false),
    }
    }
}

#[cfg(not(feature = "servo-embed"))]
fn settle_page(page: &mut Page, runtime: &tokio::runtime::Runtime, app: &impl ShellHost, ms: u64) {
    runtime.block_on(page.settle(ms));
    let loading = page.has_pending_navigation();
    if loading {
        report(app, None, "Loading page".into(), true);
    }
    match runtime.block_on(page.process_pending_navigation()) {
        Ok(_) if loading => {
            runtime.block_on(page.prepare_screenshot_resources(180));
            report(app, None, "Page loaded".into(), false);
        }
        Err(error) => report(app, None, format!("Navigation error: {error}"), false),
        _ => {}
    }
}

/// Observe website navigation after the engine has committed its URL.
#[cfg(not(feature = "servo-embed"))]
fn sync_history(tab: &mut BrowserTab, app: &impl ShellHost, browser_data: &BrowserDataStore) -> bool {
    let url = tab.page.as_mut().expect("legacy page only").url_string();
    if (url.starts_with("https://") || url.starts_with("http://"))
        && tab.history.current() != Some(url.as_str())
    {
        // Site-initiated searches may redirect without going through the
        // address-bar Navigate command. The trusted Google continue= URL
        // provides the original search query in that case.
        let blocked = blocked_google_search_query(&tab.address, &url);
        tab.history.record(url.clone());
        let title = document_title(tab.page.as_mut().expect("legacy page only"));
        tab.address = url.clone();
        tab.title = if blocked.is_some() {
            "Google search unavailable".to_string()
        } else if title.is_empty() {
            "Untitled page".into()
        } else {
            title.clone()
        };
        tab.blocked_search = blocked;
        if tab.blocked_search.is_none() && browser_data.settings().save_history {
            let _ = browser_data.record_visit(title.clone(), url.clone());
        }
        let message = if tab.blocked_search.is_some() {
            "Google requested traffic verification".to_string()
        } else if title.is_empty() {
            "Page loaded".to_string()
        } else {
            format!("Page loaded: {title}")
        };
        report(app, Some(url), message, false);
        publish_tab_title(app, &tab.title);
        publish_buttons(app, tab);
        publish_search_blocked(app, tab);
        if tab.blocked_search.is_some() {
            let _ = app.emit("browser-frame", String::new());
        }
        return true;
    }
    false
}

fn publish_active_tab(app: &impl ShellHost, tabs: &mut [BrowserTab], active_id: &str, viewport: Viewport) {
    publish_tab_list(app, tabs, active_id);
    let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) else {
        return;
    };
    report(
        app,
        if tab.address.is_empty() { None } else { Some(tab.address.clone()) },
        if tab.address.is_empty() { "New tab".into() } else { tab.title.clone() },
        false,
    );
    publish_tab_title(app, &tab.title);
    publish_buttons(app, tab);
    publish_search_blocked(app, tab);
    tab.last_frame = None;
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    if let Some(bridge) = app.renderer() {
        let _ = bridge.send(servo_embed::Control::Select { tab: tab.id.clone() });
        let _ = app.emit("browser-frame", String::new());
        return;
    }
    #[cfg(not(feature = "servo-embed"))]
    if tab.blocked_search.is_some() {
        let _ = app.emit("browser-frame", String::new());
    } else if tab.address.starts_with("http://") || tab.address.starts_with("https://") {
        capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), app, &mut tab.last_frame);
    } else {
        let _ = app.emit("browser-frame", String::new());
    }
}

// Query Windows directly without loading an additional runtime dependency.
#[cfg(all(feature = "servo-embed", target_os = "windows"))]
fn system_memory_pressure() -> bool {
    #[repr(C)]
    struct MemoryStatus {
        length: u32,
        load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(status: *mut MemoryStatus) -> i32;
    }
    let mut status = MemoryStatus {
        length: std::mem::size_of::<MemoryStatus>() as u32,
        load: 0, total_phys: 0, avail_phys: 0, total_page_file: 0,
        avail_page_file: 0, total_virtual: 0, avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // Failure must not trigger aggressive discarding.
    (unsafe { GlobalMemoryStatusEx(&mut status) != 0 }) &&
        (status.load >= 90 || status.avail_phys < 512 * 1024 * 1024)
}

pub(crate) fn engine_thread(
    app: impl ShellHost,
    browser_data: Arc<BrowserDataStore>,
    commands: mpsc::Receiver<Command>,
) {
    // Font configuration must happen before the renderer initializes its
    // process-wide font database. Loading a curated set avoids scanning all
    // installed Windows fonts (which can be very large).
    #[cfg(not(feature = "servo-embed"))]
    font_fallback::configure_desktop_fonts();

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            report(&app, None, format!("Engine startup failed: {error}"), false);
            return;
        }
    };

    // Synchronous V8/DOM callbacks (click, scroll, input, evaluation and page
    // teardown) can start Tokio-backed fetches outside runtime.block_on().
    // Enter the runtime for the entire engine-thread lifetime so async ops
    // always find a reactor. block_on below still drives their progress.
    let _engine_runtime_guard = runtime.enter();

    // All page isolates stay on this thread. Tabs share cookies and the HTTP
    // client through BrowserContext while keeping their DOM and JS realm apart.
    // Skip BrowserContext and all unused V8-backed Page allocations when
    // external websites are rendered exclusively by the Servo sidecar.
    #[cfg(feature = "servo-embed")]
    let context: Option<Arc<BrowserContext>> = None;
    #[cfg(not(feature = "servo-embed"))]
    let context = app.browser_context().or_else(|| Some(Arc::new(BrowserContext::new("nova-default".to_owned()))));
    let mut viewport = Viewport::DEFAULT;
    // Recover tab metadata without opening every saved website at once.
    // Inactive tabs are restored lazily when the user selects them.
    let stored = if browser_data.settings().startup == "restore" {
        browser_data.session()
    } else {
        BrowserSession::default()
    };
    let selected_index = stored.active_index;
    let had_saved_tabs = !stored.tabs.is_empty();
    let mut tabs: Vec<BrowserTab> = stored.tabs.into_iter().enumerate()
        .map(|(index, saved)| BrowserTab::restored(
            format!("nova-tab-{}", index + 1), context.clone(), viewport, saved,
        ))
        .collect();
    if tabs.is_empty() {
        tabs.push(BrowserTab::new("nova-tab-1".into(), context.clone(), viewport));
    }
    let mut active_id = tabs[selected_index.min(tabs.len() - 1)].id.clone();
    let mut next_tab_id = tabs.len() as u64 + 1;
    let mut recently_closed: Vec<SessionTab> = Vec::new();
    let mut frontend_ready = false;
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    let mut inactive_since = std::collections::HashMap::<String, std::time::Instant>::new();
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    let mut last_recovery: Option<std::time::Instant> = None;
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    let mut pressure_sample = (std::time::Instant::now(), system_memory_pressure());
    #[cfg(all(feature = "servo-embed", target_os = "windows"))]
    let mut resource_config: Option<(bool, String)> = None;

    loop {
        #[cfg(all(feature = "servo-embed", target_os = "windows"))]
        {
            inactive_since.retain(|id, _| id != &active_id && tabs.iter().any(|tab| &tab.id == id));
            let now = std::time::Instant::now();
            for tab in &tabs {
                if tab.id != active_id {
                    inactive_since.entry(tab.id.clone()).or_insert(now);
                }
            }
            let settings = browser_data.settings();
            let config = (settings.block_trackers, settings.blocked_domains.clone());
            if resource_config.as_ref() != Some(&config) {
                if let Some(bridge) = app.renderer() {
                    if bridge.send(servo_embed::Control::ResourceBlocking {
                        enabled: config.0, extra_domains: config.1.clone(),
                    }).is_ok() {
                        resource_config = Some(config);
                    }
                }
            }
            if frontend_ready && settings.memory_saver {
                if pressure_sample.0.elapsed() >= Duration::from_secs(5) {
                    pressure_sample = (now, system_memory_pressure());
                }
                let delay = Duration::from_secs(if pressure_sample.1 { 300 } else { u64::from(settings.sleep_minutes) * 60 });
                if let Some(bridge) = app.renderer() {
                    let mut changed = false;
                    for tab in &mut tabs {
                        if tab.id == active_id || tab.restore_url.is_some() ||
                            !inactive_since.get(&tab.id).is_some_and(|since| since.elapsed() >= delay) {
                            continue;
                        }
                        let Ok(url) = url::Url::parse(&tab.address) else { continue };
                        if !matches!(url.scheme(), "http" | "https") { continue; }
                        let Some(host) = url.host_str() else { continue };
                        if settings.sleep_exclusions.split(|c: char| c.is_whitespace() || c == ',')
                            .filter(|s| !s.is_empty()).any(|s| {
                                let domain = s.trim_start_matches('.').to_ascii_lowercase();
                                host == domain || host.ends_with(&format!(".{domain}"))
                            }) { continue; }
                        if bridge.send(servo_embed::Control::Close { tab: tab.id.clone() }).is_ok() {
                            tab.restore_url = Some(tab.address.clone());
                            tab.servo_can_back = false;
                            tab.servo_can_forward = false;
                            tab.servo_last_recorded_url = None;
                            changed = true;
                        }
                    }
                    if changed {
                        publish_tab_list(&app, &tabs, &active_id);
                        persist_session(&browser_data, &tabs, &active_id);
                    }
                }
            }
        }
        match commands.recv_timeout(Duration::from_millis(500)) {
            Ok(Command::FrontendReady) => {
                if frontend_ready { continue; }
                frontend_ready = true;
                publish_active_tab(&app, &mut tabs, &active_id, viewport);
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if let Some(url) = tab.restore_url.take() {
                        navigate(tab, &runtime, viewport, &app, &browser_data, &url, None);
                    } else if tab.address.is_empty() && !had_saved_tabs {
                        let settings = browser_data.settings();
                        let target = if settings.startup == "homepage" {
                            settings.homepage.as_str()
                        } else {
                            "nova://home"
                        };
                        navigate(tab, &runtime, viewport, &app, &browser_data, target, None);
                    }
                }
                publish_tab_list(&app, &tabs, &active_id);
                persist_session(&browser_data, &tabs, &active_id);
            }
            Ok(Command::Navigate(raw)) => {
                let search_engine = browser_data.settings().search_engine;
                match normalize_address_with_search(&raw, &search_engine) {
                    Ok(url) => {
                        if let Some(index) = tabs.iter().position(|tab| tab.id == active_id) {
                            publish_tab_list(&app, &tabs, &active_id);
                            tabs[index].restore_url = None;
                            navigate(&mut tabs[index], &runtime, viewport, &app, &browser_data, &url, None);
                            publish_tab_list(&app, &tabs, &active_id);
                            persist_session(&browser_data, &tabs, &active_id);
                        }
                    }
                    Err(error) => report(&app, None, error.to_string(), false),
                }
            }
            Ok(Command::SearchWithProvider(query, provider)) => {
                // A provider switch is user-initiated and never updates
                // the persisted default search engine.
                match build_search_url(&query, &provider) {
                    Ok(url) => {
                        if let Some(index) = tabs.iter().position(|tab| tab.id == active_id) {
                            tabs[index].restore_url = None;
                            navigate(&mut tabs[index], &runtime, viewport, &app, &browser_data, &url, None);
                            publish_tab_list(&app, &tabs, &active_id);
                            persist_session(&browser_data, &tabs, &active_id);
                        }
                    }
                    Err(error) => report(&app, None, error.to_string(), false),
                }
            }
            Ok(Command::DismissSearchBlock) => {
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if tab.blocked_search.take().is_some() {
                        publish_search_blocked(&app, tab);
                        tab.last_frame = None;
                        #[cfg(not(feature = "servo-embed"))]
                        capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), &app, &mut tab.last_frame);
                    }
                }
            }
            Ok(command @ (Command::NewTab | Command::NewTabAt(_))) => {
                let requested = match command {
                    Command::NewTabAt(address) => Some(address),
                    _ => None,
                };
                if requested.as_deref() == Some("nova://settings") {
                    if let Some(tab) = tabs.iter_mut().find(|tab| tab.address == "nova://settings") {
                        active_id = tab.id.clone();
                        tab.restore_url = None;
                        tab.history.record(tab.address.clone());
                        publish_active_tab(&app, &mut tabs, &active_id, viewport);
                        persist_session(&browser_data, &tabs, &active_id);
                        continue;
                    }
                }
                if tabs.len() >= MAX_TABS {
                    report(&app, None, format!("Too many tabs (maximum {MAX_TABS})"), false);
                    continue;
                }
                let id = format!("nova-tab-{next_tab_id}");
                next_tab_id += 1;
                tabs.push(BrowserTab::new(id.clone(), context.clone(), viewport));
                active_id = id;
                if requested.is_none() {
                    publish_active_tab(&app, &mut tabs, &active_id, viewport);
                }
                let settings = browser_data.settings();
                let new_tab_target = match settings.new_tab.as_str() {
                    "nova" => Some("nova://home"),
                    "homepage" => Some(settings.homepage.as_str()),
                    _ => None,
                };
                if let Some(target) = requested.as_deref().or(new_tab_target) {
                    if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                        navigate(tab, &runtime, viewport, &app, &browser_data, target, None);
                    }
                }
                publish_tab_list(&app, &tabs, &active_id);
                persist_session(&browser_data, &tabs, &active_id);
            }
            Ok(Command::CloseTab(id)) => {
                if tabs.len() > 1 {
                    if let Some(closing_index) = tabs.iter().position(|tab| tab.id == id) {
                        let old_active_index = tabs.iter().position(|tab| tab.id == active_id).unwrap_or(0);
                        let closing_active = id == active_id;
                        let closed_tab = tabs.remove(closing_index);
                        recently_closed.push(SessionTab {
                            title: closed_tab.title.clone(),
                            url: closed_tab.address.clone(),
                        });
                        if recently_closed.len() > 16 {
                            recently_closed.remove(0);
                        }
                        #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                        if let Some(bridge) = app.renderer() {
                            let _ = bridge.send(servo_embed::Control::Close {
                                tab: closed_tab.id.clone(),
                            });
                        }
                        runtime.block_on(async { drop(closed_tab) });
                        if closing_active {
                            let next_index = old_active_index.saturating_sub(1).min(tabs.len() - 1);
                            active_id = tabs[next_index].id.clone();
                            publish_active_tab(&app, &mut tabs, &active_id, viewport);
                            // Closing the active tab can select a discarded or restored tab.
                            if let Some(url) = tabs[next_index].restore_url.take() {
                                navigate(&mut tabs[next_index], &runtime, viewport, &app, &browser_data, &url, None);
                                publish_tab_list(&app, &tabs, &active_id);
                            }
                        } else {
                            publish_tab_list(&app, &tabs, &active_id);
                        }
                        persist_session(&browser_data, &tabs, &active_id);
                    }
                }
            }
            Ok(Command::SleepTab(id)) => {
                // Only background Servo website views can be discarded.
                // The browser owns URL/title metadata and lazily creates a
                // fresh Servo WebView when the user switches back to the tab.
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if id != active_id {
                    let candidate = tabs.iter().position(|tab| tab.id == id
                        && tab.restore_url.is_none()
                        && (tab.address.starts_with("http://")
                            || tab.address.starts_with("https://")));
                    if let Some(index) = candidate {
                        if let Some(bridge) = app.renderer() {
                            match bridge.send(servo_embed::Control::Close { tab: id.clone() }) {
                                Ok(()) => {
                                    let tab = &mut tabs[index];
                                    tab.restore_url = Some(tab.address.clone());
                                    tab.servo_can_back = false;
                                    tab.servo_can_forward = false;
                                    tab.servo_last_recorded_url = None;
                                    publish_tab_list(&app, &tabs, &active_id);
                                    persist_session(&browser_data, &tabs, &active_id);
                                }
                                Err(error) => report(&app, None,
                                    format!("Navigation error: Could not sleep tab: {error}"), false),
                            }
                        }
                    }
                }
                #[cfg(not(all(feature = "servo-embed", target_os = "windows")))]
                let _ = id;
            }
            Ok(Command::ReopenTab) => {
                if tabs.len() < MAX_TABS {
                    if let Some(saved) = recently_closed.pop() {
                        let id = format!("nova-tab-{next_tab_id}");
                        next_tab_id += 1;
                        let target = saved.url.clone();
                        tabs.push(BrowserTab::restored(id.clone(), context.clone(), viewport, saved));
                        active_id = id;
                        publish_active_tab(&app, &mut tabs, &active_id, viewport);
                        if !target.is_empty() {
                            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                                tab.restore_url = None;
                                navigate(tab, &runtime, viewport, &app, &browser_data, &target, None);
                            }
                        }
                        publish_tab_list(&app, &tabs, &active_id);
                        persist_session(&browser_data, &tabs, &active_id);
                    }
                }
            }
            Ok(Command::ActivateTab(id)) => {
                if tabs.iter().any(|tab| tab.id == id) && active_id != id {
                    active_id = id;
                    publish_active_tab(&app, &mut tabs, &active_id, viewport);
                    if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                        if let Some(url) = tab.restore_url.take() {
                            navigate(tab, &runtime, viewport, &app, &browser_data, &url, None);
                            publish_tab_list(&app, &tabs, &active_id);
                        }
                    }
                    persist_session(&browser_data, &tabs, &active_id);
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoCycleTab(backwards)) => {
                if tabs.len() > 1 {
                    let current = tabs.iter().position(|tab| tab.id == active_id).unwrap_or(0);
                    let next = if backwards {
                        (current + tabs.len() - 1) % tabs.len()
                    } else {
                        (current + 1) % tabs.len()
                    };
                    // Reuse the existing ActivateTab path (including lazy
                    // wakeup of sleeping or session-restored Servo tabs).
                    let _ = app.commands().send(Command::ActivateTab(tabs[next].id.clone()));
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoActivateIndex(index)) => {
                if let Some(tab) = tabs.get(index) {
                    let _ = app.commands().send(Command::ActivateTab(tab.id.clone()));
                }
            }
            Ok(Command::Back) => {
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                {
                    let restored = if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                        if tab.address == "nova://home" {
                            if let Some((url, title)) = tab.servo_home_back.take() {
                                tab.address = url;
                                tab.title = title;
                                tab.servo_home_forward = true;
                                true
                            } else { false }
                        } else { false }
                    } else { false };
                    if restored {
                        publish_active_tab(&app, &mut tabs, &active_id, viewport);
                        persist_session(&browser_data, &tabs, &active_id);
                        continue;
                    }
                }
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if let Some(bridge) = app.renderer() {
                    let _ = bridge.send(servo_embed::Control::Back { tab: active_id.clone() });
                    continue;
                }
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if let Some((index, url)) = tab.history.previous() {
                        navigate(tab, &runtime, viewport, &app, &browser_data, &url, Some(index));
                        publish_tab_list(&app, &tabs, &active_id);
                        persist_session(&browser_data, &tabs, &active_id);
                    }
                }
            }
            Ok(Command::Forward) => {
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                {
                    let to_home = tabs.iter().any(|tab|
                        tab.id == active_id && tab.address != "nova://home"
                            && tab.servo_home_forward);
                    if to_home {
                        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                            navigate(tab, &runtime, viewport, &app, &browser_data, "nova://home", None);
                        }
                        publish_tab_list(&app, &tabs, &active_id);
                        persist_session(&browser_data, &tabs, &active_id);
                        continue;
                    }
                }
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if let Some(bridge) = app.renderer() {
                    let _ = bridge.send(servo_embed::Control::Forward { tab: active_id.clone() });
                    continue;
                }
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if let Some((index, url)) = tab.history.next() {
                        navigate(tab, &runtime, viewport, &app, &browser_data, &url, Some(index));
                        publish_tab_list(&app, &tabs, &active_id);
                        persist_session(&browser_data, &tabs, &active_id);
                    }
                }
            }
            Ok(Command::Reload) => {
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if let Some(bridge) = app.renderer() {
                    if tabs.iter().any(|tab| tab.id == active_id &&
                        (tab.address.starts_with("http://") || tab.address.starts_with("https://"))) {
                        if let Err(error) = bridge.send(servo_embed::Control::Reload { tab: active_id.clone() }) {
                            report(&app, None, format!("Navigation error: Could not reload tab: {error}"), false);
                        }
                        continue;
                    }
                }
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if let Some(url) = tab.history.current().map(str::to_owned) {
                        navigate(tab, &runtime, viewport, &app, &browser_data, &url, None);
                        publish_tab_list(&app, &tabs, &active_id);
                        persist_session(&browser_data, &tabs, &active_id);
                    }
                }
            }
            Ok(Command::Zoom(percent)) => {
                let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id
                    && tab.blocked_search.is_none() && engine_api::external_page_url(&tab.address).is_ok()) else { continue; };
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if let Some(bridge) = app.renderer() {
                    if let Err(error) = bridge.send(servo_embed::Control::Zoom { tab: tab.id.clone(), percent }) {
                        report(&app, None, format!("Navigation error: {error}"), false);
                        continue;
                    }
                }
                tab.zoom = percent;
                #[cfg(not(feature = "servo-embed"))]
                if let Some(page) = tab.page.as_mut() {
                    let size = viewport.zoomed(percent);
                    page.set_viewport(size.css_size());
                    tab.last_frame = None;
                    capture(page, size, &app, &mut tab.last_frame);
                }
                publish_tab_list(&app, &tabs, &active_id);
            }
            Ok(Command::Find { tab: tab_id, request, query, index }) => {
                let Some(tab) = tabs.iter_mut().find(|tab| tab.id == tab_id && tab.id == active_id
                    && tab.blocked_search.is_none() && engine_api::external_page_url(&tab.address).is_ok()) else { continue; };
                #[cfg(all(feature = "servo-embed", target_os = "windows"))]
                if let Some(bridge) = app.renderer() {
                    let _ = bridge.send(servo_embed::Control::Find { tab: tab_id, request, query, index });
                }
                #[cfg(not(feature = "servo-embed"))]
                if let Some(page) = tab.page.as_mut() {
                    let query = serde_json::to_string(&query).expect("serializing a string");
                    let script = format!("({})({query}, {index})", include_str!("page_find.js").trim());
                    let result = page.evaluate(&script);
                    let _ = app.emit("browser-find-result", serde_json::json!({"tab":tab_id,"request":request,"result":result}));
                    capture(page, viewport.zoomed(tab.zoom), &app, &mut tab.last_frame);
                }
            }
            Ok(Command::OpenLinkAt(x, y)) => {
                #[cfg(not(feature = "servo-embed"))]
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id && tab.blocked_search.is_none()) {
                    let page = tab.page.as_mut().expect("legacy page only");
                    if let Some(url) = input::link_at(page, viewport.zoomed(tab.zoom), x, y) {
                        let _ = app.commands().send(Command::NewTabAt(url));
                    }
                }
                #[cfg(feature = "servo-embed")]
                let _ = (x, y);
            }
            Ok(Command::Resize(width, height)) => {
                #[cfg(feature = "servo-embed")]
                continue;
                #[cfg(not(feature = "servo-embed"))]
                if let Some(next) = Viewport::from_window(width, height) {
                    if next.width != viewport.width || next.height != viewport.height {
                        viewport = next;
                        for tab in &mut tabs {
                            tab.page.as_mut().expect("legacy page only").set_viewport(next.zoomed(tab.zoom).css_size());
                            tab.last_frame = None;
                        }
                        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                            if tab.blocked_search.is_none()
                                && (tab.address.starts_with("http://") || tab.address.starts_with("https://"))
                            {
                                capture(tab.page.as_ref().expect("legacy page only"), next.zoomed(tab.zoom), &app, &mut tab.last_frame);
                            }
                        }
                    }
                }
            }
            Ok(Command::Click(x, y)) => {
                #[cfg(feature = "servo-embed")]
                continue;
                #[cfg(not(feature = "servo-embed"))]
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if tab.blocked_search.is_none()
                        && (tab.address.starts_with("http://") || tab.address.starts_with("https://"))
                    {
                        let page = tab.page.as_mut().expect("legacy page only");
                        let size = viewport.zoomed(tab.zoom);
                        if let Some(url) = input::click(page, size, x, y) {
                            let _ = app.commands().send(Command::NewTabAt(url));
                            continue;
                        }
                        settle_page(tab.page.as_mut().expect("legacy page only"), &runtime, &app, 60);
                        let history_changed = sync_history(tab, &app, &browser_data);
                        if tab.blocked_search.is_none() {
                            capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), &app, &mut tab.last_frame);
                        }
                        publish_tab_list(&app, &tabs, &active_id);
                        if history_changed {
                            persist_session(&browser_data, &tabs, &active_id);
                        }
                    }
                }
            }
            Ok(Command::Scroll(x, y, dx, dy)) => {
                #[cfg(feature = "servo-embed")]
                continue;
                #[cfg(not(feature = "servo-embed"))]
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if tab.blocked_search.is_none()
                        && (tab.address.starts_with("http://") || tab.address.starts_with("https://"))
                    {
                        input::scroll(tab.page.as_mut().expect("legacy page only"), viewport.zoomed(tab.zoom), x, y, dx, dy);
                        settle_page(tab.page.as_mut().expect("legacy page only"), &runtime, &app, 40);
                        let history_changed = sync_history(tab, &app, &browser_data);
                        if tab.blocked_search.is_none() {
                            capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), &app, &mut tab.last_frame);
                        }
                        if history_changed {
                            publish_tab_list(&app, &tabs, &active_id);
                            persist_session(&browser_data, &tabs, &active_id);
                        }
                    }
                }
            }
            Ok(Command::Type(key)) => {
                #[cfg(feature = "servo-embed")]
                continue;
                #[cfg(not(feature = "servo-embed"))]
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if tab.blocked_search.is_none()
                        && (tab.address.starts_with("http://") || tab.address.starts_with("https://"))
                    {
                        input::key(tab.page.as_mut().expect("legacy page only"), &key);
                        settle_page(tab.page.as_mut().expect("legacy page only"), &runtime, &app, 40);
                        let history_changed = sync_history(tab, &app, &browser_data);
                        if tab.blocked_search.is_none() {
                            capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), &app, &mut tab.last_frame);
                        }
                        publish_tab_list(&app, &tabs, &active_id);
                        if history_changed {
                            persist_session(&browser_data, &tabs, &active_id);
                        }
                    }
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoLocation(tab_id, url)) => {
                if engine_api::external_page_url(&url).is_err() { continue; }
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == tab_id) {
                    // Ignore late notifications from WebViews that were closed
                    // when their background tabs went to sleep.
                    if tab.restore_url.is_some() { continue; }
                    // The hidden WebView may redirect or finish loading after
                    // its tab switched to nova://home. Preserve the trusted
                    // internal route and update only its return target.
                    if matches!(tab.address.as_str(), "nova://home" | "nova://settings") {
                        if let Some((previous_url, _)) = tab.servo_home_back.as_mut() {
                            *previous_url = url;
                        }
                        continue;
                    }
                    if tab.address != url {
                        if let Some(query) = blocked_google_search_query(&tab.address, &url) {
                            tab.blocked_search = Some(query);
                        }
                        tab.history.record(url.clone());
                        tab.address = url.clone();
                    }
                    // A typed URL was already put in tab.address before
                    // Servo loaded it; don't use address inequality as the
                    // signal for recording visits.
                    if tab.servo_last_recorded_url.as_deref() != Some(url.as_str()) {
                        tab.servo_last_recorded_url = Some(url.clone());
                        if tab.blocked_search.is_none() && browser_data.settings().save_history {
                            let _ = browser_data.record_visit(tab.title.clone(), url.clone());
                        }
                    }
                    if tab_id == active_id {
                        publish_search_blocked(&app, tab);
                        report(&app, Some(url), "Page loaded".into(), false);
                        publish_buttons(&app, tab);
                    }
                    publish_tab_list(&app, &tabs, &active_id);
                    persist_session(&browser_data, &tabs, &active_id);
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoTitle(tab_id, title)) => {
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == tab_id) {
                    if tab.restore_url.is_some() { continue; }
                    let title = if title.trim().is_empty() {
                        "Untitled page".to_string()
                    } else { title };
                    if tab.address == "nova://home" {
                        // A previously loaded site can finish title updates
                        // while its WebView is hidden behind Nova Home.
                        if let Some((_, previous_title)) = tab.servo_home_back.as_mut() {
                            *previous_title = title;
                        }
                        continue;
                    }
                    if tab.title == title { continue; }
                    tab.title = title;
                    if browser_data.settings().save_history {
                        let _ = browser_data.update_visit_title(&tab.address, &tab.title);
                    }
                    if tab_id == active_id { publish_tab_title(&app, &tab.title); }
                    publish_tab_list(&app, &tabs, &active_id);
                    persist_session(&browser_data, &tabs, &active_id);
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoHistory(tab_id, back, forward)) => {
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == tab_id) {
                    if tab.restore_url.is_some() { continue; }
                    tab.servo_can_back = back;
                    tab.servo_can_forward = forward;
                    if tab_id == active_id { publish_buttons(&app, tab); }
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoError(tab_id, error)) => {
                if tab_id == active_id && tabs.iter().any(|tab|
                    tab.id == tab_id && tab.address != "nova://home")
                {
                    report(&app, None, format!("Navigation error: Servo: {error}"), false);
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoConsole(result)) => {
                let _ = app.emit("browser-console-result", result);
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoFind(result)) => {
                let _ = app.emit("browser-find-result", result);
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoFindShortcut) => {
                app.focus_address();
                let _ = app.emit("browser-find-shortcut", ());
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoSiteData(result)) => {
                let _ = app.emit("browser-site-data-result", result);
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoPermissionDenied(tab_id)) => {
                // A background or discarded page must not interrupt the active tab.
                if tab_id == active_id && tabs.iter().any(|tab|
                    tab.id == tab_id && tab.restore_url.is_none() &&
                    (tab.address.starts_with("https://") || tab.address.starts_with("http://")))
                {
                    let _ = app.emit("browser-permission-denied", tab_id);
                }
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoFocusAddress) => {
                // Ctrl+L from the native child HWND needs to return focus to
                // NovaBrowser's trusted WebView2 address bar.
                app.focus_address();
                let _ = app.emit("browser-focus-address", ());
            }
            #[cfg(all(feature = "servo-embed", target_os = "windows"))]
            Ok(Command::ServoExited(reason)) => {
                // Native history belongs to the exited renderer, not the saved session.
                for tab in &mut tabs {
                    tab.servo_can_back = false;
                    tab.servo_can_forward = false;
                    tab.servo_last_recorded_url = None;
                }
                if let Some(tab) = tabs.iter().find(|tab| tab.id == active_id) {
                    publish_buttons(&app, tab);
                }
                persist_session(&browser_data, &tabs, &active_id);
                for tab in &mut tabs {
                    tab.servo_home_back = None;
                    tab.servo_home_forward = false;
                    if tab.address.starts_with("http://") || tab.address.starts_with("https://") {
                        tab.restore_url = Some(tab.address.clone());
                    }
                }
                publish_tab_list(&app, &tabs, &active_id);
                // Limit restart attempts to avoid a tight crash loop.
                if last_recovery.is_some_and(|last| last.elapsed() < Duration::from_secs(60)) {
                    report(&app, None, format!("Navigation error: Servo repeatedly exited: {reason}. Restart NovaBrowser."), false);
                    continue;
                }
                last_recovery = Some(std::time::Instant::now());
                if let Some(bridge) = app.renderer() {
                    match bridge.restart(app.commands().clone()) {
                        Ok(()) => {
                            let settings = browser_data.settings();
                            resource_config = None;
                            if bridge.send(servo_embed::Control::ResourceBlocking {
                                enabled: settings.block_trackers,
                                extra_domains: settings.blocked_domains.clone(),
                            }).is_ok() {
                                resource_config = Some((settings.block_trackers, settings.blocked_domains));
                            }
                            publish_active_tab(&app, &mut tabs, &active_id, viewport);
                            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                                if let Some(url) = tab.restore_url.take() {
                                    navigate(tab, &runtime, viewport, &app, &browser_data, &url, None);
                                }
                            }
                            publish_tab_list(&app, &tabs, &active_id);
                        }
                        Err(error) => report(&app, None, format!("Navigation error: Servo recovery failed: {error}"), false),
                    }
                }
            }
            Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                persist_session(&browser_data, &tabs, &active_id);
                break;
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                #[cfg(feature = "servo-embed")]
                continue;
                #[cfg(not(feature = "servo-embed"))]
                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == active_id) {
                    if tab.blocked_search.is_none()
                        && (tab.address.starts_with("http://") || tab.address.starts_with("https://"))
                    {
                        let page = tab.page.as_mut().expect("legacy page only");
                        settle_page(page, &runtime, &app, 50);
                        runtime.block_on(page.prepare_screenshot_resources(75));
                        let history_changed = sync_history(tab, &app, &browser_data);
                        if tab.blocked_search.is_none() {
                            capture(tab.page.as_ref().expect("legacy page only"), viewport.zoomed(tab.zoom), &app, &mut tab.last_frame);
                        }
                        publish_tab_list(&app, &tabs, &active_id);
                        if history_changed {
                            persist_session(&browser_data, &tabs, &active_id);
                        }
                    }
                }
            }
        }
    }

    // Page teardown aborts document-owned background loads. Keep that work
    // inside Tokio's entered context so dropping a tab never loses its reactor.
    runtime.block_on(async move { drop(tabs) });
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use serde_json::Value;

    struct MockShell {
        commands: mpsc::Sender<Command>,
        events: RefCell<Vec<(String, Value)>>,
    }

    impl ShellHost for MockShell {
        fn emit<T: Serialize + Clone>(&self, event: &str, payload: T) -> Result<(), String> {
            self.events.borrow_mut().push((event.into(),
                serde_json::to_value(payload).map_err(|e| e.to_string())?));
            Ok(())
        }
        fn commands(&self) -> &mpsc::Sender<Command> { &self.commands }
        #[cfg(all(feature = "servo-embed", target_os = "windows"))]
        fn renderer(&self) -> Option<&crate::servo_embed::ServoBridge> { None }
        #[cfg(all(feature = "servo-embed", target_os = "windows"))]
        fn focus_address(&self) {}
    }

    #[cfg(not(feature = "servo-embed"))]
    #[test]
    fn page_settling_follows_a_clicked_link() {
        let (commands, _rx) = mpsc::channel();
        let host = MockShell { commands, events: RefCell::new(Vec::new()) };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = runtime.enter();
        let mut page = Page::new("link-test".into(), Arc::new(BrowserContext::new("link-test".into())));
        let start = "data:text/html,%3Ca%20href%3D%27about%3Ablank%27%3EOpen%3C%2Fa%3E";
        runtime.block_on(page.navigate_with_wait(start, WaitUntil::Load)).unwrap();
        page.evaluate("document.querySelector('a').click()");
        assert!(page.has_pending_navigation());
        settle_page(&mut page, &runtime, &host, 30);
        assert!(!page.has_pending_navigation());
        assert_eq!(page.url_string(), "about:blank");
    }

    #[test]
    fn browser_metadata_is_published_without_a_webview_or_window() {
        let (commands, _rx) = mpsc::channel();
        let host = MockShell { commands, events: RefCell::new(Vec::new()) };
        let home = BrowserTab::new("nova-tab-1".into(), None, Viewport::DEFAULT);
        let mut sleeping = BrowserTab::new("nova-tab-2".into(), None, Viewport::DEFAULT);
        sleeping.address = "https://example.org/".into();
        sleeping.title = "Example".into();
        sleeping.restore_url = Some(sleeping.address.clone());
        publish_tab_list(&host, &[home, sleeping], "nova-tab-1");
        report(&host, None, "Navigation error: test".into(), false);
        let events = host.events.borrow();
        assert_eq!(events[0].0, "browser-tabs");
        let tabs = events[0].1.as_array().unwrap();
        assert_eq!(tabs.len(), 2);
        assert_eq!(tabs[0]["active"], serde_json::json!(true));
        assert_eq!(tabs[1]["sleeping"], serde_json::json!(true));
        assert_eq!(tabs[1]["address"], serde_json::json!("https://example.org/"));
        assert_eq!(events[1].0, "browser-status");
        assert_eq!(events[1].1["showStatus"], serde_json::json!(true));
        assert_eq!(events[1].1["loading"], serde_json::json!(false));
    }
}
