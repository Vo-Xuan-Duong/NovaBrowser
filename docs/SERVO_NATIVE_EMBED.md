# NovaBrowser — native Servo renderer integration (Windows)

## Why the browser and rendering engine have independent Cargo graphs

NovaBrowser is **one** application. Its current native shell and browser UI
are still `crates/nova-desktop/`, including Home, Settings, tabs, session
restore, bookmarks and bilingual UI. Only the site rendering engine is
replaceable.

A direct Servo dependency in the main workspace triggered:

```text
V8/temporal_capi -> icu_calendar ^2.2.1
Servo/mozjs_sys/icu_capi 2.1.2 -> icu_calendar ~2.1.1
failed to select a version for icu_calendar
```

Cargo resolves a workspace lockfile with all members and optional features,
so `cargo update`, `--no-default-features` or a plain feature-gate does not
solve this native-library conflict. Keep the engine in its own workspace.

## Files and process boundary

| Path | Purpose |
| --- | --- |
| `crates/nova-desktop/` | The actual NovaBrowser executable, UI and local browser profile |
| `crates/nova-desktop/src/servo_embed.rs` | Rust IPC adapter; contains no Servo crate dependency |
| `engines/servo-native/Cargo.toml` | Independent Servo 0.8 / SpiderMonkey Cargo workspace |
| `engines/servo-native/src/main.rs` | Native Windows child HWND, GPU rendering, WebViews and input |
| `run-nova-servo.cmd` | Builds renderer first, then runs NovaBrowser with the feature |
| `check-nova-servo.cmd` | Runs local source/IPC tests and both Rust workspace checks |
| `engines/servo-native/tests/isolation.cjs` | Static lockfile separation and IPC regression test |

The helper accepts tagged JSON commands via its inherited **stdin**:
`navigate`, `select`, `close`, `back`, `forward`, `reload`,
`layout` and `shutdown`. It emits prefixed JSON lines via **stdout** for
`ready`, `fatal`, `location`, `title`, `history`, `error` and browser
keyboard shortcuts. External pages never receive a Tauri IPC capability.

The child HWND is parented to the NovaBrowser native window. Tauri/WebView2
still draws the browser's trusted chrome; Servo paints external pages below
it. The helper is not a second browser or separate GUI product, although it
is technically another operating-system process.

## Run locally on Windows x64

```cmd
git pull origin main
rustup update stable
check-nova-servo.cmd
run-nova-servo.cmd
```

Equivalent manual release commands:

```cmd
cargo build --manifest-path engines/servo-native/Cargo.toml --release
cargo run -p nova-desktop --release --no-default-features --features servo-embed
```

`cargo run -p nova-desktop --no-default-features --features servo-embed` by itself expects the
Servo helper to have already been built. If it cannot find the executable,
the app reports the expected path. If using a nonstandard Cargo target
directory, set `NOVA_SERVO_SIDECAR_BIN` accordingly.

Normal Obscura page-rendering build remains available using:

```cmd
run-nova.cmd
```

The sidecar may add Servo-specific native dependencies. Use a recent
Windows C++ toolchain and SDK. Any errors after the resolver stage may be
distinct API, native library or GPU integration issues; **none have been
validated by compiling this version on Windows in this session**.

## Native sleeping tabs (manual RAM control)

When running NovaBrowser with `run-nova-servo.cmd`:

1. Open at least two website tabs.
2. **Right-click an inactive website tab → Sleep tab**. The tab remains in the
   tab strip with its URL/title and a moon icon, but its Servo WebView handle
   is dropped, allowing Servo to close the document and free associated
   resources.
3. **Click the sleeping tab**, or choose **Wake tab** in its context menu.
   NovaBrowser creates a new WebView and reloads the saved URL on demand.
4. The active tab cannot be slept. The ordinary Obscura build does not expose
   this renderer-specific operation.

**Important:** sleeping is a *discard*, not a freeze. Unsaved form state,
in-page JavaScript state, scroll position, media playback and the discarded
WebView's own Back/Forward entries are not retained. Use this only for
background tabs whose page may be safely reloaded. Session metadata and
bookmarks remain untouched. This can reduce memory pressure, but measured
RAM savings depend on Servo's internal memory reclamation and Windows
process behavior.

The native Servo child also forwards **Ctrl+Tab**, **Ctrl+Shift+Tab** and
**Ctrl+1…8** to NovaBrowser's browser-owned tab manager. Switching to a
sleeping tab uses the same lazy restore path as opening a saved session.

Local regression guard:

```cmd
node crates/nova-desktop/ui/tests/tab-sleep.cjs
check-nova-servo.cmd
```

## Acceptance checklist

1. Compiler: Cargo resolves both workspaces independently without an ICU
   conflict; check and build the root and the Servo helper separately.
2. GUI: Nova Home and Settings remain the original NovaBrowser screens.
3. Website: a Servo site draws in the same NovaBrowser window below toolbar
   and tabs without a PNG/frame screenshot bridge.
4. Geometry: resize/maximize/Windows DPI scaling and bookmarks-bar toggling
   preserve the child window's bounds and prevent it covering toolbar.
5. Multiple tabs: switching, close/reopen, URL/title/history, Back/Forward,
   search and session persistence all behave correctly.
6. Native input: mouse, wheel, keyboard shortcuts, focus, Unicode and IME
   work across the child HWND and parent trusted chrome.
7. Security: remote origins cannot access Tauri commands; privileged
   schemes, popups, downloads and site permissions have safe handlers.
8. RAM: sample the **entire process tree**, including the helper, under the
   same browsing workloads as the default rendering engine.

Recent browser integration changes:
- Native Servo mode no longer constructs unused Obscura/V8 `Page`
  isolates or `BrowserContext` objects for every tab. It also avoids the
  legacy font setup and reserves a smaller control-thread stack.
- Browser history now records successful native page locations even when
  the target URL matches the address bar, then updates the real document
  title without creating duplicate visits.
- Leaving a website for `nova://home` retains its live Servo WebView.
  Back restores the page without reloading; hidden page redirects and
  title changes cannot replace the trusted internal Home route.
- The browser detects native renderer pipe closure and reports a stopped
  process. Settings > About displays the selected engine and its current
  process state. Native shortcuts use physical keys.
- The native renderer limits privileged top-level navigation to
  `about:blank`; other non-HTTP(S) targets are rejected.

Current limitations: cross-process Win32 parent-child composition has not
been verified; IME, GPU rendering and site compatibility remain unproven.
The legacy rendering dependencies are optional and disabled in the Servo
build. WebView2 remains the trusted chrome renderer. No production-readiness or
measured memory savings are claimed.

Never run GitHub Actions; compile and test locally.

## Technical references

- https://doc.rust-lang.org/cargo/reference/resolver.html
- https://doc.rust-lang.org/cargo/reference/workspaces.html
- https://doc.servo.org/servo/
- https://github.com/servo/servo/blob/main/components/servo/examples/winit_minimal.rs


## Private windows (experimental)

Use the shield button in the trusted toolbar or run `run-nova-servo.cmd -- --private`.
NovaBrowser starts a separate desktop process and a separate Servo sidecar. The private browser profile has no file path, does not load the regular profile, never records visits, and does not save sessions. The renderer is initialized with `Opts { temporary_storage: true, config_dir: None, ..Default::default() }`. Startup fails closed unless the sidecar acknowledges private mode. Recovery retains that mode.

Changes to settings and bookmarks are in-memory for the lifetime of this private window. Private windows are independent of one another. This is not anonymity from sites, network operators or the operating system. WebView2 still renders the trusted chrome; this does not claim a forensic guarantee against OS-level traces. Servo storage isolation and concurrent windows require local Windows integration tests before relying on private mode for sensitive browsing.

Manual regression checks:

- Open normal and private windows, visit a test origin, set a cookie and localStorage value, and verify they are not shared.
- Close and reopen the private window; verify cookie/storage values, history and restored tabs do not persist.
- Check that the regular browser-data.json does not change when using a private window alone.
- Crash the private renderer; verify recovery remains private and history is still disabled.
- Start with an old sidecar that does not acknowledge private mode; verify the private window fails to start rather than falling back to regular browsing.


## Portable release validation

Run `powershell -NoProfile -File tools\\package-servo-windows.ps1` from the repository root. The output directory must not exist; the script stages a fresh build and writes file hashes. To use a custom folder, pass `-OutputDirectory D:\\NovaBuild`. The default workflow runs both Rust test suites and the existing local contract checks. `-SkipChecks` explicitly bypasses the preflight checks, but never the release compilation.

Before distributing, copy the whole output folder to a different Windows PC with the required runtimes, launch `nova-desktop.exe` without Cargo or the source tree, confirm Servo loads, and open a private window. Verify DLL dependencies, GPU rendering, IME, website compatibility and memory use. This is not a signed installer or a guarantee that all runtime DLLs have been collected.


## Stability hardening: IPC and profile persistence

Both processes share the bounded newline reader in
`crates/nova-desktop/src/ipc_line.rs`. Command JSON is limited to 65,536
bytes and event JSON to 65,536 bytes plus the five-byte NOVA tag. Oversized
frames are drained without buffering their entire contents; truncated EOF
frames are rejected.

The desktop bridge uses a 64-command bounded queue and a dedicated pipe
writer. Submitting a command is nonblocking with respect to pipe writes.
A full queue returns an explicit error. Both shell adapters retry rejected
layout updates; a write failure signals renderer exit once and recovery
terminates the previous renderer before starting another. A successful
submission means queued, not acknowledged or executed. The event queue,
startup handshake (up to 30 seconds), and stalled-renderer watchdog still
require additional hardening.

Normal profiles use an OS-exclusive file lock held for the lifetime of
the store (Rust 1.89 or newer; Servo requires 1.94). A second process using
the same metadata path is refused, and unreadable or invalid JSON is not
silently reset. The lock file remains on disk after exit; the OS releases
the lock when the handle closes, including after process termination.
Existing atomic staging/sync/rename is retained. Failed bookmark, history,
session and settings saves restore their previous in-memory values.
Private profiles have no lock or persistent metadata. This lock protects
NovaBrowser metadata only, not every internal Servo storage directory.
No persistent history backup is added, so clearing history does not
introduce another retained copy.

New Rust tests cover oversized/truncated IPC frames, lock contention,
corrupt-profile preservation and failed-save rollback. Run on Windows:
`check-nova-native.cmd`, `check-nova-servo.cmd`, then
`run-nova-native.cmd`. These changes are source-reviewed, not verified by
a Windows compilation or runtime test. Verify simultaneous normal launches,
kill/restart behavior and queue saturation before relying on the preview.
