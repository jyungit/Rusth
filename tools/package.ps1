# Requires PowerShell 7, an x64 MSVC Rust host, Python 3.10+ and NSIS 3.
[CmdletBinding()]
param([string]$MakeNSIS, [string]$Tag)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Could not read workspace metadata' }
$version = ($metadata.packages | Where-Object name -eq 'rusth').version
if ($version -notmatch '^\d+\.\d+\.\d+$' -or ($Tag -and $Tag -cne "v$version")) {
    throw "Expected release tag v$version, got '$Tag'"
}
if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc') { throw 'Use x86_64-pc-windows-msvc' }
if (!$MakeNSIS) {
    $cmd = Get-Command makensis.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $MakeNSIS = if ($cmd) { $cmd.Source } else {
        @("${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe") |
            Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
}
if (!$MakeNSIS) { throw 'Supply -MakeNSIS with the path to makensis.exe' }
$MakeNSIS = (Resolve-Path -LiteralPath $MakeNSIS).Path
$env:CARGO_TARGET_DIR = Join-Path $PWD 'target'
# Remove local build paths from diagnostics embedded in the executable.
$flags = @("--remap-path-prefix=$HOME=/build/home", "--remap-path-prefix=$PWD=/build/rusth")
if ($env:CARGO_HOME) { $flags += "--remap-path-prefix=$env:CARGO_HOME=/build/cargo" }
if ($env:RUSTUP_HOME) { $flags += "--remap-path-prefix=$env:RUSTUP_HOME=/build/rustup" }
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
cargo fetch --locked --target x86_64-pc-windows-msvc
if ($LASTEXITCODE) { throw 'Failed to fetch locked dependencies' }
cargo build --release --frozen --bins
if ($LASTEXITCODE) { throw 'Release build failed' }
$exe = Get-Item -LiteralPath 'target/release/rusth.exe'
if ($exe.VersionInfo.ProductVersion -ne $version) { throw 'Executable version mismatch' }
python -X utf8 tools/notices.py
if ($LASTEXITCODE) { throw 'Failed to generate third-party notices' }

$outDir = (New-Item -ItemType Directory -Path "dist/v$version" -Force).FullName
$base = "Rusth-$version-windows-x64"
$zip = Join-Path $outDir "$base.zip"
$setup = Join-Path $outDir "$base-Setup.exe"
$files = @('target/release/rusth.exe', 'target/release/rusth-mcp.exe', 'docs/usage.md', 'LICENSE', 'target/THIRD-PARTY-NOTICES.txt')
$installList = Join-Path $PWD 'target/install-files.nsh'
$uninstallList = Join-Path $PWD 'target/uninstall-files.nsh'
$files | ForEach-Object { '  File "..\' + $_.Replace('/', '\') + '"' } | Set-Content -LiteralPath $installList -Encoding utf8BOM
$files | ForEach-Object { '  Delete "$INSTDIR\' + (Split-Path -Leaf $_) + '"' } | Set-Content -LiteralPath $uninstallList -Encoding utf8BOM
Compress-Archive -LiteralPath $files -DestinationPath $zip -Force
& $MakeNSIS /V2 /INPUTCHARSET UTF8 "/DVERSION=$version" "/DOUTPUT_FILE=$setup" "/DINSTALL_LIST=$installList" "/DUNINSTALL_LIST=$uninstallList" tools/installer.nsi
if ($LASTEXITCODE) { throw 'NSIS build failed' }
if ((Get-Item -LiteralPath $setup).VersionInfo.ProductVersion -ne $version) { throw 'Installer version mismatch' }
Get-FileHash -Algorithm SHA256 -LiteralPath $zip,$setup | ForEach-Object {
    "$($_.Hash.ToLowerInvariant())  $(Split-Path -Leaf $_.Path)"
} | Set-Content -LiteralPath (Join-Path $outDir 'SHA256SUMS.txt') -Encoding utf8
python -X utf8 tools/verify-package.py $outDir
if ($LASTEXITCODE) { throw 'Package verification failed' }
