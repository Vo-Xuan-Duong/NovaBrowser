// Dependency-free guard against reintroducing the ICU version conflict.
// Run from the repository root: node engines/servo-native/tests/isolation.cjs
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const root = path.resolve(__dirname, "../../..");
const load = name => fs.readFileSync(path.join(root, name), "utf8");

const desktop = load("crates/nova-desktop/Cargo.toml");
const workspace = load("Cargo.toml");
const engine = load("engines/servo-native/Cargo.toml");
const adapter = load("crates/nova-desktop/src/servo_embed.rs");
const renderer = load("engines/servo-native/src/main.rs");
const entry = load("crates/nova-desktop/src/main.rs");
const runtime = load("crates/nova-desktop/src/browser_runtime.rs");
const shell = load("crates/nova-desktop/src/shell_host.rs");
const browser = [entry, runtime, shell].join("\n");
const storage = load("crates/nova-desktop/src/storage.rs");
const launcher = load("run-nova-servo.cmd");

assert.match(desktop, /^servo-embed\s*=\s*\[\s*\]\s*$/m,
  "servo-embed must not activate Servo crates in the V8 workspace");
assert.doesNotMatch(desktop, /^\s*(servo|servo-embedder-traits|mozjs|webrender_api)\s*=/m);
assert.doesNotMatch(desktop, /^\s*dep:servo/m);
assert.match(workspace, /"engines\/servo-native"/,
  "Servo must be excluded from the legacy Cargo workspace");
assert.match(engine, /^\[workspace\]\s*$/m,
  "Servo must own its own Cargo workspace and lockfile");
assert.match(engine, /^servo\s*=\s*"=0\.8\.0"\s*$/m);
assert.match(renderer, /^use embedder_traits::EventLoopWaker;$/m,
  "servo-embedder-traits exports the Rust crate as embedder_traits");
assert.doesNotMatch(renderer, /use servo_embedder_traits::/,
  "Do not import using the Cargo package's hyphenated name");

assert.doesNotMatch(engine, /^\s*(obscura-browser|deno_core|v8)\s*=/m);
assert.match(adapter, /strip_prefix\(b"NOVA\\t"\)/);
assert.match(renderer, /writeln!\(stdout,\s*"NOVA\\t\{event\}"\)/);
assert.match(adapter, /NOVA_SERVO_SIDECAR_BIN/);
assert.match(adapter, /stdin\(Stdio::piped\(\)\)/);
assert.match(adapter, /stdout\(Stdio::piped\(\)\)/);

for (const [op, variant] of [
  ["navigate", "Navigate"], ["select", "Select"],
  ["close", "Close"], ["back", "Back"],
  ["forward", "Forward"], ["reload", "Reload"],
  ["layout", "Layout"], ["resource_blocking", "ResourceBlocking"], ["site_data", "SiteData"], ["console", "Console"], ["shutdown", "Shutdown"],
]) {
  assert.ok(adapter.includes('"op":"' + op + '"'),
    "Browser must serialize " + op);
  assert.ok(renderer.includes("    " + variant + (variant === "Shutdown" ? "," : " {")),
    "Sidecar must accept " + variant);
}
for (const event of ["ready", "fatal", "location", "title", "history",
  "error", "focus_address", "new_tab", "reopen_tab", "close_tab",
  "back", "forward", "reload"]) {
  assert.ok(adapter.includes('"' + event + '"'),
    "Browser must accept " + event);
  assert.ok(renderer.includes('"' + event + '"'),
    "Renderer must emit " + event);
}
// Servo 0.8.0 has explicit one-step traversal, and WheelEvent takes exactly
// (WheelDelta, WebViewPoint); guard against API drift from newer examples.
assert.match(renderer, /page\.go_back\(1\);/,
  "Servo 0.8 back navigation requires a traversal amount");
assert.match(renderer, /page\.go_forward\(1\);/,
  "Servo 0.8 forward navigation requires a traversal amount");
assert.match(renderer, /WheelDelta \{ x, y, z: 0\.0, mode \},\s*state\.cursor\.into\(\),\s*\)\)/,
  "Servo 0.8 WheelEvent::new accepts delta and point only");
assert.doesNotMatch(renderer, /\bModifiers::default\(\)/,
  "Servo 0.8 WheelEvent no longer accepts a third modifiers argument");
assert.match(renderer, /PhysicalKey::Code\(code\)/,
  "Native browser keyboard shortcuts should use layout-independent physical keys");
assert.match(renderer, /KeyCode::KeyL/,
  "Ctrl+L must work even when Ctrl changes logical text input");
assert.match(renderer, /request\.url\.as_str\(\) == "about:blank"/,
  "Only about:blank should be permitted among internal navigation schemes");
assert.match(renderer, /if let Some\(page\) = self\.active_page\(\) \{ page\.resize\(size\); \}/,
  "Shared Servo rendering context should be resized once per layout");


assert.match(browser, /page: Option<Page>/,
  "Servo tabs must not allocate unused Obscura V8 pages");
assert.match(browser, /let context: Option<Arc<BrowserContext>> = None;/,
  "Servo builds must not initialize legacy context");
assert.match(desktop, /legacy-engine = \["dep:obscura-browser", "dep:obscura-render"\]/);
assert.match(desktop, /^obscura-browser.*optional = true/m);
assert.match(desktop, /^obscura-render.*optional = true/m);
assert.match(browser, /servo_last_recorded_url/,
  "Track actual Servo visits even when the requested and final URL match");
assert.match(browser, /servo_home_back/,
  "Preserve the live website when navigating to internal Home");
assert.match(browser, /ServoExited\(String\)/,
  "A child-process crash must reach the trusted NovaBrowser status UI");
assert.match(adapter, /alive\.store\(false, Ordering::Release\)/,
  "Renderer EOF must invalidate the IPC bridge");
assert.match(browser, /fn browser_get_engine_info\(/,
  "About must report the actual active engine");
assert.match(storage, /pub fn update_visit_title\(/,
  "History titles must be updated without recording a duplicate page visit");

assert.match(launcher, /engines\\servo-native\\Cargo\.toml/);
assert.match(launcher, /cargo run -p nova-desktop --release --no-default-features --features servo-embed/);
// A denied permission is reported to the trusted toolbar, not website content.
const html = load("crates/nova-desktop/ui/index.html");
const ui = load("crates/nova-desktop/ui/app.js");
const css = load("crates/nova-desktop/ui/app.css");
const locale = load("crates/nova-desktop/ui/i18n.js");
assert.match(renderer, /fn request_permission\(/);
assert.match(renderer, /request\.deny\(\);/);
assert.match(renderer, /"event":"permission_denied"/);
assert.match(adapter, /"permission_denied" if !tab\.is_empty\(\) && tab\.len\(\) <= 128/);
assert.match(browser, /app\.emit\("browser-permission-denied", tab_id\)/);
assert.match(html, /id="permission-blocked"/);
assert.match(ui, /listen\("browser-permission-denied"/);
assert.match(ui, /payload !== activeTabId/);
assert.match(ui, /permissionBlocked\.textContent = i18n\.t\("Permission blocked"\)/);
assert.match(css, /\.permission-blocked\[hidden\]/);
assert.match(locale, /"Permission blocked": "Quyền bị chặn"/);
assert.doesNotThrow(() => new Function(ui));
assert.doesNotThrow(() => new Function(locale));
const settingsUi = load("crates/nova-desktop/ui/settings.js");
assert.match(renderer, /fn load_web_resource\(/);
assert.match(renderer, /load\.intercept\(response\)\.cancel\(\)/);
assert.match(renderer, /!self\.enabled \|\| main_frame/);
assert.match(renderer, /prefix\.ends_with\('\.'\)/);
assert.match(renderer, /resource_blocking: self\.resource_blocking\.clone\(\)/);
assert.match(browser, /Control::ResourceBlocking/);
assert.match(storage, /block_trackers: false/);
assert.match(html, /id="block-trackers-setting"/);
assert.match(html, /id="blocked-domains-setting"/);
assert.match(settingsUi, /blockTrackers: blockTrackers\.checked/);
assert.match(settingsUi, /blockedDomains: blockedDomains\.value\.trim\(\)/);
assert.match(locale, /"Resource blocking": "Chặn tài nguyên"/);
assert.doesNotThrow(() => new Function(settingsUi));
// Site data responses expose site names and storage categories, not cookie contents.
assert.match(renderer, /self\.engine\.site_data_manager\(\)/);
assert.match(renderer, /manager\.site_data\(types\)/);
assert.match(renderer, /manager\.clear_site_data\(&\[site\.as_str\(\)\], types\)/);
assert.match(renderer, /manager\.clear_cookies\(None\)/);
assert.match(renderer, /manager\.clear_session_cookies\(None\)/);
assert.match(renderer, /self\.engine\.network_manager\(\)\.clear_cache\(\)/);
assert.match(renderer, /sites\.iter\(\)\.skip\(offset\)\.take\(100\)/);
assert.match(adapter, /"site_data_result"/);
assert.match(browser, /fn browser_site_data\(/);
assert.match(browser, /app\.emit\("browser-site-data-result", result\)/);
assert.match(html, /id="site-data-list"/);
assert.match(html, /id="site-data-clear-cache"/);
assert.match(settingsUi, /payload\?\.request_id !== requestId \|\| payload\.action !== action/);
assert.match(settingsUi, /window\.confirm\(confirmations\[action\]\)/);
assert.match(settingsUi, /title\.textContent = entry\.name/);
assert.match(settingsUi, /if \(unsubscribe\) unsubscribe\(\)/);
assert.match(locale, /"Website data": "Dữ liệu website"/);
assert.doesNotMatch(renderer, /cookies_for_url\(/,
  "Do not export cookie values to browser chrome");
// Private windows use a separate browser and renderer process, never the normal profile.
assert.match(storage, /pub fn private\(\) -> Self/);
assert.match(storage, /pub fn private\(\) -> Self \{[\s\S]*?Self \{ path: None,[^\n]*restores_session: false, _profile_lock: None \}/);
assert.match(storage, /fn save\(&self, data: &BrowserData\)[\s\S]*?let Some\(path\) = self\.path\.as_ref\(\) else \{ return Ok\(\(\)\) \}/);
assert.match(storage, /fn record_visit\([^\n]*\n\s*if self\.is_private\(\) \{ return Ok\(\(\)\); \}/);
assert.match(storage, /fn save_session\([^\n]*\n\s*if !self\.restores_session \{ return Ok\(\(\)\); \}/);
assert.match(browser, /if private_mode \{\s*BrowserDataStore::private\(\)/);
assert.match(browser, /std::process::Command::new\(executable\)\.arg\("--private"\)\.spawn\(\)/);
assert.match(adapter, /start\(self\.parent, browser, self\.private_mode\)/);
assert.match(adapter, /if private_mode \{ launch\.arg\("--private"\); \}/);
assert.match(adapter, /Servo renderer did not confirm private mode/);
assert.match(renderer, /temporary_storage: true,\s*config_dir: None/);
assert.match(renderer, /"private_mode":self\.private_mode/);
assert.match(html, /id="private-window-label"/);
assert.match(ui, /invoke\("browser_is_private"\)/);
assert.match(ui, /call\("browser_open_private"\)/);
assert.match(settingsUi, /saveHistory\.disabled = privateMode/);
assert.match(locale, /"Private window": "Cửa sổ ẩn danh"/);
// Developer capture must remain opt-in, bounded, and isolated by tab.
const iconRegistry = load("crates/nova-desktop/ui/icons.js");
assert.match(renderer, /const CONSOLE_LIMIT: usize = 60;/);
assert.match(renderer, /const CONSOLE_MESSAGE_BYTES: usize = 256;/);
assert.match(renderer, /!self\.enabled \|\| self\.tab\.as_deref\(\) != Some\(tab\)/);
assert.match(renderer, /self\.entries\.pop_front\(\)/);
assert.match(renderer, /fn show_console_message\(/);
assert.match(renderer, /self\.console\.borrow_mut\(\)\.reset\(\)/);
assert.match(adapter, /"console_result"/);
assert.match(browser, /fn browser_console\(/);
assert.match(browser, /app\.emit\("browser-console-result", result\)/);
assert.match(html, /data-settings-panel="developer"/);
assert.match(settingsUi, /payload\.tab !== tab\.id/);
assert.match(settingsUi, /generation !== consoleGeneration/);
assert.match(settingsUi, /message\.textContent = entry\.message/);
assert.match(settingsUi, /result\.entries\.slice\(-60\)/);
assert.match(settingsUi, /consoleOutput\.replaceChildren\(\)/);
assert.match(locale, /"Developer tools": "Công cụ nhà phát triển"/);
assert.match(iconRegistry, /"terminal":/);
// Portable releases must locate the renderer next to the desktop executable.
const pack = load("tools/package-servo-windows.ps1");
const verifyPack = load("tools/verify-servo-package.ps1");
const check = load("check-nova-servo.cmd");
assert.match(adapter, /env::current_exe\(\)/);
assert.match(adapter, /directory\.join\("nova-servo-native.exe"\)/);
assert.match(adapter, /if sibling\.is_file\(\) \{ return sibling; \}/);
assert.match(adapter, /creation_flags\(0x08000000\)/);
assert.match(pack, /x86_64-pc-windows-msvc/);
assert.match(pack, /--message-format=json-render-diagnostics/);
assert.match(pack, /'--no-default-features', '--features', 'servo-embed'/);
assert.match(pack, /--locked/);
assert.match(pack, /Get-FileHash/);
assert.match(pack, /manifest\.json/);
assert.match(pack, /Move-Item -LiteralPath \$stage -Destination \$destination/);
assert.match(verifyPack, /'nova-desktop.exe', 'nova-servo-native.exe'/);
assert.match(verifyPack, /Integrity check failed/);
assert.match(check, /cargo test -p nova-desktop --no-default-features --features servo-embed/);
// The compatibility shell and future native shell share the actual runtime.
assert.match(entry, /mod browser_runtime;/);
assert.match(entry, /impl ShellHost for TauriShell/);
assert.match(entry, /servo_embed::start\(window\.hwnd\(\)\?\.0 as isize, commands\.clone\(\), browser_data\.is_private\(\)\)/);
assert.match(entry, /shell_host::SurfaceLayout::from_css_boundary\(/);
assert.match(runtime, /app: impl ShellHost/);
assert.match(runtime, /bridge\.restart\(app\.commands\(\)\.clone\(\)\)/);
assert.match(runtime, /app\.renderer\(\)/);
assert.doesNotMatch(runtime, /\b(?:AppHandle|tauri::|get_webview|try_state)\b/);
assert.doesNotMatch(adapter, /\b(?:AppHandle|tauri::|get_webview)\b/);
assert.match(shell, /pub\(crate\) trait ShellHost/);
assert.match(shell, /visible && width > 0 && top < height/);
assert.match(runtime, /impl ShellHost for MockShell/);
// Stability: command writes must not block UI, and both sides must bound frames.
const framing = load("crates/nova-desktop/src/ipc_line.rs");
assert.match(adapter, /const COMMAND_QUEUE_CAPACITY: usize = 64;/);
assert.match(adapter, /sync_channel::<Vec<u8>>\(COMMAND_QUEUE_CAPACITY\)/);
assert.match(adapter, /process\.commands\.try_send\(bytes\)/);
assert.match(adapter, /name\("nova-servo-writer"\.into\(\)\)/);
assert.match(adapter, /writer_alive\.swap\(false, Ordering::AcqRel\)/);
assert.match(adapter, /previous\.terminate\(\);\s*let replacement = start/);
assert.match(adapter, /read_frame\(&mut reader, MAX_PAYLOAD \+ 5\)/);
assert.match(renderer, /read_frame\(&mut reader, MAX_PAYLOAD\)/);
assert.doesNotMatch(adapter, /\.lines\(\)/);
assert.doesNotMatch(renderer, /\.lines\(\)/);
assert.match(framing, /pub const MAX_PAYLOAD: usize = 65_536;/);
assert.match(framing, /reader\.fill_buf\(\)/);
assert.match(framing, /limit\.saturating_sub\(data.len\(\)\)/);
assert.match(framing, /Frame::Truncated/);
assert.match(storage, /lock\.try_lock\(\)/);
assert.match(storage, /Cannot read profile JSON; original file preserved/);
assert.match(entry, /BrowserDataStore::load_exclusive\(data_path\)/);
assert.match(storage, /write_profile_atomically\(path, &bytes\)/);
assert.match(storage, /data\.bookmarks = previous/);
assert.match(storage, /data\.visits = previous/);
assert.match(storage, /data\.session = previous/);
assert.match(ui, /if \(lastNativeLayout === state\) lastNativeLayout = ""/);
console.log("NovaBrowser Servo/Obscura Cargo isolation and IPC contract checks passed");
