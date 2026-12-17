@echo off
rem One-shot release packaging wrapper. Run from any terminal (cmd, PowerShell, git-bash):
rem   tools\package.cmd                                  tag/version is read from Cargo.toml
rem   tools\package.cmd -Tag v0.3.1                      explicit tag check
rem   tools\package.cmd -MakeNSIS C:\path\makensis.exe   custom NSIS
rem Requires PowerShell 7, Python 3.10+, x64 MSVC Rust and NSIS 3. See docs/releasing.md.
setlocal
pwsh -NoProfile -ExecutionPolicy Bypass -File "%~dp0package.ps1" %*
set "RC=%ERRORLEVEL%"
if "%RC%" neq "0" (
    echo Packaging failed with exit code %RC%. 1>&2
    pause
) else (
    echo Done. Packages are in the dist folder shown above.
)
exit /b %RC%
