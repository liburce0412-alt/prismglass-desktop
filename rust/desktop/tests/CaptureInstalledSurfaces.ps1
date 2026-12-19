# Runs installed 2.0.1 static pages in a transparent, non-activating WebView2 test host.
param(
    [Parameter(Mandatory)][string]$LegacyRoot,
    [Parameter(Mandatory)][string]$Fixture,
    [Parameter(Mandatory)][string]$Output,
    [string]$WorkDirectory = [IO.Path]::GetTempPath(),
    [ValidateSet('Sky','Astro','Both')][string]$Theme = 'Both',
    [ValidateSet(96,144,0)][int]$Dpi = 0
)
$ErrorActionPreference='Stop'
$legacy=(Resolve-Path -LiteralPath $LegacyRoot).ProviderPath
if (Test-Path -LiteralPath (Join-Path $legacy 'LiquidDesktop/sidedock.html')) {
    $legacy=Join-Path $legacy 'LiquidDesktop'
}
$build=(Get-Content -Raw -LiteralPath (Join-Path $legacy '../build-info.json')|ConvertFrom-Json).buildId
if ($build -ne '2.0.1+69040698686a7d1b') { throw "Unexpected reference build $build" }
$destination=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Output)
if ((Test-Path -LiteralPath $destination) -and (Get-ChildItem -LiteralPath $destination -Force | Select-Object -First 1)) {
    throw "Use a clean reference output directory: $destination"
}
$null=[IO.Directory]::CreateDirectory($destination)
$path=(Resolve-Path -LiteralPath $Fixture).ProviderPath
$files=Get-ChildItem -LiteralPath $path -Filter '*-layout.json' -File | Where-Object {
    $layout=Get-Content -Raw -LiteralPath $_.FullName|ConvertFrom-Json
    ($Dpi -eq 0 -or $layout.dpi -eq $Dpi) -and ($Theme -eq 'Both' -or $layout.theme -eq $Theme)
}
if (!$files) { throw "Missing Rust surface fixture in $path" }
$base=(Resolve-Path -LiteralPath $WorkDirectory).ProviderPath
$work=Join-Path $base ('prism-surfaces-'+[guid]::NewGuid().ToString('N'))
$web=Join-Path $work 'web'
$process=$null
try {
    $null=[IO.Directory]::CreateDirectory($web)
    foreach ($file in @(
        'sidedock.html','sidedock.js','sidedock.css','fixed-rail.css','lifestyle.css','lifestyle.js','observatory.css',
        'weather-scene.css','weather-scene.js','weather-scenes.png','moon.js','continuous-level.js','cursor-settings.js',
        'shelf.html','shelf.js','shelf.css','island.html','island.js','island.css','glass-tooltip.css',
        'control-icons.svg','functional-icons.js','glass-materials.js','glass-renderer.js','glass-typography.css',
        'desktop-preferences.js','dock-lyrics.css','lyrics-settings.css','lyrics-settings.js','lyrics-style.js',
        'prism-hint.css','prism-hint.js'
    )) { Copy-Item -LiteralPath (Join-Path $legacy $file) -Destination $web }
    $assets=Join-Path $web 'assets'
    $null=[IO.Directory]::CreateDirectory($assets)
    Copy-Item -LiteralPath (Join-Path $legacy 'assets/moon-albedo.jpg') -Destination $assets
    foreach ($file in 'Microsoft.Web.WebView2.Core.dll','Microsoft.Web.WebView2.WinForms.dll','WebView2Loader.dll') {
        Copy-Item -LiteralPath (Join-Path $legacy $file) -Destination $work
    }
    $binary=Join-Path $work 'InstalledSurfaces.exe'
    $compiler=Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
    $options=@(
        '/nologo','/target:winexe','/platform:x64',"/out:$binary",
        '/r:System.Drawing.dll','/r:System.Windows.Forms.dll','/r:System.Web.Extensions.dll',
        "/r:$work/Microsoft.Web.WebView2.Core.dll","/r:$work/Microsoft.Web.WebView2.WinForms.dll",
        (Join-Path $legacy 'WebViewPixelScale.cs'),(Join-Path $PSScriptRoot 'InstalledSurfaces.cs')
    )
    & $compiler @options
    if ($LASTEXITCODE) { throw "Reference host compilation failed ($LASTEXITCODE)" }
    foreach ($file in $files) {
        $prefix=$file.BaseName -replace '-layout$',''
        if ($prefix -notmatch '^(sky|astro)-x-?[0-9]+-y-?[0-9]+-[0-9]+dpi$') { throw 'Unexpected fixture filename' }
        Copy-Item -LiteralPath (Join-Path $path "$prefix-reference.png") -Destination (Join-Path $web 'wallpaper.png') -Force
        $start=[Diagnostics.ProcessStartInfo]::new($binary)
        $start.WorkingDirectory=$work
        $start.WindowStyle='Hidden'
        $start.UseShellExecute=$false
        $start.CreateNoWindow=$true
        foreach ($name in 'WEBVIEW2_USER_DATA_FOLDER','WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS','WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER') {
            $null=$start.Environment.Remove($name)
        }
        foreach ($value in $destination,$file.FullName,(Join-Path $PSScriptRoot 'InstalledSurfaces.js'),$build,$prefix) {
            $start.ArgumentList.Add($value)
        }
        $process=[Diagnostics.Process]::Start($start)
        if (!$process.WaitForExit(95000)) { throw "Reference capture timed out: $prefix" }
        if ($process.ExitCode) {
            $errorLog=Join-Path $destination "$prefix-error.txt"
            if (Test-Path -LiteralPath $errorLog) { throw (Get-Content -LiteralPath $errorLog -Raw) }
            throw "Reference capture failed ($($process.ExitCode))"
        }
        $process.Dispose()
        $process=$null
        $report=Get-Content -LiteralPath (Join-Path $destination "$prefix-measurements.json") -Raw|ConvertFrom-Json
        Write-Output "$build · $prefix · $($report.captures.Count) pages · $($report.webview2)"
    }
} finally {
    if ($process) {
        if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        $process.Dispose()
    }
    if (Test-Path -LiteralPath $work) {
        $resolved=(Resolve-Path -LiteralPath $work).ProviderPath
        if ($resolved -ne $work -or (Split-Path -Parent $resolved) -ne $base.TrimEnd('\') -or
            (Split-Path -Leaf $resolved) -notmatch '^prism-surfaces-[0-9a-f]{32}$') {
            throw "Unexpected temporary path $resolved"
        }
        for ($i=0;$i -lt 40;$i++) {
            try {Remove-Item -LiteralPath $resolved -Recurse -Force;break}
            catch {if ($i -eq 39) {throw};Start-Sleep -Milliseconds 250}
        }
        if (Test-Path -LiteralPath $resolved) { throw "Reference test profile still exists at $resolved" }
    }
}
