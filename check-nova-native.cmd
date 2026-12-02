@echo off
setlocal EnableExtensions
cd /d "%~dp0"
where cargo >nul 2>&1
if errorlevel 1 exit /b 1
where node >nul 2>&1
if errorlevel 1 exit /b 1
echo Checking native shell source contracts...
node "crates\nova-native-shell\tests\native-shell.cjs"
if errorlevel 1 exit /b 1
echo Checking native shell dependency graph...
set "NOVA_TREE=%TEMP%\nova-native-tree-%RANDOM%-%RANDOM%.txt"
cargo tree -p nova-native-shell --locked -e normal,build > "%NOVA_TREE%"
if errorlevel 1 (
  del "%NOVA_TREE%" 2>nul
  exit /b 1
)
findstr /I /R /C:"tauri" /C:"webview2" /C:"wry v" /C:"obscura-" /C:"deno_core" /C:"v8 v" "%NOVA_TREE%"
if not errorlevel 1 (
  del "%NOVA_TREE%" 2>nul
  echo ERROR: Native shell dependency isolation failed.
  exit /b 1
)
del "%NOVA_TREE%" 2>nul
cargo check -p nova-native-shell --locked
if errorlevel 1 exit /b 1
cargo test -p nova-native-shell --locked
if errorlevel 1 exit /b 1
echo Native shell checks passed. Test the actual native window and Servo renderer separately.
exit /b 0
