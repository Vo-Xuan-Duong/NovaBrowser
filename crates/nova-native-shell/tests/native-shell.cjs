// Dependency-free source contracts. Run from any working directory.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const root = path.resolve(__dirname, "../../..");
const read = name => fs.readFileSync(path.join(root, name), "utf8");
const manifest = read("crates/nova-native-shell/Cargo.toml");
const entry = read("crates/nova-native-shell/src/main.rs");
const ui = read("crates/nova-native-shell/src/win32.rs");
const model = read("crates/nova-native-shell/src/model.rs");
const workspace = read("Cargo.toml");
const lock = read("Cargo.lock");
const launcher = read("run-nova-native.cmd");
const checks = read("check-nova-native.cmd");
assert.match(workspace, /"crates\/nova-native-shell"/);
assert.match(lock, /name = "nova-native-shell"/);
assert.match(manifest, /windows-sys = \{ version = "=0.61.2"/);
assert.doesNotMatch(manifest, /^\s*(?:tauri|wry|webview2|obscura-browser|obscura-render)\s*=/mi);
for (const name of ["browser_runtime", "engine_api", "navigation", "servo_embed", "shell_host", "storage", "viewport"]) {
    assert.ok(entry.includes('nova-desktop/src/' + name + '.rs'));
}
assert.match(ui, /impl ShellHost for NativeHost/);
assert.match(ui, /crate::browser_runtime::engine_thread\(host, browser_data, receiver\)/);
assert.match(ui, /servo_embed::start\(window as isize, commands\.clone\(\), private_mode\)/);
assert.match(ui, /CreateWindowExW\(/);
assert.match(ui, /GetMessageW\(/);
assert.match(ui, /DispatchMessageW\(/);
assert.match(ui, /GetWindowTextW\(/);
assert.match(ui, /EM_LIMITTEXT, 4096/);
assert.match(ui, /Command::Navigate\(raw\)/);
for (const name of ["NewTab", "CloseTab", "ActivateTab", "Back", "Forward", "Reload", "ReopenTab", "FrontendReady", "Shutdown"]) {
    assert.ok(ui.includes("Command::" + name));
}
assert.match(ui, /SurfaceLayout::from_css_boundary\(/);
assert.match(ui, /Control::Layout \{/);
assert.match(ui, /GetDpiForWindow\(/);
assert.match(ui, /WM_DPICHANGED/);
assert.match(ui, /IsIconic\(self\.window\) == 0/);
assert.match(ui, /for _ in 0\.\.128/);
assert.match(ui, /native-preview-browser-data\.json/);
assert.match(ui, /BrowserDataStore::private\(\)/);
assert.match(model, /external_page_url\(&self\.address\)/);
assert.match(model, /!tab\.sleeping/);
assert.match(model, /"browser-tabs"/);
assert.match(model, /"browser-status"/);
assert.match(model, /"browser-history"/);
assert.match(launcher, /cargo run -p nova-native-shell/);
assert.match(checks, /cargo tree -p nova-native-shell --locked/);
assert.match(checks, /cargo test -p nova-native-shell --locked/);
console.log("Native Win32 shell contracts passed");
