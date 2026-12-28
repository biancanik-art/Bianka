$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --locked --all-targets
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host 'Build and tests complete: target\release\bianka.exe'
