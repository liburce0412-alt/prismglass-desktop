param(
    [Parameter(Mandatory=$true)][string]$Executable,
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [ValidateRange(5,600)][int]$IdleSeconds=12,
    [switch]$MessageInput,
    [switch]$DxgiStatistics,
    [switch]$PresentMon,
    [switch]$AllowUac,
    [switch]$InternalOnlyUnattended
)
$ErrorActionPreference='Stop'
if($InternalOnlyUnattended -and (!$MessageInput -or $AllowUac)){
    throw 'InternalOnlyUnattended requires MessageInput and cannot show a UAC prompt.'
}
$exe=(Resolve-Path -LiteralPath $Executable).Path
if([IO.Path]::GetFileName($exe) -eq 'prismglass-desktop-launcher.exe'){throw 'Use the versioned host for PID-scoped traces.'}
$output=(New-Item -ItemType Directory -Force -Path $OutputDirectory).FullName
$run=(New-Item -ItemType Directory -Path (Join-Path $output ('run-'+[guid]::NewGuid().ToString('N')))).FullName
$profile=Join-Path $run 'profile'
$trace=Join-Path $run 'dxgi.csv'
Add-Type -Path (Join-Path $PSScriptRoot 'NativePresentationFixture.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'ComposedSidebars.cs')
$driver=$null; $desktop=$null; $fixtures=$null; $collector=$null
$dock=[IntPtr]::Zero; $stage=[IntPtr]::Zero; $owner=[IntPtr]::Zero
$phases=[Collections.Generic.List[object]]::new()
$oldCsv=$env:PRISMGLASS_PRESENTATION_TRACE
$oldInput=$env:PRISMGLASS_TEST_MOUSE_MESSAGES
$oldStatistics=$env:PRISMGLASS_DXGI_STATISTICS
function Find-Owned([uint32]$ProcessId,[string]$Class,[string]$Title) {
    [NativePresentationFixture]::Find($ProcessId,$Class,$Title,$true)
}
function Digest([double[]]$Values,[double]$Period) {
    if (!$Values.Count) { return $null }
    $sorted=@($Values | Sort-Object)
    $summary=[ordered]@{count=$sorted.Count}
    foreach($q in 50,95,99) {
        $summary[('p{0}Ms' -f $q)]=[math]::Round($sorted[[int][math]::Ceiling($sorted.Count*$q/100)-1],3)
    }
    $summary.overOnePeriodPct=[math]::Round(100*@($Values | Where-Object {$_ -gt $Period+0.15}).Count/$Values.Count,2)
    $summary.overTwoPeriodsPct=[math]::Round(100*@($Values | Where-Object {$_ -gt 2*$Period+0.15}).Count/$Values.Count,2)
    $summary.over120HzPeriodPct=[math]::Round(100*@($Values | Where-Object {$_ -gt 1000/120+0.15}).Count/$Values.Count,2)
    $summary
}
function Differences($Rows,[string]$Field,[double]$Multiplier) {
    for($i=1;$i -lt $Rows.Count;$i++){
        $diff=([double]$Rows[$i].$Field-[double]$Rows[$i-1].$Field)*$Multiplier
        if($diff -gt 0){$diff}
    }
}
try {
    $internal=[ComposedSidebars]::InternalDisplay()
    $driver=[NativePresentationFixture+Driver]::new($IdleSeconds,$internal,$InternalOnlyUnattended.IsPresent)
    $env:PRISMGLASS_PRESENTATION_TRACE=$trace
    $env:PRISMGLASS_TEST_MOUSE_MESSAGES=if($MessageInput){'1'}else{$null}
    $env:PRISMGLASS_DXGI_STATISTICS=if($DxgiStatistics){'1'}else{$null}
    $driver.Guard()
    $desktop=Start-Process -FilePath $exe -ArgumentList @('--monitor','internal','--fixture-wallpaper','--astro','--data-dir',('"{0}"' -f $profile)) -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $run 'desktop.txt') -RedirectStandardError (Join-Path $run 'desktop-errors.txt')
    Set-Content -LiteralPath (Join-Path $run 'process-id.txt') -Value $desktop.Id
    $until=[Diagnostics.Stopwatch]::StartNew()
    do {
        $driver.Guard()
        if($desktop.HasExited){throw "Desktop process exited before the test surfaces appeared ($($desktop.ExitCode))"}
        $dock=Find-Owned $desktop.Id 'PrismGlassRustDesktopLayer' 'PrismGlass Dock'
        $bar=Find-Owned $desktop.Id 'PrismGlassRustDesktopLayer' 'PrismGlass 顶栏 ·'
        $mask=Find-Owned $desktop.Id 'PrismGlassRustDesktopLayer' 'PrismGlass 正在开启桌面'
        if($dock -ne [IntPtr]::Zero -and $bar -ne [IntPtr]::Zero -and $mask -eq [IntPtr]::Zero){break}
        $driver.Wait(50)
    } while($until.Elapsed.TotalSeconds -lt 12)
    if($dock -eq [IntPtr]::Zero -or $bar -eq [IntPtr]::Zero -or $mask -ne [IntPtr]::Zero){throw 'The desktop test host did not complete handoff'}
    $owner=[NativePresentationFixture]::Find($desktop.Id,'PrismGlassRustDesktopHost-','PrismGlass 桌面',$false)
    if($owner -eq [IntPtr]::Zero){throw 'The isolated owner window was not found'}
    $driver.Wait(1250)
    $dock=Find-Owned $desktop.Id 'PrismGlassRustDesktopLayer' 'PrismGlass Dock'
    if($dock -eq [IntPtr]::Zero){throw 'The Dock is unavailable after the application list settled'}
    $driver.CheckWindow($dock,$desktop.Id,$true)
    $driver.CheckWindow($bar,$desktop.Id,$true)
    $monitor=[NativePresentationFixture]::GetMonitor($dock)
    if($monitor.Hz -lt 120){ throw "Internal display is currently $($monitor.Hz) Hz" }
    $period=1000.0/$monitor.Hz
    if($PresentMon){
        $tool='D:/Cache/PrismGlass/PresentMon-2.6.0-x64.exe'
        $trusted='B2A706BC6AD475749E3B7E3409263AA1E6906D45BDCF993F6DBC0F660188F1AF'
        if((Get-FileHash -LiteralPath $tool -Algorithm SHA256).Hash -ne $trusted){throw 'PresentMon integrity check failed'}
        $etw=Join-Path $run 'presentmon.csv'
        $args=@('--process_id',$desktop.Id,'--session_name',('PrismGlass-'+[guid]::NewGuid().ToString('N')),
            '--timed','19','--terminate_after_timed','--no_console_stats','--no_track_input','--v1_metrics','--qpc_time','--output_file',('"{0}"' -f $etw))
        $launch=@{FilePath=$tool;ArgumentList=$args;WindowStyle='Hidden';PassThru=$true}
        if($AllowUac){$launch.Verb='RunAs'} else {$launch.RedirectStandardError=Join-Path $run 'presentmon-errors.txt'}
        $collector=Start-Process @launch
        $driver.Wait(650)
        if($collector.HasExited -and $collector.ExitCode){throw "PresentMon could not start capture ($($collector.ExitCode))"}
    }
    $phases.Add($driver.Sweep('Dock sweep and reversal',$dock,$desktop.Id,2700,$MessageInput.IsPresent))
    $phases.Add($driver.Sweep('Workbench glass pointer',$bar,$desktop.Id,2700,$MessageInput.IsPresent))
    # Opening Stage Manager and switching groups can take foreground focus.
    if(!$InternalOnlyUnattended){
        $fixtures=[NativePresentationFixture+StageWindows]::new($monitor.Bounds)
        $driver.Send($owner,$desktop.Id,8,$false)
        $until.Restart()
        do {
            $stage=Find-Owned $desktop.Id 'PrismGlassRustStageManager' ''
            if($stage -ne [IntPtr]::Zero){break}
            $driver.Wait(50)
        } while($until.Elapsed.TotalSeconds -lt 4)
        if($stage -eq [IntPtr]::Zero){throw 'Stage Manager did not open'}
        $fixtures.Merge($stage,0,$driver,$desktop.Id)
        $driver.Wait(200)
        $fixtures.Merge($stage,1,$driver,$desktop.Id)
        $driver.Wait(300)
        $phases.Add($driver.Reverse($stage,$fixtures.First,9,$desktop.Id))
        $cards=$fixtures.Cards($stage)
        if($cards -ne [IntPtr]::Zero){
            $phases.Add($driver.Sweep('Stage preview glass',$cards,$desktop.Id,2700,$MessageInput.IsPresent))
        }
    }
    $driver.CheckWindow($bar,$desktop.Id,$true)
    $after=[NativePresentationFixture]::GetMonitor($bar)
    if([ComposedSidebars]::InternalDisplay() -ne $internal -or $after.Device -ne $monitor.Device -or $after.Hz -ne $monitor.Hz -or $after.Dpi -ne $monitor.Dpi){
        throw 'Physical display rate or DPI changed during the trace'
    }
    if($fixtures){
        [NativePresentationFixture]::CloseOwned($stage,$desktop.Id)
        $stage=[IntPtr]::Zero
        $driver.Wait(220)
        $fixtures.Dispose();$fixtures=$null
    }
    $driver.Wait(500)
    $quietStart=[Diagnostics.Stopwatch]::GetTimestamp()
    $driver.Wait(900)
    $quietEnd=[Diagnostics.Stopwatch]::GetTimestamp()
    [NativePresentationFixture]::CloseOwned($owner,$desktop.Id)
    if(!$desktop.WaitForExit(6000) -or $desktop.ExitCode){throw 'The presentation-test desktop did not close cleanly'}
    $driver.Dispose();$driver=$null
    if($collector -and (!$collector.WaitForExit(9000) -or $collector.ExitCode)){
        throw 'PresentMon did not finish normally'
    }
    $frequency=[double][Diagnostics.Stopwatch]::Frequency
    $rows=@(Import-Csv -LiteralPath $trace)
    $presentRows=if($PresentMon){@(Import-Csv -LiteralPath $etw)}else{@()}
    if($PresentMon -and @($presentRows|Where-Object ProcessID -ne $desktop.Id).Count){throw 'A foreign process appeared in the ETW output'}
    $details=foreach($phase in $phases) {
        $samples=@($rows|Where-Object { [long]$_.hwnd -eq $phase.Hwnd -and [long]$_.qpc -ge $phase.StartQpc -and [long]$_.qpc -lt $phase.EndQpc })
        $seen=@($samples|Where-Object {$_.hresult -eq '0' -and [long]$_.syncQpc -gt 0 -and [long]$_.presented -gt 0 -and [long]$_.presentRefresh -gt 0}
            | Group-Object presented | ForEach-Object {$_.Group[0]} | Sort-Object {[long]$_.qpc})
        $pairs=@($presentRows|Where-Object {[long]$_.QPCTime -ge $phase.StartQpc -and [long]$_.QPCTime -lt $phase.EndQpc})
        $chains=foreach($chain in ($pairs|Group-Object SwapChainAddress|Sort-Object Count -Descending)){
            $shown=@($chain.Group|Where-Object {$_.Dropped -in '0','false' -and [double]$_.MsBetweenDisplayChange -gt 0})
            [ordered]@{chain=$chain.Name; count=$chain.Count; dropped=($chain.Count-@($chain.Group|Where-Object Dropped -In '0','false').Count);
                presentMode=@($chain.Group.PresentMode|Sort-Object -Unique); submitted=Digest @($chain.Group.MsBetweenPresents|Where-Object {[double]$_ -gt 0}) $period;
                displayed=Digest @($shown.MsBetweenDisplayChange) $period}
        }
        $positions=$phase.PositionChanges
        $firstObservedDisplay=foreach($sample in $seen){
            $displayQpc=[double]$sample.syncQpc+([long]$sample.presentRefresh-[long]$sample.syncRefresh)*$frequency/$monitor.Hz
            if($displayQpc -ge $phase.StartQpc){(1000*($displayQpc-$phase.StartQpc)/$frequency);break}
        }
        [ordered]@{name=$phase.Name; hwnd=$phase.Hwnd; inputs=$phase.Updates; startQpc=$phase.StartQpc; endQpc=$phase.EndQpc;
            productSubmissions=Digest @(Differences $samples qpc (1000/$frequency)) $period;
            dxgiHresultCounts=@($samples|Group-Object hresult|Select-Object Name,Count);
            observedDisplayedVblankIntervals=Digest @(Differences $seen presentRefresh $period) $period;
            syncSampledRefreshIntervals=Digest @(Differences $seen syncQpc (1000/$frequency)) $period;
            firstDisplayAfterInputEstimateMs=if($null -ne $firstObservedDisplay){[math]::Round($firstObservedDisplay,3)}else{$null};
            observedNativeWindowPositionIntervals=if($positions.Count -gt 1){Digest @(for($p=1;$p -lt $positions.Count;$p++){1000*($positions[$p]-$positions[$p-1])/$frequency}) $period}else{$null};
            presentMonChains=@($chains)}
    }
    $report=[ordered]@{build=(& $exe --build-info | ConvertFrom-Json); pid=$desktop.Id;
        monitor=[ordered]@{source=$monitor.Device;hz=$monitor.Hz;dpi=$monitor.Dpi;bounds=@($monitor.Bounds.Left,$monitor.Bounds.Top,$monitor.Bounds.Right,$monitor.Bounds.Bottom)};
        qpcHz=$frequency; nominalPeriodMs=$period; overPeriodToleranceMs=0.15; actualInteractiveDesktop=$true;
        capturedPixels=$false; recordingProcessIds=@($desktop.Id); phases=@($details); dxgiStatisticsRequested=$DxgiStatistics.IsPresent;
        internalOnlyUnattended=$InternalOnlyUnattended.IsPresent;
        omittedPhases=@(if($InternalOnlyUnattended){'Stage window switch';'Stage preview glass'});
        pointerInput=if($MessageInput){'Synthetic native messages to owned HWNDs'}else{'Physical cursor positions with exclusive input guard'};
        idleDockAndGlassSubmissions=@($rows|Where-Object { [long]$_.qpc -ge $quietStart -and [long]$_.qpc -lt $quietEnd -and [long]$_.hwnd -in @($dock.ToInt64(),$bar.ToInt64()) }).Count;
        processExitVerified=$true }
    $report|ConvertTo-Json -Depth 9 | Set-Content -LiteralPath (Join-Path $run 'summary.json') -Encoding utf8
    Write-Output $run
} finally {
    if($phases.Count){
        $phases | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $run 'phases.json') -Encoding utf8
    }
    if($driver){$driver.Dispose()}
    if($desktop){
        if(!$desktop.HasExited){
            [NativePresentationFixture]::CloseOwned($stage,$desktop.Id)
            if($owner -eq [IntPtr]::Zero){$owner=[NativePresentationFixture]::Find($desktop.Id,'PrismGlassRustDesktopHost-','PrismGlass 桌面',$false)}
            [NativePresentationFixture]::CloseOwned($owner,$desktop.Id)
            if(!$desktop.WaitForExit(3200)){$desktop.Kill();[void]$desktop.WaitForExit(3000)}
        }
        $desktop.Dispose()
    }
    if($fixtures){$fixtures.Dispose()}
    if($collector){
        if(!$collector.HasExited){try{$collector.Kill()}catch{ }}
        $collector.Dispose()
    }
    $env:PRISMGLASS_PRESENTATION_TRACE=$oldCsv
    $env:PRISMGLASS_TEST_MOUSE_MESSAGES=$oldInput
    $env:PRISMGLASS_DXGI_STATISTICS=$oldStatistics
    $resolved=Resolve-Path -LiteralPath $profile -ErrorAction SilentlyContinue
    if($resolved -and [IO.Path]::GetDirectoryName($resolved.Path) -eq $run){
        Remove-Item -LiteralPath $resolved.Path -Recurse -Force
    }
}
