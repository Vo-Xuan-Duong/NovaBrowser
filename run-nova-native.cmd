@echo off
setlocal EnableExtensions
cd /d "%~dp0"
rem Experimental Win32 chrome; preserve the existing Tauri launcher.
cargo build --manifest-path "engines\servo-native\Cargo.toml" --release
if errorlevel 1 exit /b %errorlevel%
cargo run -p nova-native-shell --release --locked --features servo-embed %*
exit /b %errorlevel%
