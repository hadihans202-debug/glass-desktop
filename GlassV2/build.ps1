param([Parameter(Mandatory)][string]$Out)

$ErrorActionPreference = 'Stop'
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
Push-Location -LiteralPath $PSScriptRoot
try {
    cargo build --release --locked --target-dir target
    if ($LASTEXITCODE -ne 0) { throw 'Glass V2 release build failed.' }

    [IO.Directory]::CreateDirectory($destination) | Out-Null
    $exe = Get-Item -LiteralPath 'target/release/GlassV2.exe'
    if ($exe.FullName -ne (Join-Path $destination $exe.Name)) {
        Copy-Item -LiteralPath $exe.FullName -Destination $destination
    }

    # FRIDAY lives in GlassV2/private (git-ignored, her own workspace and target). Only when present:
    # GlassV2Friday.exe beside GlassV2.exe (the bar starts her through her pipe) and her settings
    # pages as GlassV2Extra.rows (read by the Settings window).
    $friday = 'private/friday'
    if (Test-Path -LiteralPath (Join-Path $friday 'Cargo.toml')) {
        cargo build --release --locked --manifest-path (Join-Path $friday 'Cargo.toml')
        if ($LASTEXITCODE -ne 0) { throw 'FRIDAY release build failed.' }
        Copy-Item -LiteralPath (Join-Path $friday 'target/release/GlassV2Friday.exe') -Destination $destination -Force
        $rows = Join-Path $friday 'settings.rows'
        if (Test-Path -LiteralPath $rows) {
            Copy-Item -LiteralPath $rows -Destination (Join-Path $destination 'GlassV2Extra.rows') -Force
        }
    }
} finally {
    Pop-Location
}
