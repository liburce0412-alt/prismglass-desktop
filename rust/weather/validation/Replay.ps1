param(
    [Parameter(Mandatory)] [string] $RustAnything,
    [Parameter(Mandatory)] [string] $InstalledExe,
    [Parameter(Mandatory)] [string] $RustProbe
)
$ErrorActionPreference = 'Stop'
$RustAnything = (Resolve-Path -LiteralPath $RustAnything).Path
$RustProbe = (Resolve-Path -LiteralPath $RustProbe).Path.Replace('\', '/')
$InstalledExe = (Resolve-Path -LiteralPath $InstalledExe).Path
$before = $env:PRISMGLASS_BASELINE_EXE
$scratch = Join-Path $PSScriptRoot 'replay-work'
$scratchDir = New-Item -ItemType Directory -Path $scratch -Force
if ($scratchDir.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Replay scratch must be a local directory.' }
$replayRoot = Join-Path $scratch ([guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $replayRoot | Out-Null
try {
    $env:PRISMGLASS_BASELINE_EXE = $InstalledExe
    $legacy = Join-Path $replayRoot 'LegacyWeather.exe'
    & "$env:WINDIR/Microsoft.NET/Framework64/v4.0.30319/csc.exe" /nologo /platform:x64 /codepage:65001 "/out:$legacy" /r:System.Web.Extensions.dll (Join-Path $PSScriptRoot 'LegacyWeather.cs')
    if ($LASTEXITCODE) { throw 'Legacy weather adapter failed to compile.' }

    $main = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'fixtures/nanchang-open-meteo.json') -Raw
    $hourly = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'fixtures/nanchang-seven-timer-civil.json') -Raw
    $daily = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'fixtures/nanchang-seven-timer-daily.json') -Raw
    $mainTime = 1795249881850L
    $slotTime = 1795248987213L
    $liveAlternate = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'fixtures/nanchang-seven-timer-current.json') -Raw | ConvertFrom-Json
    $liveCivil = $liveAlternate.civil | ConvertTo-Json -Depth 8 -Compress
    $liveDaily = $liveAlternate.daily | ConvertTo-Json -Depth 8 -Compress
    function Write-Case($Name, $Provider, $Time, $Body, $Daily = $null) {
        $inputJSON = @{provider = $Provider; fetchedAt = $Time; body = $Body; daily = $Daily} | ConvertTo-Json -Compress
        @{name = $Name; args = @('replay'); stdin = $inputJSON} | ConvertTo-Json -Compress
    }
    $cases = @(
        Write-Case 'capture-main' 'cma' $mainTime $main
        Write-Case 'general-model' 'open-meteo' $mainTime $main
        Write-Case 'wrong-temperature-unit' 'cma' $mainTime $main.Replace('°C', '°F')
        Write-Case 'wrong-daily-local-date' 'cma' $mainTime $main.Replace('1795190400', '1795104000')
        Write-Case 'missing-optional-fields' 'cma' $mainTime $main.Replace('13.0', 'null').Replace('"weather_code":0', '"weather_code":null')
        Write-Case 'expired-source-time' 'cma' ($mainTime + 10800000) $main
        Write-Case 'future-source-time' 'cma' ($mainTime - 600000) $main
        Write-Case 'capture-fallback' 'seven-timer' $liveAlternate.fetchedAt $liveCivil $liveDaily
        Write-Case 'fallback-no-daily' 'seven-timer' $slotTime $hourly
        Write-Case 'fallback-midnight' 'seven-timer' 1795276800000L $hourly $daily
        Write-Case 'fallback-humidity-token' 'seven-timer' $slotTime $hourly.Replace('clearday', 'humidday') $daily
        Write-Case 'fallback-invalid-unit' 'seven-timer' $slotTime $hourly.Replace('"temp2m":16', '"temp2m":"16"') $daily
        Write-Case 'fallback-slot-gap' 'seven-timer' 1795251600000L $hourly $daily
        Write-Case 'non-json' 'cma' $mainTime '<html>timeout</html>'
    )
    $inputs = Join-Path $replayRoot 'inputs.jsonl'
    $cases | Set-Content -LiteralPath $inputs -Encoding utf8
    & $RustAnything app record $replayRoot --inputs $inputs --no-traps --name LegacyWeather -- $legacy.Replace('\', '/')
    if ($LASTEXITCODE) { throw 'Rust Anything recording failed.' }
    & $RustAnything app replay $replayRoot
    $legacyResult = $LASTEXITCODE
    $report = Join-Path $replayRoot 'rust/app-cases/replay-report.md'
    Copy-Item -LiteralPath $report -Destination (Join-Path $PSScriptRoot 'legacy-replay-report.md')
    if ($legacyResult) { throw 'The installed C# parser failed to replay its own recording.' }
    & $RustAnything app replay $replayRoot --build ('"' + $RustProbe + '"')
    $result = $LASTEXITCODE
    Copy-Item -LiteralPath $report -Destination (Join-Path $PSScriptRoot 'rust-replay-report.md')
    if ($result) { exit $result }
} finally {
    $env:PRISMGLASS_BASELINE_EXE = $before
    $resolved = (Resolve-Path -LiteralPath $replayRoot).Path
    $boundary = [IO.Path]::GetFullPath($scratch) + [IO.Path]::DirectorySeparatorChar
    if (!$resolved.StartsWith($boundary, [StringComparison]::OrdinalIgnoreCase)) { throw 'Replay cleanup escaped its scratch directory.' }
    Remove-Item -LiteralPath $resolved -Recurse -Force
    if (Test-Path -LiteralPath $resolved) { throw 'Replay scratch cleanup failed.' }
}
