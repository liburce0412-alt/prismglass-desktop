param(
    [Parameter(Mandatory)][string]$Cli,
    [Parameter(Mandatory)][string]$Probe,
    [string]$Output = 'artifacts/rust-migration/dock',
    [string]$Reference = 'artifacts/prismglass-rust-desktop/legacy-dock.tsv'
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$cliPath = (Resolve-Path -LiteralPath $Cli).Path
$binary = (Resolve-Path -LiteralPath $Probe).Path.Replace('\','/')
$native = [IO.Path]::GetFullPath($Reference,$repo)
$source = Join-Path $repo 'rust/desktop/tests/dock-cases.tsv'
if (!(Test-Path -LiteralPath $native)) { throw 'First run rust/desktop/tests/CompareDock.ps1 to measure Dock.lua through Rainmeter' }
$out = [IO.Path]::GetFullPath($Output, $repo)
$null = [IO.Directory]::CreateDirectory($out)
$fixture = Join-Path $out ('record-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($fixture)
$saved = $env:PRISMGLASS_DOCK_REFERENCE
try {
    $env:PRISMGLASS_DOCK_REFERENCE = $native
    $inputs = Join-Path $fixture 'inputs.jsonl'
    Get-Content -LiteralPath $source | ForEach-Object {
        @{name=($_.Split([char]9)[0]); args=@(); stdin=$_} | ConvertTo-Json -Compress
    } | Set-Content -LiteralPath $inputs -Encoding utf8NoBOM
    $adapter = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot 'DockOriginal.cjs')).Path.Replace('\','/')
    & $cliPath app record $fixture --inputs $inputs --no-traps --name DockGeometry -- node $adapter
    if ($LASTEXITCODE) { throw 'Cannot record the native Dock sample' }
    & $cliPath app replay $fixture
    if ($LASTEXITCODE) { throw 'Original replay deviates from the captured Lua data' }
    $report = Join-Path $fixture 'rust/app-cases/replay-report.md'
    Copy-Item -LiteralPath $report -Destination (Join-Path $out 'native-replay.md')
    & $cliPath app replay $fixture --build ('"' + $binary + '"')
    $status = $LASTEXITCODE
    Copy-Item -LiteralPath $report -Destination (Join-Path $out 'rust-replay.md')
    if ($status) { throw 'Rust Dock geometry differs from native Rainmeter' }
    Write-Output $fixture
} finally { $env:PRISMGLASS_DOCK_REFERENCE = $saved }
