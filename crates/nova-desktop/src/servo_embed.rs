//! IPC adapter for the Servo website rendering process.
//! Servo's SpiderMonkey/ICU cannot share the root Cargo.lock with Obscura/V8.
//! The renderer is compiled separately under engines/servo-native.
//! It creates a native child HWND; NovaBrowser remains the only application.

use std::env;
use std::io::{BufReader, Write};
#[path = "ipc_line.rs"]
mod ipc_line;
use ipc_line::{read_frame, Frame, MAX_PAYLOAD};
use std::path::PathBuf;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::os::windows::process::CommandExt;
use std::sync::{mpsc, Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{json, Value};
use url::Url;
use crate::shell_host::Command;

#[derive(Debug)]
pub enum Control {
    Navigate { tab: String, url: Url },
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

const COMMAND_QUEUE_CAPACITY: usize = 64;

struct Process {
    commands: mpsc::SyncSender<Vec<u8>>,
    child: Mutex<Child>,
    alive: Arc<AtomicBool>,
}
impl Process {
    fn terminate(&self) {
        self.alive.store(false, Ordering::Release);
        // Never leave an orphan with a window parented to NovaBrowser's HWND.
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) { self.terminate(); }
}

#[derive(Clone)]
pub struct ServoBridge {
    process: Arc<Mutex<Arc<Process>>>,
    private_mode: bool,
    parent: isize,
}
impl ServoBridge {
    pub fn is_running(&self) -> bool {
        self.process.lock().map(|p| p.alive.load(Ordering::Acquire)).unwrap_or(false)
    }

    pub fn restart(&self, browser: mpsc::Sender<Command>) -> Result<(), String> {
        // Stop the old renderer before creating a new one. Do not hold the
        // shared process-slot mutex while waiting on the child.
        let previous = self.process.lock().map_err(|_| "Servo process lock poisoned")?.clone();
        previous.terminate();
        let replacement = start(self.parent, browser, self.private_mode)?;
        let next = replacement.process.lock().map_err(|_| "Servo process lock poisoned")?.clone();
        *self.process.lock().map_err(|_| "Servo process lock poisoned")? = next;
        Ok(())
    }

    pub fn send(&self, command: Control) -> Result<(), String> {
        let process = self.process.lock().map_err(|_| "Servo process lock poisoned")?.clone();
        if !process.alive.load(Ordering::Acquire) {
            return Err("Servo rendering process is not running".into());
        }
        let msg = match command {
            Control::Navigate { tab, url } => json!({"op":"navigate","tab":tab,"url":url.to_string()}),
            Control::Select { tab } => json!({"op":"select","tab":tab}),
            Control::Close { tab } => json!({"op":"close","tab":tab}),
            Control::Back { tab } => json!({"op":"back","tab":tab}),
            Control::Forward { tab } => json!({"op":"forward","tab":tab}),
            Control::Reload { tab } => json!({"op":"reload","tab":tab}),
            Control::Zoom { tab, percent } => json!({"op":"zoom","tab":tab,"percent":percent}),
            Control::Find { tab, request, query, index } => json!({"op":"find","tab":tab,"request":request,"query":query,"index":index}),
            Control::Layout { top, width, height, visible } => json!({
                "op":"layout","top":top,"width":width,"height":height,"visible":visible
            }),
            Control::ResourceBlocking { enabled, extra_domains } => json!({"op":"resource_blocking","enabled":enabled,"extra_domains":extra_domains}),
            Control::SiteData { request_id, action, site, offset } =>
                json!({"op":"site_data","request_id":request_id,"action":action,"site":site,"offset":offset}),
            Control::Console { request_id, tab, action } =>
                json!({"op":"console","request_id":request_id,"tab":tab,"action":action}),
            Control::Shutdown => json!({"op":"shutdown"}),
        };
        let mut bytes = serde_json::to_vec(&msg).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PAYLOAD {
            return Err("Servo command exceeds protocol size limit".into());
        }
        bytes.push(b'\n');
        // Success means queued, not acknowledged by the renderer. Never
        // block the UI or browser runtime on a full OS pipe.
        process.commands.try_send(bytes).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "Servo command queue is full; retry".to_owned(),
            mpsc::TrySendError::Disconnected(_) => "Servo command writer stopped".to_owned(),
        })
    }
}

// Explicit developer override wins. A packaged browser finds its own
// sibling sidecar, without depending on the build machine's source tree.
fn resolve_binary_path(
    override_path: Option<PathBuf>,
    executable: Option<&std::path::Path>,
    dev_path: PathBuf,
) -> PathBuf {
    if let Some(path) = override_path { return path; }
    if let Some(directory) = executable.and_then(std::path::Path::parent) {
        let sibling = directory.join("nova-servo-native.exe");
        if sibling.is_file() { return sibling; }
    }
    dev_path
}

fn binary_path() -> PathBuf {
    let executable = env::current_exe().ok();
    resolve_binary_path(
        env::var_os("NOVA_SERVO_SIDECAR_BIN").map(PathBuf::from),
        executable.as_deref(),
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../engines/servo-native/target/release/nova-servo-native.exe"),
    )
}

fn dispatch_event(msg: &Value, browser: &mpsc::Sender<Command>) -> Result<bool, String> {
    let get = |field| msg.get(field).and_then(Value::as_str).unwrap_or("");
    let tab = get("tab").to_string();
    match get("event") {
        "ready" => return Ok(true),
        "fatal" => return Err(get("message").to_owned()),
        "location" if tab.len() <= 128 && get("url").len() <= 4096 =>
            { let _ = browser.send(Command::ServoLocation(tab, get("url").into())); },
        "title" if tab.len() <= 128 && get("title").len() <= 8192 =>
            { let _ = browser.send(Command::ServoTitle(tab, get("title").into())); },
        "history" if tab.len() <= 128 => {
            let back = msg.get("back").and_then(Value::as_bool).unwrap_or(false);
            let forward = msg.get("forward").and_then(Value::as_bool).unwrap_or(false);
            let _ = browser.send(Command::ServoHistory(tab, back, forward));
        }
        "error" if tab.len() <= 128 => {
            let message = get("message").chars().take(512).collect();
            let _ = browser.send(Command::ServoError(tab, message));
        }
        "console_result" if !tab.is_empty() && tab.len() <= 128 &&
            !get("request_id").is_empty() && get("request_id").len() <= 128 &&
            matches!(get("action"), "start" | "stop" | "clear" | "list") &&
            msg.get("result").is_some_and(Value::is_object) => {
            let _ = browser.send(Command::ServoConsole(msg.clone()));
        }
        "site_data_result" if !get("request_id").is_empty() && get("request_id").len() <= 128 &&
            matches!(get("action"), "list" | "clear_site" | "clear_cookies" | "clear_session_cookies" | "clear_cache") &&
            msg.get("result").is_some_and(Value::is_object) => {
            let _ = browser.send(Command::ServoSiteData(msg.clone()));
        }
        "permission_denied" if !tab.is_empty() && tab.len() <= 128 => {
            let _ = browser.send(Command::ServoPermissionDenied(tab));
        }
        "focus_address" => { let _ = browser.send(Command::ServoFocusAddress); }
        "cycle_tab" => {
            let backwards = msg.get("backwards").and_then(Value::as_bool).unwrap_or(false);
            let _ = browser.send(Command::ServoCycleTab(backwards));
        }
        "activate_tab_index" => {
            if let Some(index) = msg.get("index").and_then(Value::as_u64).filter(|n| *n < 8) {
                let _ = browser.send(Command::ServoActivateIndex(index as usize));
            }
        }
        "new_tab" => { let _ = browser.send(Command::NewTab); }
        "open_link" if crate::engine_api::external_page_url(get("url")).is_ok() => {
            let _ = browser.send(Command::NewTabAt(get("url").to_owned()));
        }
        "find_result" if tab.len() <= 128 && msg.get("result").is_some_and(Value::is_array) => {
            let _ = browser.send(Command::ServoFind(msg.clone()));
        }
        "find_shortcut" => { let _ = browser.send(Command::ServoFindShortcut); }
        "reopen_tab" => { let _ = browser.send(Command::ReopenTab); }
        "close_tab" if tab.len() <= 128 => { let _ = browser.send(Command::CloseTab(tab)); }
        "back" => { let _ = browser.send(Command::Back); }
        "forward" => { let _ = browser.send(Command::Forward); }
        "reload" => { let _ = browser.send(Command::Reload); }
        _ => {}
    }
    Ok(false)
}

/// The host supplies its native HWND; no dependency on Tauri or WebView2.
pub fn start(parent: isize, browser: mpsc::Sender<Command>, private_mode: bool) -> Result<ServoBridge, String> {
    if parent == 0 { return Err("Invalid NovaBrowser parent HWND".into()); }
    let binary = binary_path();
    if !binary.is_file() {
        return Err(format!("Missing Servo renderer: {}. Use run-nova-servo.cmd.",binary.display()));
    }
    let mut launch = ProcessCommand::new(&binary);
    launch.arg("--parent-hwnd").arg(parent.to_string());
    if private_mode { launch.arg("--private"); }
    // CREATE_NO_WINDOW: the render-only child must not open a console
    // window; its stdout protocol and inherited stderr remain available.
    let mut child = launch
        .creation_flags(0x08000000)
        .stdin(Stdio::piped()).stdout(Stdio::piped())
        .stderr(Stdio::inherit()).spawn()
        .map_err(|e| format!("Cannot start Servo renderer: {e}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("Missing Servo IPC pipe".into());
    };
    let alive = Arc::new(AtomicBool::new(true));
    let (command_tx, command_rx) = mpsc::sync_channel::<Vec<u8>>(COMMAND_QUEUE_CAPACITY);
    let process = Arc::new(Process {
        commands: command_tx, child: Mutex::new(child), alive: alive.clone()
    });
    let writer_alive = alive.clone();
    let writer_browser = browser.clone();
    std::thread::Builder::new().name("nova-servo-writer".into())
        .spawn(move || {
            while let Ok(bytes) = command_rx.recv() {
                if !writer_alive.load(Ordering::Acquire) { break; }
                if let Err(error) = stdin.write_all(&bytes).and_then(|_| stdin.flush()) {
                    if writer_alive.swap(false, Ordering::AcqRel) {
                        let _ = writer_browser.send(Command::ServoExited(format!("Servo command pipe unavailable: {error}")));
                    }
                    break;
                }
            }
        }).map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("nova-servo-events".into())
        .spawn(move || {
            let mut startup = Some(tx);
            let mut fatal = None;
            let mut reader = BufReader::new(stdout);
            while let Ok(Some(frame)) = read_frame(&mut reader, MAX_PAYLOAD + 5) {
                if !alive.load(Ordering::Acquire) { break; }
                let Frame::Data(line) = frame else { continue };
                let Some(payload) = line.strip_prefix(b"NOVA\t") else { continue };
                let Ok(event) = serde_json::from_slice::<Value>(payload) else { continue };
                // Fail closed if a stale sidecar ignores the private launch flag.
                if private_mode && event.get("event").and_then(Value::as_str) == Some("ready") &&
                    event.get("private_mode").and_then(Value::as_bool) != Some(true) {
                    fatal = Some("Servo renderer did not confirm private mode".into());
                    break;
                }
                match dispatch_event(&event, &browser) {
                    Ok(true) => { if let Some(tx) = startup.take() { let _ = tx.send(Ok(())); } }
                    Ok(false) => {}
                    Err(error) => {
                        fatal = Some(error);
                        break;
                    }
                }
            }
            let was_alive = alive.swap(false, Ordering::AcqRel);
            let reason = fatal.unwrap_or_else(|| "renderer process closed its event pipe".into());
            if let Some(tx) = startup.take() {
                let _ = tx.send(Err(format!("Servo renderer quit during startup: {reason}")));
            } else if was_alive {
                // Surface unexpected sidecar termination in the existing
                // NovaBrowser status UI. Never silently strand a loading tab.
                let _ = browser.send(Command::ServoExited(reason));
            }
        }).map_err(|e| e.to_string())?;
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(())) => Ok(ServoBridge { process: Arc::new(Mutex::new(process)), private_mode, parent }),
        Ok(Err(error)) => Err(format!("Servo renderer startup failed: {error}")),
        Err(_) => Err("Servo renderer startup timed out; check stderr".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renderer_resolution_prefers_explicit_override_then_packaged_sibling() {
        let directory = std::env::temp_dir().join(format!(
            "nova-sidecar-path-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let desktop = directory.join("nova-desktop.exe");
        let sibling = directory.join("nova-servo-native.exe");
        let fallback = directory.join("dev").join("nova-servo-native.exe");
        assert_eq!(resolve_binary_path(None, Some(&desktop), fallback.clone()), fallback);
        std::fs::write(&sibling, b"test").unwrap();
        assert_eq!(resolve_binary_path(None, Some(&desktop), fallback.clone()), sibling);
        let explicit = directory.join("custom.exe");
        assert_eq!(resolve_binary_path(Some(explicit.clone()), Some(&desktop), fallback), explicit);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn dispatches_permission_denial_with_valid_tab_only() {
        let (tx, rx) = mpsc::channel();
        dispatch_event(&json!({"event":"permission_denied","tab":"nova-tab-1"}), &tx).unwrap();
        assert!(matches!(rx.try_recv(), Ok(Command::ServoPermissionDenied(tab)) if tab == "nova-tab-1"));
        dispatch_event(&json!({"event":"permission_denied","tab":""}), &tx).unwrap();
        dispatch_event(&json!({"event":"permission_denied","tab":"x".repeat(129)}), &tx).unwrap();
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
    }

    #[test]
    fn decodes_tagged_native_renderer_events() {
        let (tx, rx) = mpsc::channel();
        assert!(dispatch_event(&json!({"event":"ready"}), &tx).unwrap());
        dispatch_event(&json!({
            "event":"location","tab":"nova-tab-1","url":"https://example.org/"
        }),&tx).unwrap();
        assert!(matches!(rx.try_recv(),Ok(Command::ServoLocation(tab,url))
            if tab == "nova-tab-1" && url == "https://example.org/"));
    }
}
