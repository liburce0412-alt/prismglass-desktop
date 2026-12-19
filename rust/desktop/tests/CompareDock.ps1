param(
 [string]$Rainmeter = 'C:\Program Files\Rainmeter\Rainmeter.exe',
 [string]$Toolchain = 'stable-x86_64-pc-windows-gnu',
 [string]$EvidenceDirectory = 'artifacts/prismglass-rust-desktop',
 [string]$TargetDirectory
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$evidence = [IO.Path]::GetFullPath($EvidenceDirectory,$repo)
if(!$TargetDirectory){$TargetDirectory=Join-Path $evidence 'target'}
$fixture = Join-Path $evidence ('dock-fixture-'+[guid]::NewGuid().ToString('N'))
$skin = Join-Path $fixture 'Skins/DockGeometry'
$process = $null
$oldReference = $env:PRISMGLASS_DOCK_REFERENCE
New-Item -ItemType Directory -Force -Path $skin | Out-Null
try {
 @"
[Rainmeter]
SkinPath=$fixture\Skins\
DisableVersionCheck=1
[DockGeometry]
Active=1
WindowX=-16000
WindowY=-16000
KeepOnScreen=0
SavePosition=0
AlwaysOnTop=-2
"@ | Set-Content -LiteralPath "$fixture/Rainmeter.ini" -Encoding unicode
 @"
[Rainmeter]
Update=1000
[Variables]
Fixture=$fixture\
ProductionScript=$repo\rainmeter\PrismGlass\@Resources\Dock.lua
Cases=$PSScriptRoot\dock-cases.tsv
[Measure]
Measure=Script
ScriptFile=$PSScriptRoot\record-dock.lua
[Invisible]
Meter=Shape
Shape=Rectangle 0,0,1,1 | Fill Color 0,0,0,1 | StrokeWidth 0
"@ | Set-Content -LiteralPath "$skin/Main.ini" -Encoding unicode
 $process = Start-Process -FilePath $Rainmeter -ArgumentList ('"'+$fixture+'\Rainmeter.ini"') -WindowStyle Hidden -PassThru
 $deadline = [DateTime]::UtcNow.AddSeconds(15)
 $source = Join-Path $fixture 'legacy-dock.tsv'
 do {
  Start-Sleep -Milliseconds 120
  $sample = if (Test-Path -LiteralPath $source) { Get-Content -LiteralPath $source -Raw } else { '' }
 } until ($sample -match '(?m)^(DONE|ERROR)' -or $process.HasExited -or [DateTime]::UtcNow -ge $deadline)
 if ($sample -notmatch '(?m)^DONE\s*$') { throw "Legacy native Dock harness failed: $sample" }
 $env:PRISMGLASS_DOCK_REFERENCE = Join-Path $evidence 'legacy-dock.tsv'
 Copy-Item -LiteralPath $source -Destination $env:PRISMGLASS_DOCK_REFERENCE
 & cargo "+$Toolchain" test --offline --locked --manifest-path "$repo/Cargo.toml" --target-dir $TargetDirectory -p prismglass-desktop --test legacy_dock -- --ignored --nocapture
 if ($LASTEXITCODE) { throw 'Legacy and Rust Dock geometry differ' }
}
finally {
 $env:PRISMGLASS_DOCK_REFERENCE = $oldReference
 if ($process) {
  if (!$process.HasExited) { Stop-Process -Id $process.Id }
  $process.Dispose()
 }
 $resolved = (Resolve-Path -LiteralPath $fixture).Path
 if ((Split-Path -Parent $resolved) -ne $evidence -or (Split-Path -Leaf $resolved) -notmatch '^dock-fixture-[0-9a-f]{32}$') {
  throw 'Unexpected native Dock fixture directory'
 }
 Remove-Item -LiteralPath $resolved -Recurse -Force
}
