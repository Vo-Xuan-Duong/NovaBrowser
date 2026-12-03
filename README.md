# NovaBrowser

**NovaBrowser is your personal Rust desktop browser.** Its existing browser
chrome, tabs, omnibox, Home, Settings, bookmarks, history, sessions, and
English/Vietnamese UI remain the product. Third-party engines are components,
not replacement browser applications.

> Engineering preview only. The default website renderer is still Obscura's
> CPU screenshot path. An **optional native Servo integration** now exists
> inside the same NovaBrowser window, but is **not yet Windows build-verified**.

## Default NovaBrowser (existing browser UI)

On Windows, install Rust, Visual Studio C++ Build Tools, Windows SDK, and the
native requirements of the current V8-based engine. From repository root:

```cmd
git pull origin main
run-nova.cmd
```

Equivalent commands:

```cmd
cargo nova
cargo run -p nova-desktop --release
```

This launches the full NovaBrowser interface from
`crates/nova-desktop/ui/`, including its existing features and user profile.

Use the three-dot menu to open Settings, History, Bookmarks, Downloads, and
browser windows. Settings opens in its own tab. On Home, choose a search
provider next to the search box or add shortcuts to sites you use. New profiles
use DuckDuckGo HTML. Existing profiles keep their selected provider.

`Ctrl+F` finds text in the active page. `Ctrl++`, `Ctrl+-`, and `Ctrl+0`
change or reset its zoom. Use `Ctrl+J` to save a public HTTP(S) file by URL
to the system Downloads folder. The download list lasts for the window
session. `Ctrl+N` opens a separate window in the default build. It shares the
normal profile, while the main window's tabs are the session restored on startup.

## Optional: Servo rendering inside NovaBrowser

Servo's SpiderMonkey and the legacy Obscura V8 dependencies require
**incompatible ICU native libraries**. Cargo resolves optional dependencies
for the whole root workspace lockfile, so adding Servo directly to
`nova-desktop` caused the `icu_calendar` version-selection error.

The fix uses **one NovaBrowser application** and one internal render helper:

- `crates/nova-desktop/` is still the **actual browser** with the existing
  toolbar, tabs, Home, Settings, bookmarks, session data and localization.
- `engines/servo-native/` builds a small **render-only process** with
  Servo 0.8, SpiderMonkey and its **own Cargo workspace and lockfile**.
- `crates/nova-desktop/src/servo_embed.rs` sends navigation, tab lifecycle
  and layout commands over private standard-input JSON lines. Native Servo
  page events come back through a private standard-output protocol.
- The renderer attaches its native child HWND below NovaBrowser's existing
  browser chrome. It does not provide another browser UI or an HTTP server.

**Recommended Windows local command:**

```cmd
git pull origin main
run-nova-servo.cmd
```

This first builds the isolated Servo helper, then runs NovaBrowser with
`servo-embed` enabled.

**Background tab memory control:** right-click an inactive website tab and
choose **Sleep tab**. The tab keeps its URL/title and session entry, while
the native Servo WebView is dropped. Selecting the tab again reloads the
website (unsaved forms, scroll position and the old WebView's navigation
history are not retained). Ctrl+Tab / Ctrl+Shift+Tab / Ctrl+1…8 also work
when keyboard focus is inside a native Servo website.

If preferred, run the two commands manually:

```cmd
cargo build --manifest-path engines/servo-native/Cargo.toml --release
cargo run -p nova-desktop --release --no-default-features --features servo-embed
```

**Local code checks** (Cargo + browser UI tests, no GitHub Actions):

```cmd
check-nova-servo.cmd
```

Then validate actual page rendering, window resize and input using
`run-nova-servo.cmd`. The check script covers separate Cargo graphs,
JavaScript/UI contracts and Servo renderer protocol unit tests; it does
not establish that native GPU composition works on your Windows machine.

The initial Servo build may require a modern Rust toolchain, C++ build tools,
Windows SDK and additional Servo system libraries. For custom target paths,
set `NOVA_SERVO_SIDECAR_BIN` to the built helper executable.

**Status:** dependency isolation has been implemented and the Node contract
test passes, but **neither Rust workspace nor the cross-process native child
window has been compiled/validated here on Windows**. Servo GPU compositing,
IME, multi-tab interactions, security and RAM still need testing. The
feature-gated build now skips constructing Obscura/V8 page isolates per tab
and reserves a smaller control-thread stack. The Servo feature disables the legacy engine dependencies; the local check
script guards the resolved normal/build graph. No measured RAM advantage is claimed. Do not use the prototype for
sensitive accounts.

See [Windows-native integration checklist](docs/SERVO_NATIVE_EMBED.md)
and [engine decision](docs/ENGINE_DECISION.md).

## Reuse without creating another browser

The `crates/obscura-*/` source remains for selected engine utilities and
the current default page pipeline while native integration is verified.
The standalone `tools/servo-embed-harness/` is a test harness only, **not**
a NovaBrowser release. The goal is a single browser with a single active page
renderer, preserving existing UI, bookmarks, settings and profile data.

No GitHub Actions; build and test on your own Windows machine.

## RAM and licensing

A low process-tree memory footprint is a goal, not an established Servo
advantage. Compare the full application process tree on matching Windows
hardware, pages and workloads using the RAM sampler at
`tools/servo-embed-harness/measure-memory.ps1`.
Keep the original Obscura notices and review Servo MPL-2.0 requirements
before distributing binaries. See [third-party notices](THIRD_PARTY_NOTICES.md).


## Local portable Windows x64 build (experimental)

```cmd
powershell -NoProfile -File tools\package-servo-windows.ps1
```

The script runs local checks, builds both release executables with locked
Cargo dependencies, stages them together with available release-directory
DLLs and notices, and writes a SHA-256 manifest under `dist/`. Launch
`nova-desktop.exe` from the resulting folder; it locates its sibling
`nova-servo-native.exe` without the source repository. WebView2 and required
Visual C++ runtimes still need to be installed. This is a portable application
folder, not an installer or a portable user profile. Test on the destination
Windows PC before distribution. The packaging workflow is not yet run-verified.

To verify the files in a freshly packaged folder before launching it:

```cmd
powershell -NoProfile -File tools\verify-servo-package.ps1 -PackageDirectory "dist\NovaBrowser-servo-YYYYMMDD-HHMMSS"
```

The manifest checks accidental modification, not publisher authenticity.


## Experimental Win32 chrome (without Tauri in the native target)

```cmd
git pull origin main
check-nova-native.cmd
run-nova-native.cmd
```

The `nova-native-shell` target reuses the browser runtime, navigation, session
storage and Servo IPC modules from `nova-desktop`. It provides a Win32 window,
tab strip, address input, Back/Forward/Reload/Home, new/close/reopen tabs, native
keyboard shortcuts, Home search, Settings (General and Performance/privacy),
bookmark management and browsing history. The UI event projection
is not another browser state machine. The native target has no Tauri or
WebView2 dependency declaration; the check script rejects those dependencies
in the resolved build graph. The existing Tauri launcher remains available.

The native preview stores normal browsing metadata in
`%LOCALAPPDATA%\com.novabrowser.desktop\native-preview-browser-data.json`
to avoid overwriting the compatibility shell's profile. Use only one normal
native preview window at a time. For a temporary profile use
`run-nova-native.cmd -- --private`.

This is an experimental migration milestone, not a feature-complete native
release. Native Settings and library pages are implemented using shared controls.
Native chrome has English/Vietnamese labels and shared light/dark/system
color tokens. Complete custom control styling, site data and developer
console panels, and native packaging remain future work. Windows compilation,
Cargo.lock resolution, actual compositor/input behavior and memory use are
not yet validated. Do not use for sensitive browsing.

### Native preview internal pages

- Home: search through the configured provider or open GitHub/Wikipedia.
- Settings: General and Performance/privacy pages; save or discard changes.
  Homepage, default search provider, startup, new-tab behavior, history,
  memory saver, discard timeout, exclusions and resource blocking are persisted
  using the shared Rust store. Private profiles keep history/session disabled.
- Bookmarks: toggle the current website, filter, open, remove or clear bookmarks.
- History: search/filter the latest 100 visits, open a visit, or clear history.
- Internal pages hide the external Servo surface; Escape returns to browsing.
  Ctrl+D, Ctrl+H and Ctrl+Shift+B work with focus in the native chrome.

The controls use Windows system styling with localized EN/VI labels and
shared color tokens for the window background, labels and edit/list controls.
Settings > General allows selecting appearance and language. System language
uses the Windows user locale; system appearance uses Win32 system colors,
not the Windows app dark-mode preference. Some standard controls (buttons,
checkboxes, combo dropdowns, title bar) may retain Windows system styling.
Website colors and arbitrary engine messages are not translated or recolored.
The source contract tests do not validate actual HWND composition, keyboard
focus, dropdown positioning, profile writes or renderer behavior on Windows.


### Native control styling and tab actions

The native preview now uses shared owner-drawn Win32 push buttons for its
toolbar, tabs and internal-page actions. The renderer draws rounded borders,
distinct hover/pressed/active/disabled states and focus outlines from the
existing palette. The standard BUTTON HWND retains its text label and click
and keyboard behavior. The icon-only navigation controls use a curated subset
of Lucide paths adapted to GDI polylines from the existing local SVG registry
(see `crates/nova-desktop/ui/LUCIDE_LICENSE`). No new rendering framework,
icon font or network asset loader is introduced.

Right-click a tab (or use the context-menu key / Shift+F10 with tab focus)
to open a new tab, reopen a closed tab, close the selected tab, or sleep/wake
a background tab. Actions use the existing runtime commands. Tab/Shift+Tab
traverses native chrome controls. The menu itself, edit fields, checkboxes,
combo boxes and title bar still use Windows native styling. The GDI icons
approximate curves rather than rasterizing the original SVG.

Local Windows acceptance checks:
- Verify toolbar clicks, Space activation and Tab/Shift+Tab traversal.
- Verify active, hover, pressed, focus and disabled states in both palettes.
- Change EN/VI language and DPI (100%, 150%, 200%); verify labels and icons.
- Use the tab context menu on active, background and sleeping tabs.
- Confirm Settings/Home still hide the Servo child surface and return focus.
- Watch GDI handle counts after repeated repaint and appearance changes.

Run `check-nova-native.cmd` and `run-nova-native.cmd` on Windows. Source
contract checks alone do not establish compilation or runtime correctness.
