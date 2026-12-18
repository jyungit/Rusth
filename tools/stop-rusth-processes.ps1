$ErrorActionPreference = 'SilentlyContinue'
$root = $env:RUSTH_INSTALL_DIR
if ([string]::IsNullOrWhiteSpace($root)) {
    exit 0
}
$root = [IO.Path]::GetFullPath($root)
Get-CimInstance Win32_Process |
    Where-Object {
        $_.ExecutablePath -and
        $_.Name -in @('rusth.exe', 'rusth-mcp.exe') -and
        [IO.Path]::GetFullPath((Split-Path -Parent $_.ExecutablePath)) -eq $root
    } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
