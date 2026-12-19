Add-Type -Path (Join-Path $PSScriptRoot 'NativePresentationFixture.cs')
$dxgi=Join-Path $out 'dxgi.csv'
if(Test-Path -LiteralPath $dxgi){throw 'Select a fresh presentation diagnostic output directory'}
$oldPath=$env:PRISMGLASS_PRESENTATION_TRACE
$oldInput=$env:PRISMGLASS_TEST_MOUSE_MESSAGES
$phases=[Collections.Generic.List[object]]::new()
$monitors=@{}
function TimingStats([double[]]$samples) {
 if(!$samples.Count){return $null}
 $ordered=@($samples | Sort-Object)
 [ordered]@{samples=$ordered.Count;
  p50Ms=[math]::Round($ordered[[int][math]::Ceiling($ordered.Count*.5)-1],3);
  p95Ms=[math]::Round($ordered[[int][math]::Ceiling($ordered.Count*.95)-1],3);
  p99Ms=[math]::Round($ordered[[int][math]::Ceiling($ordered.Count*.99)-1],3)}
}
function TickIntervals($records,[long]$frequency){
 for($i=1;$i -lt $records.Count;$i++){1000.0*([long]$records[$i].qpc-[long]$records[$i-1].qpc)/$frequency}
}
try {
 $env:PRISMGLASS_PRESENTATION_TRACE=$dxgi
 $env:PRISMGLASS_TEST_MOUSE_MESSAGES='1'
 $probe=[Action[IntPtr,uint32]]{
  param($privateDesktop,$processId)
  $until=[Diagnostics.Stopwatch]::StartNew()
  do {
   $dock=[PrismGlassIsolatedHost]::FindOwned($privateDesktop,$processId,'PrismGlassRustDesktopLayer','PrismGlass Dock')
   $bar=[PrismGlassIsolatedHost]::FindOwned($privateDesktop,$processId,'PrismGlassRustDesktopLayer','PrismGlass 顶栏 ·',$true)
   $cover=[PrismGlassIsolatedHost]::FindOwned($privateDesktop,$processId,'PrismGlassRustDesktopLayer','PrismGlass 正在开启桌面')
   if($dock -ne [IntPtr]::Zero -and $bar -ne [IntPtr]::Zero -and $cover -eq [IntPtr]::Zero){break}
   Start-Sleep -Milliseconds 50
  } while($until.Elapsed.TotalSeconds -lt 8)
  if($dock -eq [IntPtr]::Zero -or $bar -eq [IntPtr]::Zero -or $cover -ne [IntPtr]::Zero){throw 'Private desktop did not finish startup'}
  Start-Sleep -Milliseconds 1200
  $dock=[PrismGlassIsolatedHost]::FindOwned($privateDesktop,$processId,'PrismGlassRustDesktopLayer','PrismGlass Dock')
  $driver=[NativePresentationFixture+Driver]::new()
  try {
   foreach($window in @($dock,$bar)) {
    try { $monitors[$window.ToInt64()]=[NativePresentationFixture]::GetMonitor($window) }
    catch { $monitors[$window.ToInt64()]=$null }
   }
   $phases.Add($driver.Sweep('Dock sweep and reversal',$dock,$processId,2700,$true,$false))
   $phases.Add($driver.Sweep('Workbench glass pointer',$bar,$processId,2700,$true,$false))
  } finally { $driver.Dispose() }
 }
 $status=[PrismGlassIsolatedHost]::Preferences($exe,('PrismGlassPresentation-'+$suffix),$profile,(Join-Path $out 'host.txt'),$probe)
 if($status -or !(Test-Path -LiteralPath $dxgi)){throw "Private presentation run did not produce a clean trace (exit $status)"}
 $frequency=[Diagnostics.Stopwatch]::Frequency
 $rows=Import-Csv -LiteralPath $dxgi
 $summary=foreach($phase in $phases){
  $samples=@($rows|Where-Object { [long]$_.hwnd -eq $phase.Hwnd -and [long]$_.qpc -ge $phase.StartQpc -and [long]$_.qpc -lt $phase.EndQpc })
  if($samples.Count -lt 2){throw "No own submissions during $($phase.Name)"}
  $submitted=@($samples | Where-Object accepted -ne 'false')
  $monitor=$monitors[[long]$phase.Hwnd]
  $period=if($monitor.Hz -gt 1){1000.0/$monitor.Hz}else{$null}
  $intervals=@(TickIntervals $submitted $frequency)
  $overTwo=if($period){@($intervals | Where-Object {$_ -gt 2*$period}).Count}else{$null}
  $other=@($rows | Where-Object { [long]$_.hwnd -ne $phase.Hwnd -and [long]$_.qpc -ge $phase.StartQpc -and [long]$_.qpc -lt $phase.EndQpc }
    | Group-Object hwnd | Sort-Object Count -Descending | Select-Object Name,Count)
  [ordered]@{name=$phase.Name; hwnd=$phase.Hwnd; startQpc=$phase.StartQpc; endQpc=$phase.EndQpc; inputs=$phase.Updates;
   attempts=TimingStats @(TickIntervals $samples $frequency);
   accepted=TimingStats @(TickIntervals $submitted $frequency);
   queueBusy=$samples.Count-$submitted.Count;
   hz=$monitor.Hz; dpi=$monitor.Dpi; nominalPeriodMs=if($period){[Math]::Round($period,3)}else{$null};
   acceptedIntervalsOverTwoPeriods=$overTwo;
   acceptedOverTwoPeriodsPercent=if($period -and $intervals.Count){[Math]::Round(100.0*$overTwo/$intervals.Count,2)}else{$null};
   firstAcceptedAfterSweepStartMs=if($submitted.Count){[Math]::Round(1000.0*([long]$submitted[0].qpc-$phase.StartQpc)/$frequency,3)}else{$null};
   otherHwndAttempts=$other;
   presentApi=TimingStats @($samples | Where-Object { $null -ne $_.presentApiTicks } | ForEach-Object {1000.0*[long]$_.presentApiTicks/$frequency});
   copyApi=TimingStats @($samples | Where-Object { $null -ne $_.copyTicks } | ForEach-Object {1000.0*[long]$_.copyTicks/$frequency})}
 }
 [ordered]@{build=(& $exe --build-info | ConvertFrom-Json); interactiveDesktop=$false; physicalPresentationMeasured=$false;
  timing='QPC between swap-chain submissions accepted by DXGI during synthetic native input. The first submission after sweep start is an application timestamp; physical display and input-to-photon latency are unmeasured.';
  phases=@($summary)} |
  ConvertTo-Json -Depth 7 | Tee-Object -FilePath (Join-Path $out 'summary.json')
} finally {
 $env:PRISMGLASS_PRESENTATION_TRACE=$oldPath
 $env:PRISMGLASS_TEST_MOUSE_MESSAGES=$oldInput
}
