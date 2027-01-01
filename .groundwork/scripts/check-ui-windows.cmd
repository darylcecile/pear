@echo off
setlocal
set "WGPU_BACKEND=dx12"
set "CARGO_TARGET_DIR=%CD%\target\windows-ui"
set "out=%CARGO_TARGET_DIR%\release"
cargo build --locked --release -p pear-ui-host || exit /b 1
set "PEAR_UI_C_LIB=%out%\pear_ui_host.dll.lib"
cargo test --locked --release -p pear-ui-host --lib c_contract || exit /b 1
cl /nologo /EHsc /std:c++17 /Iruntime\ui runtime\ui\tests\dx12.cpp "%PEAR_UI_C_LIB%" /Fo"%out%\dx12.obj" /Fe"%out%\dx12.exe" || exit /b 1
pushd "%out%" || exit /b 1
dx12.exe
set "result=%ERRORLEVEL%"
popd
if not "%result%"=="0" exit /b %result%
cargo test --locked --release -p pear-ui-host --features native-check --test native -- "%out%\native-ui.png" || exit /b 1
