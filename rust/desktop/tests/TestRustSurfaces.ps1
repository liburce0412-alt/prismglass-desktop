# Run from pwsh on a two-display PC. Use the real PrismGlass desktop host executable.
# No physical input, account requests or writes to the installed application's data.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$TargetDirectory,
    [string]$LegacyRoot,
    [switch]$ReuseReference
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$hostPath=(Resolve-Path -LiteralPath $Executable).Path
$dir=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
$target=(Resolve-Path -LiteralPath $TargetDirectory).Path
$legacy=if ($LegacyRoot) { (Resolve-Path -LiteralPath $LegacyRoot).Path }
$reference=Join-Path $dir 'reference-2.0.1'
if (!$ReuseReference -and (!$legacy -or (Test-Path -LiteralPath $reference))) {
    throw 'Provide -LegacyRoot and a fresh output folder, or -ReuseReference for a previously captured reference.'
}
if ($ReuseReference -and !(Test-Path -LiteralPath $reference -PathType Container)) {
    throw "Missing reference images in $reference"
}
$variables=@('PRISMGLASS_SIDEBAR_CAPTURE_DIR','PRISMGLASS_SIDEBAR_GLASS_ONLY','PRISMGLASS_NATIVE_PROOF',
    'PRISMGLASS_SIDEBAR_WEB_PROOF','PRISMGLASS_ISLAND_PROOF_DIR','PRISMGLASS_TOPBAR_PROOF')
$saved=@{}
foreach ($variable in $variables) {
    $saved[$variable]=[Environment]::GetEnvironmentVariable($variable)
    Remove-Item -LiteralPath "Env:$variable" -ErrorAction SilentlyContinue
}
function Invoke-SurfaceHost([string]$name,[bool]$astro,[bool]$glass) {
    $out=(New-Item -ItemType Directory -Path (Join-Path $dir $name) -Force).FullName
    $env:PRISMGLASS_SIDEBAR_CAPTURE_DIR=Join-Path $dir $(if ($glass) {'glass'}else{'rails'})
    if ($glass) {$env:PRISMGLASS_SIDEBAR_GLASS_ONLY='1'}
    else {Remove-Item -LiteralPath 'Env:PRISMGLASS_SIDEBAR_GLASS_ONLY' -ErrorAction SilentlyContinue}
    $options=@{Executable=$hostPath;OutputDirectory=$out;ReducedMotion=$true}
    if (!$astro) {
        & (Join-Path $PSScriptRoot 'TestIsolatedHost.ps1') @options
        return
    }
    $profilePath=Join-Path $out ('astro-profile-'+[guid]::NewGuid().ToString('N'))
    [void](New-Item -Path $profilePath -ItemType Directory)
    try {
        Set-Content -LiteralPath (Join-Path $profilePath 'appearance.json') -Value '{"theme":"Astro"}' -Encoding utf8NoBOM
        & (Join-Path $PSScriptRoot 'TestIsolatedHost.ps1') @options -DataDirectory $profilePath
    } finally {
        $item=Get-Item -LiteralPath $profilePath -Force
        if ($item.FullName -ne $profilePath -or $item.Parent.FullName -ne $out -or
            $item.Name -notmatch '^astro-profile-[a-f0-9]{32}$' -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected private profile path $profilePath"
        }
        Remove-Item -LiteralPath $item.FullName -Recurse -Force
        if (Test-Path -LiteralPath $item.FullName) {throw 'Failed to clean the temporary Astro profile'}
    }
}
function Invoke-DesktopReview([string]$log,[string[]]$tests) {
    cargo +stable-x86_64-pc-windows-gnu test --bin prismglass-desktop --offline --target-dir $target -p prismglass-desktop -- --test-threads=1 --include-ignored --nocapture @tests 2>&1 |
        Tee-Object -FilePath (Join-Path $dir $log)
    if ($LASTEXITCODE) {throw "Failed desktop checks in $log"}
}
Push-Location $root
try {
    Invoke-SurfaceHost 'isolated' $false $false
    Invoke-SurfaceHost 'isolated-astro' $true $false
    Invoke-SurfaceHost 'isolated-glass' $false $true
    Invoke-SurfaceHost 'isolated-astro-glass' $true $true
    foreach ($variable in $variables[0..1]) {Remove-Item -LiteralPath "Env:$variable" -ErrorAction SilentlyContinue}
    if (!$ReuseReference) {
        & (Join-Path $PSScriptRoot 'CaptureInstalledSurfaces.ps1') -LegacyRoot $legacy -Fixture (Join-Path $dir 'rails') -Output $reference -WorkDirectory $target
    }
    $env:PRISMGLASS_ISLAND_PROOF_DIR=Join-Path $dir 'island'
    $env:PRISMGLASS_TOPBAR_PROOF=Join-Path $dir 'topbar'
    Invoke-DesktopReview 'surface-tests.txt' @('status_bar::tests','island::tests','weather::tests','host::sidebars',
        'graphics::rail_icons','stage::layout','stage_ui::strip','stage_preview::tests',
        'local_tools::tests::account_windows','local_tools::tests::quota_cache_loads')
    $env:PRISMGLASS_NATIVE_PROOF=Join-Path $dir 'native'
    Invoke-DesktopReview 'native.txt' @('dock_settings_ui::reviews','weather::tests::embedded_weather')
    $env:PRISMGLASS_SIDEBAR_WEB_PROOF=Join-Path $dir 'embedded'
    Invoke-DesktopReview 'web-embedded.txt' @('host::sidebars::web::tests')
    cargo +stable-x86_64-pc-windows-gnu test --lib --offline --target-dir $target -p prismglass-weather 2>&1 |
        Tee-Object -FilePath (Join-Path $dir 'weather-tests.txt')
    if ($LASTEXITCODE) {throw 'Weather suite failed'}
    & (Join-Path $PSScriptRoot 'CompareRustSurfaces.ps1') -InputDirectory $dir |
        Out-String -Width 160 | Tee-Object -FilePath (Join-Path $dir 'surface-comparison.txt')
} finally {
    Pop-Location
    foreach ($variable in $variables) {
        if ($null -eq $saved[$variable]) {Remove-Item -LiteralPath "Env:$variable" -ErrorAction SilentlyContinue}
        else {[Environment]::SetEnvironmentVariable($variable,$saved[$variable])}
    }
}
