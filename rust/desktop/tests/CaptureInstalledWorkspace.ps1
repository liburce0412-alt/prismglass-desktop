# Reference only. No PrismGlass executable, login task, settings file or normal WebView2 profile is opened.
param(
    [Parameter(Mandatory)][string]$LegacyRoot,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$Fixture,
    [string]$WorkDirectory = [IO.Path]::GetTempPath(),
    [switch]$SmokeTest
)
$ErrorActionPreference = 'Stop'
$legacy = (Resolve-Path -LiteralPath $LegacyRoot).ProviderPath
if (Test-Path -LiteralPath (Join-Path $legacy 'LiquidDesktop/workspace.html')) {
    $legacy = Join-Path $legacy 'LiquidDesktop'
}
$fixtureRoot = (Resolve-Path -LiteralPath $Fixture).ProviderPath
$build = (Get-Content -LiteralPath (Join-Path $legacy '../build-info.json') -Raw | ConvertFrom-Json).buildId
if ($build -ne '2.0.1+69040698686a7d1b') { throw "Unexpected reference build $build" }
$messages = Join-Path $fixtureRoot 'messages.json'
$wallpaper = Join-Path $fixtureRoot 'wallpaper.png'
foreach ($path in $messages,$wallpaper) {
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing fixture file $path" }
}
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if ((Test-Path -LiteralPath $destination) -and (Get-ChildItem -LiteralPath $destination -Force | Select-Object -First 1)) {
    throw "Use an empty capture directory to avoid mixing reference runs. Found files in $destination"
}
$null = [IO.Directory]::CreateDirectory($destination)
$base = (Resolve-Path -LiteralPath $WorkDirectory).ProviderPath
$work = Join-Path $base ("prism-reference-" + [guid]::NewGuid().ToString('N'))
$web = Join-Path $work 'web'
$process = $null
try {
    $null = [IO.Directory]::CreateDirectory($web)
    # Expose only the static bundle and the test wallpaper at the virtual HTTPS origin.
    foreach ($file in @(
        'workspace.html', 'workspace.js', 'workspace.css', 'control-icons.svg', 'functional-icons.js',
        'glass-materials.js', 'glass-renderer.js', 'glass-typography.css', 'desktop-preferences.js',
        'glass-editor.html', 'glass-editor.js', 'glass-editor.css', 'glass-editor-renderer.js',
        'app-center.js', 'app-center.css', 'dock-lyrics.css', 'lyrics-settings.css', 'lyrics-settings.js',
        'lyrics-style.js', 'prism-hint.css', 'prism-hint.js'
    )) { Copy-Item -LiteralPath (Join-Path $legacy $file) -Destination $web }
    Copy-Item -LiteralPath $wallpaper -Destination $web
    $icons = Join-Path $fixtureRoot 'icons'
    if (Test-Path -LiteralPath $icons -PathType Container) {
        $iconRoot = [IO.Directory]::CreateDirectory((Join-Path $web 'icons')).FullName
        Get-ChildItem -LiteralPath $icons -File | Where-Object {
            $_.Extension -in '.png','.jpeg','.jpg','.webp' -and !$_.LinkType
        } | Copy-Item -Destination $iconRoot
    }
    foreach ($file in 'Microsoft.Web.WebView2.Core.dll','Microsoft.Web.WebView2.WinForms.dll','WebView2Loader.dll') {
        Copy-Item -LiteralPath (Join-Path $legacy $file) -Destination $work
    }
    $binary = Join-Path $work 'InstalledWorkspace.exe'
    $compiler = Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
    $options = @(
        '/nologo', '/target:winexe', '/platform:x64', "/out:$binary",
        '/r:System.Drawing.dll', '/r:System.Windows.Forms.dll', '/r:System.Web.Extensions.dll',
        "/r:$work/Microsoft.Web.WebView2.Core.dll", "/r:$work/Microsoft.Web.WebView2.WinForms.dll",
        (Join-Path $legacy 'WebViewPixelScale.cs'), (Join-Path $PSScriptRoot 'InstalledWorkspace.cs')
    )
    & $compiler @options
    if ($LASTEXITCODE -ne 0) { throw "Reference harness compilation failed ($LASTEXITCODE)" }
    $start = [Diagnostics.ProcessStartInfo]::new($binary)
    $start.WorkingDirectory = $work
    $start.WindowStyle = 'Hidden'
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($name in 'WEBVIEW2_USER_DATA_FOLDER','WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER') {
        $null = $start.Environment.Remove($name)
    }
    foreach ($value in $destination,$messages,(Join-Path $PSScriptRoot 'InstalledWorkspace.js'),$build) {
        $start.ArgumentList.Add($value)
    }
    if ($SmokeTest) {
        Write-Warning 'Smoke test on the primary monitor. These files are not internal-display acceptance evidence.'
        $start.ArgumentList.Add('--smoke-test')
    }
    $process = [Diagnostics.Process]::Start($start)
    if (!$process.WaitForExit(100000)) { throw 'Reference capture timed out' }
    if ($process.ExitCode -ne 0) {
        $errorLog = Join-Path $destination 'error.txt'
        if (Test-Path -LiteralPath $errorLog) { throw (Get-Content -LiteralPath $errorLog -Raw) }
        throw "Reference capture failed ($($process.ExitCode))"
    }
    $results = Get-Content -LiteralPath (Join-Path $destination 'measurements.json') -Raw | ConvertFrom-Json
    $names = $results.captures | Where-Object segment -eq 0 | ForEach-Object { $_.page }
    Write-Output "$build · $($results.monitor.name) · $($results.monitor.dpi) DPI · $($names.Count) pages · $($results.captures.Count) captures"
    Write-Output $destination
} finally {
    if ($process) {
        if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
    }
    if (Test-Path -LiteralPath $work) {
        $resolved = (Resolve-Path -LiteralPath $work).ProviderPath
        if (($resolved -ne $work) -or ((Split-Path -Parent $resolved) -ne $base.TrimEnd('\')) -or
            ((Split-Path -Leaf $resolved) -notmatch '^prism-reference-[0-9a-f]{32}$')) {
            throw "Unsafe reference profile cleanup path $resolved"
        }
        for ($attempt = 0; $attempt -lt 40; $attempt++) {
            try { Remove-Item -LiteralPath $resolved -Recurse -Force; break }
            catch { if ($attempt -eq 39) { throw }; Start-Sleep -Milliseconds 250 }
        }
        if (Test-Path -LiteralPath $resolved) { throw "Reference profile still present at $resolved" }
    }
}
