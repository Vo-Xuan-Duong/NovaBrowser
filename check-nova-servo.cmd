@echo off
setlocal EnableExtensions
cd /d "%~dp0"

rem Local checks only. This script never starts GitHub Actions or modifies code.
where cargo >nul 2>&1
if errorlevel 1 (
  echo ERROR: Rust Cargo is not installed or not on PATH.
  exit /b 1
)
where node >nul 2>&1
if errorlevel 1 (
  echo ERROR: Node.js is needed for the browser chrome contract tests.
  exit /b 1
)

echo Checking resolved Servo desktop dependency graph...
set "NOVA_TREE=%TEMP%\nova-servo-tree-%RANDOM%-%RANDOM%.txt"
cargo tree -p nova-desktop --no-default-features --features servo-embed -e normal,build > "%NOVA_TREE%"
if errorlevel 1 (
  del "%NOVA_TREE%" 2>nul
  exit /b 1
)
findstr /R /C:"obscura-browser v" /C:"obscura-render v" /C:"deno_core v" /C:"v8 v" "%NOVA_TREE%"
if not errorlevel 1 (
  echo ERROR: Legacy rendering dependency found in Servo desktop build.
  del "%NOVA_TREE%" 2>nul
  exit /b 1
)
del "%NOVA_TREE%" 2>nul

echo [1/7] Checking Servo/Obscura dependency isolation and IPC...
node "engines\servo-native\tests\isolation.cjs"
if errorlevel 1 exit /b 1

echo [2/7] Checking NovaBrowser HTML/JavaScript surface behavior...
node "crates\nova-desktop\ui\tests\servo-native-surface.cjs"
if errorlevel 1 exit /b 1

echo [3/7] Checking tab sleep, wake and native keyboard shortcuts...
node "crates\nova-desktop\ui\tests\tab-sleep.cjs"
if errorlevel 1 exit /b 1

echo [4/7] Typechecking the original NovaBrowser with Servo IPC enabled...
cargo check -p nova-desktop --no-default-features --features servo-embed
if errorlevel 1 exit /b 1

echo [5/7] Typechecking the independent native Servo renderer...
cargo check --manifest-path "engines\servo-native\Cargo.toml"
if errorlevel 1 exit /b 1

echo [6/7] Running standalone Servo renderer protocol unit tests...
cargo test --manifest-path "engines\servo-native\Cargo.toml" --bin nova-servo-native
if errorlevel 1 exit /b 1

echo [7/7] Running browser shell Rust unit tests...
cargo test -p nova-desktop --no-default-features --features servo-embed --bin nova-desktop
if errorlevel 1 exit /b 1

echo All local checks passed. Runtime GPU and website validation still require manual testing.
exit /b 0
