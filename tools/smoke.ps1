# Run with pwsh -File tools/smoke.ps1. All writes go to an isolated target directory.
param([int]$Port = 0)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
if (!$Port) {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback,0)
    $listener.Start()
    $Port = $listener.LocalEndpoint.Port
    $listener.Stop()
}
$env:RUSTH_SMOKE_PORT = [string]$Port
$env:RUSTH_TEST_PORT = [string]$Port
$env:RUSTH_PROFILE = Join-Path $PWD ('target/smoke-' + [Guid]::NewGuid().ToString('N'))
$env:RUSTH_TEST_ROOT = Join-Path $env:RUSTH_PROFILE 'remote'
New-Item -Type Directory -Path $env:RUSTH_TEST_ROOT -Force | Out-Null
Write-Output $env:RUSTH_PROFILE
cargo build --example test_server --package rusth-core --locked --quiet
if ($LASTEXITCODE) { throw 'Could not build test server' }
cargo build --features smoke --locked --quiet
if ($LASTEXITCODE) { throw 'Could not build test client' }
$server = Start-Process -FilePath "$PWD\target\debug\examples\test_server.exe" -WindowStyle Hidden -PassThru
try {
    Start-Sleep -Milliseconds 450
    if ($server.HasExited) { throw 'Test server failed to start' }
    $client = Start-Process -FilePath "$PWD\target\debug\rusth.exe" -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $env:RUSTH_PROFILE 'run.log')
    # High-DPI PNG captures can take longer than the scripted UI steps themselves.
    if (!$client.WaitForExit(90000)) { $client.Kill(); throw 'Timed out' }
    $log = Get-Content -Encoding utf8 (Join-Path $env:RUSTH_PROFILE 'run.log')
    if ($client.ExitCode -ne 0 -or $log[-1] -ne 'step 57') { $log; throw 'Smoke test failed' }
    Write-Output 'Windows GPUI smoke test passed.'
} finally {
    if (!$server.HasExited) { Stop-Process -InputObject $server }
}
