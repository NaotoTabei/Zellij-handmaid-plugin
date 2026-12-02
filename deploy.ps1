param(
    [switch]$Build,
    [string]$ZellijRoot = "$env:APPDATA\Zellij"
)

$ErrorActionPreference = "Stop"

$projectRoot = $PSScriptRoot
$wasmSource = Join-Path $projectRoot "target\wasm32-wasip1\release\vertical-tabs.wasm"
$layoutSource = Join-Path $projectRoot "vertical-tabs.kdl"

$pluginDir = Join-Path $ZellijRoot "data\plugins"
$layoutDir = Join-Path $ZellijRoot "config\layouts"
$wasmDest = Join-Path $pluginDir "vertical-tabs.wasm"
$layoutDest = Join-Path $layoutDir "vertical-tabs.kdl"

if ($Build) {
    Write-Host "[BUILD] Building release WASM (wasm32-wasip1)..."
    Push-Location $projectRoot
    try {
        cargo build --release --target wasm32-wasip1
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path -LiteralPath $wasmSource)) {
    throw "WASM artifact not found: $wasmSource`nRun 'cargo build --release --target wasm32-wasip1' or pass -Build."
}
if (-not (Test-Path -LiteralPath $layoutSource)) {
    throw "Layout file not found: $layoutSource"
}

New-Item -ItemType Directory -Path $pluginDir -Force | Out-Null
New-Item -ItemType Directory -Path $layoutDir -Force | Out-Null

Copy-Item -LiteralPath $wasmSource -Destination $wasmDest -Force
$resolvedPluginLoc = "file:" + ($wasmDest -replace '\\', '/')
$layoutText = Get-Content -LiteralPath $layoutSource -Raw -Encoding UTF8
$updatedLayout = [regex]::Replace(
    $layoutText,
    'file:[^"]+vertical-tabs\.wasm',
    [System.Text.RegularExpressions.MatchEvaluator]{ param($m) $resolvedPluginLoc }
)
[System.IO.File]::WriteAllText($layoutDest, $updatedLayout, [System.Text.UTF8Encoding]::new($false))

$wasmSizeKb = [Math]::Round((Get-Item -LiteralPath $wasmDest).Length / 1KB, 1)
Write-Host "[OK] Deployed plugin : $wasmDest ($wasmSizeKb KB)"
Write-Host "[OK] Deployed layout : $layoutDest"
Write-Host ""
Write-Host "Launch with:"
Write-Host "  zellij --layout vertical-tabs"
Write-Host ""
Write-Host "Or set as default in $ZellijRoot\config\config.kdl:"
Write-Host '  default_layout "vertical-tabs"'
