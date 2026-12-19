# Run the regular launcher with an isolated data directory on the built-in display.
# The loopback debugging port is allocated by WebView2 for this child only.
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [ValidateSet('Diagnostics','Probe','Capture','Controls','Resume','Apps','Windows','Narrow','Lyrics','Materials','Drag','Corners')][string]$Mode='Probe',
    [switch]$Fresh,
    [switch]$SampleWallpaper,
    [switch]$MatchInstalled,
    [switch]$ContinueCapture,
    [switch]$Physical,
    [switch]$InternalOnlyUnattended,
    [switch]$Astro
)
$ErrorActionPreference='Stop'
if($InternalOnlyUnattended -and (!$SampleWallpaper -or $Mode -in 'Windows','Drag','Diagnostics')){
    throw 'Concurrent checks require an internal sample with no physical input.'
}
if($MatchInstalled -and $Mode -ne 'Capture'){throw 'Matched geometry is a capture-only check'}
if($ContinueCapture -and ($Fresh -or $Mode -ne 'Capture' -or !$Physical)){throw 'ContinueCapture requires a previous physical Capture run'}
$exe=(Resolve-Path -LiteralPath $Executable).Path
$out=[IO.Path]::GetFullPath($OutputDirectory)
$profilePath=[IO.Path]::GetFullPath($WorkDirectory)
if($Fresh -and (Test-Path -LiteralPath $profilePath)){ throw "Use a fresh private profile for this test" }
if(!$Fresh -and !(Test-Path -LiteralPath (Join-Path $profilePath 'PrismGlass.workspace-test'))){ throw "Refusing a non-fixture profile" }
if($ContinueCapture){
    if([IO.File]::ReadAllText((Join-Path $profilePath 'PrismGlass.workspace-test')) -ne 'Capture'){throw 'Wrong profile for this capture'}
    $lastCapture=Get-Content -LiteralPath (Join-Path $out 'native.json') -Raw|ConvertFrom-Json
    if($lastCapture.mode -ne 'Capture' -or $lastCapture.exe -ne $exe -or !$lastCapture.physical -or
       $lastCapture.profile -ne $profilePath -or $lastCapture.astro -ne $Astro.IsPresent -or
       $lastCapture.sampleWallpaper -ne $SampleWallpaper.IsPresent -or $lastCapture.matchedPhysicalSize -ne $MatchInstalled.IsPresent){
        throw 'Cannot mix builds, profiles or themes in a physical capture'
    }
}
foreach($file in 'NativePresentationFixture.cs','GlassScreenReference.cs','DesktopAcceptanceWindows.cs','WorkspaceInput.cs','ComposedSidebars.cs'){
    Add-Type -Path (Join-Path $PSScriptRoot $file)
}
Add-Type -AssemblyName System.Drawing.Common
if(!$InternalOnlyUnattended){[WorkspaceInput]::RequireIdle()}
$internalDisplay=[ComposedSidebars]::InternalDisplay()
$dpi=[GlassScreenReference]::SetThreadDpiAwarenessContext([IntPtr](-4))
if($dpi -eq [IntPtr]::Zero){throw 'Cannot use physical monitor coordinates'}
$owner=[IntPtr]::Zero
$node=$null
$app=$null
$pointer=$null
$idleGuard=if($InternalOnlyUnattended){[NativePresentationFixture+Driver]::new(0,$internalDisplay,$true)}else{[NativePresentationFixture+Driver]::new()}
$blur=[IntPtr]::Zero
function Assert-FixtureIdle {
    if($idleGuard){$idleGuard.Guard()}
    if($pointer -and !$InternalOnlyUnattended){$pointer.Guard()}
}
function Wait-ForState([scriptblock]$Test,[string]$Label,[int]$Seconds=28){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        Assert-FixtureIdle
        $actual=& $Test
        if($actual -and ($actual -isnot [IntPtr] -or $actual -ne [IntPtr]::Zero)){return $actual}
        if($app.HasExited){throw "Desktop stopped while waiting for $Label"}
        Start-Sleep -Milliseconds 20
    } while($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timed out waiting for $Label"
}
function Find-View([string]$Class='PrismGlassRustWorkspace',[string]$Caption='PrismGlass · 应用与设置'){
    [NativePresentationFixture]::Find($targetPid,$Class,$Caption,$true)
}
function Set-ReferenceBounds {
    if(!$MatchInstalled){return}
    $idleGuard.Guard()
    # Installed 2.0.1 uses a 1000 x 720 physical-pixel client even at 144
    # DPI. Keep each renderer at its own normal zoom and measure reflow.
    $x=[int]($area.Left+($screen.Width-1000)/2)
    $y=[int]($area.Top+($screen.Height-720)/2)
    $fit=[WorkspaceInput]::new($window,$dock,$targetPid,[bool]$InternalOnlyUnattended)
    try{
        $fit.Fit($x,$y,1000,720)
        $null=Wait-ForState {
            $r=[GlassScreenReference]::Bounds($window)
            $r.Left -eq $x -and $r.Top -eq $y -and $r.Width -eq 1000 -and $r.Height -eq 720
        } 'installed physical geometry'
        Start-Sleep -Milliseconds 240
    }finally{$fit.Dispose()}
}
function Save-Physical([IntPtr]$Window,[string]$FileName){
    if($FileName -notmatch '^[a-zA-Z0-9_-]+\.png$'){throw 'Invalid picture name'}
    Assert-FixtureIdle
    $rect=[GlassScreenReference]::Bounds($Window)
    if(!$screen.Contains($rect)){throw "Candidate $FileName ($($rect.Left),$($rect.Top) $($rect.Width)x$($rect.Height)) left internal display ($($screen.Left),$($screen.Top) $($screen.Width)x$($screen.Height))"}
    $targetDisplay=[NativePresentationFixture]::GetMonitor($Window)
    if($targetDisplay.Device -ne $internalDisplay -or [ComposedSidebars]::InternalDisplay() -ne $internalDisplay){throw 'Capture target moved off the built-in display'}
    $active=[GlassScreenReference]::GetForegroundWindow() -eq $Window
    $gray=[Drawing.Bitmap]::new($rect.Width,$rect.Height)
    $graphics=[Drawing.Graphics]::FromImage($gray)
    try{$graphics.Clear([Drawing.Color]::FromArgb(92,92,92))}finally{$graphics.Dispose()}
    $hb=$gray.GetHbitmap()
    $back=[IntPtr]::Zero
    $stack='unchanged'
    try{
        $back=[GlassScreenReference]::Matte($rect,$hb)
        for($n=0;$n -lt 8;$n++){
            Assert-FixtureIdle
            if($InternalOnlyUnattended -and $n -ge 2){
                # Only the isolated product window and neutral backdrop may
                # move. The full Z order must still pass before and after copy.
                $idleGuard.CheckWindow($Window,$targetPid,$true)
                [GlassScreenReference]::BackSingle($back,$Window)
                $stack='fixture pair in front'
            }else{
                [WorkspaceInput]::BackWithMatte($Window,$back,$targetPid)
            }
            [GlassScreenReference]::CommitMatte($back)
            Start-Sleep -Milliseconds (40+10*$n)
            Assert-FixtureIdle
            if([GlassScreenReference]::DwmFlush() -lt 0){throw 'DWM did not present the surface'}
            if(![GlassScreenReference]::Bounds($Window).Equals($rect)){throw 'Window moved during capture'}
            try {
                $captured=[GlassScreenReference]::PhysicalBitmap($back,$Window,$rect,$targetPid)
                break
            }catch{
                if($n -eq 7){ throw }
                Start-Sleep -Milliseconds 200
            }
        }
        try{
            Assert-FixtureIdle
            if(![GlassScreenReference]::Bounds($Window).Equals($rect) -or
               $active -ne ([GlassScreenReference]::GetForegroundWindow() -eq $Window)){
                throw 'Geometry or foreground changed during capture'
            }
            $bitmap=[Drawing.Bitmap]::FromHbitmap($captured)
            try{ $bitmap.Save((Join-Path $out $FileName),[Drawing.Imaging.ImageFormat]::Png) }
            finally{$bitmap.Dispose()}
            if($Mode -in 'Windows','Corners'){
                $profile=[WorkspaceInput]::Outline($Window)
                [ordered]@{file=$FileName;dpi=$targetDisplay.Dpi;insets=$profile;corners=4;maximized=($profile.Length -eq 0)} |
                    ConvertTo-Json -Compress | Add-Content -LiteralPath (Join-Path $out 'corners.jsonl') -Encoding utf8NoBOM
            }
            [ordered]@{file=$FileName;source='DWM screen BitBlt';backing='opaque fixture';zOrder=$stack
                frame=@($rect.Left,$rect.Top,$rect.Width,$rect.Height);dpi=$targetDisplay.Dpi;active=$active;attempt=$n+1
            } | ConvertTo-Json -Compress | Add-Content -LiteralPath (Join-Path $out 'physical.jsonl') -Encoding utf8NoBOM
        }finally{$null=[GlassScreenReference]::DeleteObject($captured)}
    }finally{
        if($back -ne [IntPtr]::Zero){$null=[GlassScreenReference]::DestroyWindow($back)}
        $null=[GlassScreenReference]::DeleteObject($hb)
        $gray.Dispose()
    }
}
try{
    $null=[IO.Directory]::CreateDirectory($out)
    $null=[IO.Directory]::CreateDirectory($profilePath)
    if($Fresh){ [IO.File]::WriteAllText((Join-Path $profilePath 'PrismGlass.workspace-test'),$Mode) }
    $info=[Diagnostics.ProcessStartInfo]::new($exe)
    $info.UseShellExecute=$false
    $info.CreateNoWindow=$true
    $info.RedirectStandardOutput=$true
    $info.RedirectStandardError=$true
    $info.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS']='--remote-debugging-address=127.0.0.1 --remote-debugging-port=0'
    foreach($arg in '--monitor','internal','--data-dir',$profilePath){$info.ArgumentList.Add($arg)}
    if($SampleWallpaper){$info.ArgumentList.Add('--fixture-wallpaper')}
    if($Astro){$info.ArgumentList.Add('--astro')}
    Assert-FixtureIdle
    $timer=[Diagnostics.Stopwatch]::StartNew()
    $app=[Diagnostics.Process]::Start($info)
    $stdout=$app.StandardOutput.ReadToEndAsync()
    $stderr=$app.StandardError.ReadToEndAsync()
    $owner=Wait-ForState { [GlassScreenReference]::Owner($profilePath) } 'desktop owner'
    [uint32]$targetPid=0
    $null=[GlassScreenReference]::GetWindowThreadProcessId($owner,[ref]$targetPid)
    $dock=Wait-ForState {
        if((Find-View 'PrismGlassRustDesktopLayer' 'PrismGlass 正在开启桌面') -eq [IntPtr]::Zero){
            Find-View 'PrismGlassRustDesktopLayer' 'PrismGlass Dock'
        }
    } 'uncovered Dock'
    $display=[NativePresentationFixture]::GetMonitor($dock)
    if($display.Device -ne $internalDisplay){throw 'Launch did not target the active built-in display'}
    $area=$display.Bounds
    $screen=[GlassScreenReference+Rect]::new($area.Left,$area.Top,$area.Right-$area.Left,$area.Bottom-$area.Top)
    $start=$timer.ElapsedMilliseconds
    [NativePresentationFixture]::Command($owner,16)
    $devFile=Wait-ForState {
        Get-ChildItem -LiteralPath $profilePath -Recurse -File -Filter DevToolsActivePort -ErrorAction SilentlyContinue |
            Where-Object LastWriteTime -ge $app.StartTime | Select-Object -First 1
    } 'the private WebView2 test endpoint'
    $port=[int]([IO.File]::ReadAllLines($devFile.FullName)[0])
    if($port -le 0 -or $port -gt 65535){throw 'Invalid CDP port'}
    $window=Wait-ForState { [NativePresentationFixture]::Find($targetPid,'PrismGlassRustWorkspace','PrismGlass · 应用与设置',$Mode -ne 'Diagnostics') } 'the normal workbench window' 18
    $delay=$timer.ElapsedMilliseconds-$start
    $winDisplay=[NativePresentationFixture]::GetMonitor($window)
    if($winDisplay.Device -ne $display.Device){ throw 'Workspace is on the wrong monitor' }
    $initial=[GlassScreenReference]::Bounds($window)
    if($Mode -ne 'Diagnostics' -and (!$screen.Contains($initial) -or
        ($Fresh -and ($initial.Width -gt [math]::Ceiling(1000*$display.Dpi/96)+1 -or
                      $initial.Height -gt [math]::Ceiling(720*$display.Dpi/96)+1)))){
        throw "Unexpected initial workbench size $($initial.Width)x$($initial.Height) at $($display.Dpi) DPI"
    }
    Set-ReferenceBounds
    $rect=[GlassScreenReference]::Bounds($window)
    $capture=[ordered]@{mode=$Mode;exe=$exe;internal=$display.Device;dpi=$display.Dpi;hz=$display.Hz;screen=@($screen.Width,$screen.Height)
        initial=@($initial.Left,$initial.Top,$initial.Width,$initial.Height)
        frame=@($rect.Left,$rect.Top,$rect.Width,$rect.Height);afterDockMs=$start;afterSettingsCommandMs=$delay
        profile=$profilePath;astro=$Astro.IsPresent;sampleWallpaper=$SampleWallpaper.IsPresent;physical=$Physical.IsPresent
        matchedPhysicalSize=$MatchInstalled.IsPresent;concurrentInput=$InternalOnlyUnattended.IsPresent
    }
    if($ContinueCapture){
        foreach($key in 'internal','dpi','hz','screen','frame'){
            if(($lastCapture.$key -join ',') -ne ($capture.$key -join ',')){throw "Display changed at $key"}
        }
    }else{
        $capture | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $out 'native.json') -Encoding utf8NoBOM
    }
    if($Mode -eq 'Corners'){
        $fit=[WorkspaceInput]::new($window,$dock,$targetPid,$true)
        try{
            $idleGuard.Wait(400)
            Save-Physical $window 'native-window-resting.png'
            $fit.Fit($rect.Left,$rect.Top,($rect.Width-88),($rect.Height-72))
            $idleGuard.Wait(480)
            $resized=[GlassScreenReference]::Bounds($window)
            Save-Physical $window 'native-window-resized.png'
            $fit.Zoom($true)
            $idleGuard.Wait(680)
            $zoom=$fit.State()
            if(!$zoom[12]){throw 'Expected a maximized window'}
            @{x=$zoom[0];y=$zoom[1];w=$zoom[2];h=$zoom[3];dpi=$zoom[8];zoomed=$zoom[12]}|ConvertTo-Json | Set-Content -LiteralPath "$out/maximized.json"
            Save-Physical $window 'native-window-maximized.png'
            $fit.Zoom($false)
            $idleGuard.Wait(560)
            if(![GlassScreenReference]::Bounds($window).Equals($resized)){throw 'Restore geometry mismatch'}
            Save-Physical $window 'native-window-restored.png'
        }finally{$fit.Dispose()}
        return
    }
    $driver=[Diagnostics.ProcessStartInfo]::new((Get-Command node.exe -CommandType Application | Select-Object -First 1).Source)
    $driver.UseShellExecute=$false
    $driver.CreateNoWindow=$true
    $driver.RedirectStandardInput=$true
    $driver.RedirectStandardOutput=$true
    $driver.RedirectStandardError=$true
    if($ContinueCapture){$driver.Environment['PRISMGLASS_RESUME_CAPTURE']='1'}
    else{$null=$driver.Environment.Remove('PRISMGLASS_RESUME_CAPTURE')}
    foreach($arg in (Join-Path $PSScriptRoot 'WorkspaceControl.mjs'),$port,$Mode,$out,$profilePath){
        $driver.ArgumentList.Add([string]$arg)
    }
    $node=[Diagnostics.Process]::Start($driver)
    $driverError=$node.StandardError.ReadToEndAsync()
    while($null -ne ($line=$node.StandardOutput.ReadLine())){
        Assert-FixtureIdle
        $event=$line|ConvertFrom-Json
        $response='ok'
        switch($event.kind){
            'native' {
                if($Mode -notin 'Windows','Drag','Narrow'){throw 'Pointer fixture disabled'}
                if($InternalOnlyUnattended -and $event.action -notin 'state','fit','finish'){throw 'Physical input is disabled'}
                if(!$pointer){
                    $pointer=[WorkspaceInput]::new($window,$dock,$targetPid,[bool]$InternalOnlyUnattended)
                    # The physical gesture driver guards each pointer movement
                    # and accounts for its own SendInput timestamps.
                    if($Mode -in 'Windows','Drag'){$idleGuard.Dispose();$idleGuard=$null}
                }
                $bounds=[GlassScreenReference]::Bounds($window)
                $x=[int]$event.x
                $y=[int]$event.y
                if($event.action -in 'fit','hover','drag','activate'){
                    $desired=[GlassScreenReference+Rect]::new($x,$y,[Math]::Max(1,[int]$event.w),[Math]::Max(1,[int]$event.h))
                    if(!$screen.Contains($desired)){throw 'Input outside the built-in display'}
                }
                switch ($event.action) {
                    'fit' {$pointer.Fit($x,$y,[int]$event.w,[int]$event.h)}
                    'blur' {
                        if($blur -eq [IntPtr]::Zero){
                            # Keep the neutral focus target outside the client for its inactive photograph.
                            $margin=$bounds.Left-$screen.Left
                            if($margin -lt 16){throw 'No safe margin for a focus anchor'}
                            $strip=[GlassScreenReference+Rect]::new($screen.Left,$screen.Top,$margin-12,$screen.Height)
                            $blur=[GlassScreenReference]::FocusAnchor($strip)
                            if($blur -eq [IntPtr]::Zero){throw 'Focus anchor was not created'}
                            $null=Wait-ForState { [GlassScreenReference]::GetForegroundWindow() -eq $blur } 'fixture focus anchor' 3
                        }
                    }
                    'focus' {
                        if($blur -ne [IntPtr]::Zero){
                            $null=[GlassScreenReference]::DestroyWindow($blur)
                            $blur=[IntPtr]::Zero
                        }
                        $pointer.Focus()
                    }
                    'state' {}
                    'activate' {$pointer.ActivateAt($x,$y)}
                    'hover' {$pointer.Hover($x,$y)}
                    'down' {$pointer.Down()}
                    'drag' {$pointer.Drag($x,$y,[bool]$event.dock,[bool]$event.cancel,[int]$event.delay)}
                    'up' {$pointer.Up()}
                    'finish' {
                        $pointer.Dispose()
                        $pointer=$null
                        if(!$idleGuard){$idleGuard=[NativePresentationFixture+Driver]::new()}
                    }
                    default {throw 'Unknown native fixture input'}
                }
                if($pointer){$response=ConvertTo-Json -InputObject $pointer.State() -Compress}
            }
            'open' {
                if($event.id -notin 12,16){throw 'Invalid workspace command'}
                [NativePresentationFixture]::Command($owner,$event.id)
                $window=Wait-ForState {Find-View} 'the reopened workbench'
                Set-ReferenceBounds
            }
            'photo' {if($Physical){Save-Physical $window $event.name}}
            'media' {
                if($Mode -ne 'Lyrics'){throw 'Unexpected media request'}
                $view={Find-View 'PrismGlassRustDockLyrics' 'PrismGlass Dock 歌词'}
                switch($event.action){
                    'show' {
                        [NativePresentationFixture]::Command($owner,22)
                        $null=Wait-ForState {& $view} 'WebView Dock lyrics' 18
                    }
                    'ready' {
                        $null=Wait-ForState {(Find-View 'PrismGlassRustDesktopLayer' 'PrismGlass Dock') -eq [IntPtr]::Zero} 'Dock fully faded'
                        $null=Wait-ForState {& $view} 'visible lyrics'
                    }
                    'photo' {
                        if($Physical){
                            $surface=Wait-ForState {& $view} 'lyric surface'
                            Save-Physical $surface $event.name
                        }
                    }
                    'return' {
                        $null=Wait-ForState {(& $view) -eq [IntPtr]::Zero} 'hidden lyric overlay' 6
                        $null=Wait-ForState {Find-View 'PrismGlassRustDesktopLayer' 'PrismGlass Dock'} 'restored Dock' 6
                    }
                    'toggle' {[NativePresentationFixture]::Command($owner,22)}
                    default {throw 'Unrecognized media command'}
                }
            }
            'close' {
                [NativePresentationFixture]::CloseWindow($window)
                $null=Wait-ForState {(Find-View) -eq [IntPtr]::Zero} 'workbench dismissal'
            }
            'log' {Write-Output $event.line}
            default {throw "Unknown request $line"}
        }
        $node.StandardInput.WriteLine($response)
    }
    if(!$node.WaitForExit(5000)){throw 'Workspace test driver did not finish'}
    $diagnostic=$driverError.GetAwaiter().GetResult()
    if($node.ExitCode -ne 0){throw "Workspace $Mode failed. $diagnostic"}
    if($diagnostic){Write-Output $diagnostic}
}finally{
    if($pointer){
        try{$pointer.Dispose()}catch{Write-Warning 'The pointer moved. Keeping the current position.'}
    }
    if($idleGuard){$idleGuard.Dispose()}
    if($blur -ne [IntPtr]::Zero){$null=[GlassScreenReference]::DestroyWindow($blur)}
    if($node){
        if(!$node.HasExited){$node.Kill($true)}
        $node.Dispose()
    }
    if($app){
        if(!$app.HasExited -and $owner -ne [IntPtr]::Zero){[NativePresentationFixture]::CloseWindow($owner)}
        if(!$app.WaitForExit(10000)){$app.Kill($true)}
        $app.WaitForExit()
        [IO.File]::WriteAllText((Join-Path $out 'stdout.txt'),$stdout.GetAwaiter().GetResult())
        $errors=$stderr.GetAwaiter().GetResult()
        [IO.File]::WriteAllText((Join-Path $out 'stderr.txt'),$errors)
        if($errors){Write-Output $errors}
        $app.Dispose()
    }
    $null=[GlassScreenReference]::SetThreadDpiAwarenessContext($dpi)
}
