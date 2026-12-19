param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [ValidateRange(0,20)][int]$ColdStarts=10,
    [switch]$Daily,
    [switch]$Dual,
    [string]$ReenterProfile,
    [ValidateRange(5,600)][int]$IdleSeconds=12,
    [switch]$DualFixture,
    [switch]$SkipFilePicker,
    [switch]$Tools,
    [ValidateSet('Both','Sky','Astro')][string]$ToolTheme='Both',
    [switch]$InternalOnlyUnattended
)
$ErrorActionPreference='Stop'
if($Tools){
    if(!$PSBoundParameters.ContainsKey('ColdStarts')){$ColdStarts=0}
    if($Daily -or $Dual -or $DualFixture -or $ReenterProfile -or $ColdStarts){throw 'Run -Tools alone with a new private profile.'}
}elseif($PSBoundParameters.ContainsKey('ToolTheme')){throw '-ToolTheme requires -Tools.'}
if($InternalOnlyUnattended){
    if($Dual -or $DualFixture -or ($Daily -and !$SkipFilePicker) -or !($Tools -or $Daily -or $ColdStarts -or $ReenterProfile)){
        throw '-InternalOnlyUnattended only supports -Tools, -Daily -SkipFilePicker, cold starts and configured reentry on the internal display.'
    }
}
$entry=(Resolve-Path -LiteralPath $Executable).Path
$install=[IO.Path]::GetDirectoryName($entry)
$release=(Get-Content -Raw -LiteralPath (Join-Path $install 'manifest.json')|ConvertFrom-Json).release
$hostBinary=(Resolve-Path -LiteralPath (Join-Path $install ("versions/{0}-{1}/prismglass-desktop.exe" -f $release.version,$release.build))).Path
$out=[IO.Path]::GetFullPath($OutputDirectory);$work=[IO.Path]::GetFullPath($WorkDirectory)
$null=[IO.Directory]::CreateDirectory($out);$null=[IO.Directory]::CreateDirectory($work)
foreach($f in 'NativePresentationFixture.cs','GlassScreenReference.cs','DesktopAcceptanceWindows.cs','ComposedSidebars.cs'){Add-Type -Path (Join-Path $PSScriptRoot $f)}
Add-Type -AssemblyName System.Drawing.Common
if($Tools){[DesktopAcceptanceWindows]::RequireToolSample($hostBinary)}
$internalDisplay=[ComposedSidebars]::InternalDisplay()
if([string]::IsNullOrWhiteSpace($internalDisplay)){throw 'The internal display could not be identified.'}
# Even while the user is active the driver must verify host ownership and full
# panel containment. ClickAppCenter only posts messages to that Dock HWND.
$idleGuard=if($InternalOnlyUnattended){
    [NativePresentationFixture+Driver]::new($IdleSeconds,$internalDisplay,$true)
}else{
    [NativePresentationFixture+Driver]::new($IdleSeconds,$internalDisplay)
}
function Initialize-ToolSample($Path,$Theme){
    $widgets=Join-Path $Path 'widgets'
    $null=[IO.Directory]::CreateDirectory($widgets)
    @{theme=$Theme;liveGlassBackground=$false;stageManager=$false;hotkey=''} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Path 'appearance.json') -Encoding utf8NoBOM
    @{enabled=$false;hotkeys='off';clipboard=$false;topEdge=$false} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $Path 'shelf-preferences.json') -Encoding utf8NoBOM
    @{theme=$Theme;tasks=@(@{title='整理相册';done=$false},@{title='预约图书馆座位';done=$true})
      target='2030-01-01';target_title='新年';links=@(@{title='示例文档';url='https://example.invalid/guide'})} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $widgets 'widgets.json') -Encoding utf8NoBOM
    [IO.File]::WriteAllLines((Join-Path $widgets '随手记.txt'),[string[]]@('周末计划','去图书馆还书，沿湖散步。'))
    Add-Type -AssemblyName System.Windows.Forms
    $panel=[Windows.Forms.Screen]::AllScreens | Where-Object DeviceName -eq $internalDisplay
    if(!$panel){throw 'Internal screen not available'}
    $b=$panel.Bounds
    $canvas=[Drawing.Bitmap]::new($b.Width,$b.Height)
    try{
        $g=[Drawing.Graphics]::FromImage($canvas)
        try{
            $img=[Drawing.Image]::FromFile((Resolve-Path (Join-Path $PSScriptRoot '../../../src/LiquidDesktop/companion-web/companion-scene.jpg')).Path)
            try{
                $s=[Math]::Max($b.Width/[double]$img.Width,$b.Height/[double]$img.Height)
                $w=[int][Math]::Ceiling($img.Width*$s);$h=[int][Math]::Ceiling($img.Height*$s)
                $g.InterpolationMode=[Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $g.DrawImage($img,[Drawing.Rectangle]::new(($b.Width-$w)/2,($b.Height-$h)/2,$w,$h))
            }finally{$img.Dispose()}
        }finally{$g.Dispose()}
        $canvas.Save((Join-Path $Path 'sidebar-qa-scene.png'),[Drawing.Imaging.ImageFormat]::Png)
    }finally{$canvas.Dispose()}
}
function Start-Case([string]$Name,[bool]$Internal,[string]$Existing='',[string]$SampleTheme=''){
    if($InternalOnlyUnattended -and !$Internal){throw 'Concurrent input requires internal-only startup.'}
    $idleGuard.Guard()
    if([ComposedSidebars]::InternalDisplay() -ne $internalDisplay){throw 'Display topology changed'}
    $path=if($Existing){(Resolve-Path -LiteralPath $Existing).Path}else{Join-Path $work $Name}
    if(!$Existing -and (Test-Path -LiteralPath $path)){throw "Select a fresh profile: $Name"}
    if($Existing){
        $folder=Get-Item -LiteralPath $path
        if($folder.FullName -ne (Join-Path $work 'daily') -or ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
           (Get-Content -Raw -LiteralPath (Join-Path $path 'PrismGlass.physical-test')) -ne $hostBinary){
            throw 'Reentry requires the completed daily profile created by this test for this build.'
        }
    }
    if([GlassScreenReference]::Owner($path) -ne [IntPtr]::Zero){throw 'Test profile is already open'}
    $null=[IO.Directory]::CreateDirectory($path)
    $si=[Diagnostics.ProcessStartInfo]::new($entry);$si.UseShellExecute=$false;$si.CreateNoWindow=$true;$si.RedirectStandardOutput=$true;$si.RedirectStandardError=$true
    if($Internal){$si.ArgumentList.Add('--monitor');$si.ArgumentList.Add('internal')}
    elseif($DualFixture){$si.ArgumentList.Add('--fixture-wallpaper')}
    if($Tools){
        if(!$Internal -or $Existing -or !$Name.StartsWith('sidebar-qa-') -or $SampleTheme -cnotin 'Sky','Astro'){throw 'Invalid tool sample profile.'}
        Initialize-ToolSample $path $SampleTheme
        $si.ArgumentList.Add('--fixture-wallpaper');$si.Environment['PRISMGLASS_SIDEBAR_QA']='1'
    }
    $si.ArgumentList.Add('--data-dir');$si.ArgumentList.Add($path)
    $idleGuard.Guard()
    $sw=[Diagnostics.Stopwatch]::StartNew();$p=[Diagnostics.Process]::Start($si)
    @{path=$path;name=$Name;clock=$sw;process=$p;log=[GlassScreenReference+ProductLog]::new($p);err=$p.StandardError.ReadToEndAsync();owner=[IntPtr]::Zero;id=[uint32]0;internal=$Internal}
}
function Close-Case($c){
    if(!$c.process.HasExited){
        if(!$c.id){
            $c.owner=[GlassScreenReference]::Owner($c.path)
            if($c.owner -ne [IntPtr]::Zero){
                try{$c.id=[NativePresentationFixture]::HostProcess($c.owner,$c.process,$hostBinary)}
                catch{Write-Warning 'The host could not be verified. Closing only the test process tree.'}
            }
        }
        if($c.id){[NativePresentationFixture]::CloseOwned($c.owner,$c.id)}
        elseif(!$c.process.HasExited){$c.process.Kill($true)}
    }
    if(!$c.process.WaitForExit(8000)){$c.process.Kill($true)}
    $c.process.WaitForExit()
    [IO.File]::WriteAllText((Join-Path $c.path 'qa-stdout.txt'),$c.log.ToString())
    [IO.File]::WriteAllText((Join-Path $c.path 'qa-stderr.txt'),$c.err.GetAwaiter().GetResult())
    $c.process.Dispose()
}
function Wait-Case($c,[scriptblock]$Probe,[string]$Purpose,[int]$Seconds=16){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        $idleGuard.Guard()
        $v=& $Probe
        if($v -and ($v -isnot [IntPtr] -or $v -ne [IntPtr]::Zero)){return $v}
        if($c.process.HasExited){throw "$($c.name): host exited waiting for $Purpose"}
        Start-Sleep -Milliseconds 12
    }while($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw "$($c.name): timed out waiting for $Purpose"
}
function Host-Owner($c){
    $c.owner=Wait-Case $c { [GlassScreenReference]::Owner($c.path) } 'native owner'
    $c.id=[NativePresentationFixture]::HostProcess($c.owner,$c.process,$hostBinary)
}
function Find-Owned($c,[string]$Cls,[string]$Title){
    $w=[NativePresentationFixture]::Find($c.id,$Cls,$Title,$true)
    if($w -ne [IntPtr]::Zero){$idleGuard.CheckWindow($w,$c.id,$c.internal)}
    $w
}
function Command($c,[int]$Id){$idleGuard.Send($c.owner,$c.id,$Id,$false)}
function Measure-FirstMask($c){
    $mask=Wait-Case $c { [DesktopAcceptanceWindows]::InitialMask($hostBinary) } 'a physically hit-testable opening cover'
    [uint32]$maskPid=0
    $null=[GlassScreenReference]::GetWindowThreadProcessId($mask,[ref]$maskPid)
    $idleGuard.CheckWindow($mask,$maskPid,$true)
    if([GlassScreenReference]::DwmFlush() -lt 0){throw 'Opening frame was not presented'}
    $first=$c.clock.Elapsed.TotalMilliseconds
    Host-Owner $c
    if($maskPid -ne $c.id){throw 'Opening cover belongs to another host'}
    $first
}
function Write-Evidence($Object,[string]$Name){$Object|ConvertTo-Json -Depth 12|Set-Content -LiteralPath (Join-Path $out $Name) -Encoding utf8NoBOM}
function Product-Picture($window,[string]$Name,[switch]$PhysicalRequired){
    # A newly shown native window can receive a per-monitor DPI resize and a queued paint.
    # Wait for the actual visible geometry and content before measuring it.
    $idleGuard.Wait(260)
    $idleGuard.CheckWindow($window,$c.id,$true)
    $prev=[GlassScreenReference]::Bounds($window)
    for($i=0;$i -lt 6;$i++){
        $idleGuard.Wait(60)
        $now=[GlassScreenReference]::Bounds($window)
        if($prev.Equals($now)){break};$prev=$now
    }
    $mon=[NativePresentationFixture]::GetMonitor($window);$b=$mon.Bounds
    $screen=[GlassScreenReference+Rect]::new($b.Left,$b.Top,$b.Right-$b.Left,$b.Bottom-$b.Top)
    $r=[GlassScreenReference]::Bounds($window)
    if(!$screen.Contains($r)){throw "Target $Name crossed screen boundaries"}
    $solid=[Drawing.Bitmap]::new($r.Width,$r.Height);$g=[Drawing.Graphics]::FromImage($solid)
    $g.Clear([Drawing.Color]::FromArgb(92,92,92));$g.Dispose();$hb=$solid.GetHbitmap();$matte=[IntPtr]::Zero
    try {
        $matte=[GlassScreenReference]::Matte($r,$hb)
        $path='physical DWM screen, guarded neutral backdrop'
        for($attempt=0;$attempt -lt 6;$attempt++){
            $idleGuard.CheckWindow($window,$c.id,$true)
            if($attempt % 2){[GlassScreenReference]::BackSingle($matte,$window)}
            else{[GlassScreenReference]::Stack($matte,[IntPtr[]]@($window))}
            $idleGuard.Wait(70)
            if([GlassScreenReference]::DwmFlush() -lt 0){throw 'DWM presentation failed'}
            $idleGuard.CheckWindow($window,$c.id,$true)
            if(![GlassScreenReference]::Bounds($window).Equals($r)){throw "The native window moved during its physical capture: $Name"}
            try{$capture=[GlassScreenReference]::PhysicalBitmap($matte,$window,$r);break}catch{
                if($attempt -lt 5){continue}
                if($PhysicalRequired){throw}
                $path='PrintWindow(PW_RENDERFULLCONTENT) restricted to owned native window; '+$_.Exception.GetBaseException().Message
                $capture=[GlassScreenReference]::OwnedWindowBitmap($window,$c.id)
            }
        }
        try{
            $idleGuard.CheckWindow($window,$c.id,$true)
            if(![GlassScreenReference]::Bounds($window).Equals($r)){throw "Window moved during capture: $Name"}
            $img=[Drawing.Bitmap]::FromHbitmap($capture)
            try{$img.Save((Join-Path $out $Name),[Drawing.Imaging.ImageFormat]::Png)}finally{$img.Dispose()}
        }finally{$null=[GlassScreenReference]::DeleteObject($capture)}
        [ordered]@{monitor=$mon.Device;bounds=@($r.Left,$r.Top,$r.Width,$r.Height);image=$Name;capture=$path}
    }finally{if($matte -ne [IntPtr]::Zero){$null=[GlassScreenReference]::DestroyWindow($matte)};$null=[GlassScreenReference]::DeleteObject($hb);$solid.Dispose()}
}
function Get-WeatherObservation($weather){
    $idleGuard.CheckWindow($weather,$c.id,$true)
    $summary=[DesktopAcceptanceWindows]::OwnedControlText($weather,5,$c.id)
    $state=switch -Regex ($summary){
        '刚取回的较早样本' {'aged';break}
        '刚更新' {'fresh';break}
        '来自本机缓存' {'cached';break}
        '缓存已过期' {'expired';break}
        '暂无天气数据' {'unavailable';break}
        '尚未选择城市' {'empty';break}
        default {'unknown'}
    }
    $result=[ordered]@{state=$state;microsoft=($summary -match '来源 微软天气');sameDay=$null;observedAt=$null;fetchedAt=$null}
    $stamp='(\d{4}-\d\d-\d\d \d\d:\d\d [+-]\d\d:\d\d)'
    if($summary -match "数据 $stamp\s+抓取 $stamp"){
        $result.observedAt=$Matches[1];$result.fetchedAt=$Matches[2]
        $sample=[DateTimeOffset]::ParseExact($result.observedAt,'yyyy-MM-dd HH:mm zzz',[Globalization.CultureInfo]::InvariantCulture)
        $result.sameDay=($sample.Date -eq [DateTimeOffset]::Now.ToOffset($sample.Offset).Date)
    }
    $result
}
function Invoke-ToolCapture([string]$Theme){
    $prefix='tools-'+$Theme.ToLowerInvariant()
    if(Get-ChildItem -LiteralPath $out -File -Filter "$prefix*"){throw "Select a fresh output directory for $prefix."}
    $personal='PrismGlassPersonalTools';$widget='PrismGlassNativeWidget';$weatherClass='PrismGlassRustWeather'
    $cases=@(
        @{key='notes';cmd=515;cls=$personal;caption='PrismGlass 个人工具';button='保存随手记'},
        @{key='tasks';cmd=516;cls=$personal;caption='PrismGlass 个人工具';button='添加事项'},
        @{key='countdown';cmd=517;cls=$personal;caption='PrismGlass 个人工具';button='保存倒数日'},
        @{key='links';cmd=518;cls=$personal;caption='PrismGlass 个人工具';button='添加链接'},
        @{key='garden';cmd=511;cls=$personal;caption='PrismGlass 个人工具';button='浇水 · 1 滴'},
        @{key='widgets';cmd=7;cls=$widget;caption='PrismGlass 桌面组件';ids=200..205},
        @{key='focus';cmd=505;cls=$widget;caption='PrismGlass 专注时刻'},
        @{key='hourglass';cmd=506;cls=$widget;caption='PrismGlass 专注沙漏'},
        @{key='moon';cmd=512;cls=$widget;caption='PrismGlass 月相'},
        @{key='calendar';cmd=513;cls=$widget;caption='PrismGlass 日历'},
        @{key='dock-offset';cmd=15;cls='#32770';caption='Dock 边距';ids=@(1,2,1001)},
        @{key='glass';cmd=411;cls='#32770';caption='调整玻璃材质';ids=@(1,2)+(1100..1106);label='边缘宽度'},
        @{key='colors';cmd=419;cls='#32770';caption='调整玻璃材质';ids=@(1,2)+(1100..1110);label='红色分量'},
        @{key='light';cmd=422;cls='#32770';caption='调整玻璃材质';ids=@(1,2)+(1100..1110);label='折射率'},
        @{key='weather-empty';cmd=6;cls=$weatherClass;caption='PrismGlass'}
    )
    $report=[ordered]@{
        launcher=$entry;host=$hostBinary;version=$release.version;build=$release.build;theme=$Theme
        monitor=$internalDisplay;scene='companion-scene.jpg';complete=$false;expected=$cases.Count+1;captures=[ordered]@{}
        skipped=[ordered]@{
            backlight='Opens a hardware read request immediately.'
            stage='Enumerates other windows and can render their thumbnails.'
            captureAndShelf='Desktop pixels, clipboard and OS file pickers are excluded.'
            appsAndSettings='Separate workspace test. Avoid app scans, shortcuts and external settings.'
            integrations='No personal files, quota, media, device or external service cards.'
            forecasts='Local city search only. Live forecast in Daily, offline cache in isolated tests.'
        }
    }
    $c=Start-Case ('sidebar-qa-'+$prefix+'-'+[guid]::NewGuid().ToString('N')) $true -SampleTheme $Theme
    try{
        Host-Owner $c
        foreach($marker in 'sidebar-qa-ready.txt','sidebar-qa-no-app-scan.txt'){
            $file=Join-Path $c.path $marker
            $null=Wait-Case $c { [IO.File]::Exists($file) -and [IO.File]::ReadAllText($file) -ceq '1' } $marker
        }
        $null=Wait-Case $c { if((Find-Owned $c $layer 'PrismGlass 正在开启桌面') -eq [IntPtr]::Zero){Find-Owned $c $layer 'PrismGlass Dock'} } 'the uncovered sample Dock'
        Write-Evidence $report "$prefix.json"
        foreach($item in $cases){
            Command $c $item.cmd
            $window=Wait-Case $c { Find-Owned $c $item.cls $item.caption } $item.key
            $null=Wait-Case $c {
                $idleGuard.CheckWindow($window,$c.id,$true)
                if($item.button -and [DesktopAcceptanceWindows]::OwnedControlText($window,1010,$c.id) -cne $item.button){return $false}
                if($item.ids -and [DesktopAcceptanceWindows]::VisibleControlIds($window,[int[]]$item.ids).Length -ne $item.ids.Count){return $false}
                if($item.label -and [DesktopAcceptanceWindows]::StaticLabels($window) -notmatch $item.label){return $false}
                if($item.cls -eq $weatherClass -and (Get-WeatherObservation $window).state -ne 'empty'){return $false}
                $true
            } "$($item.key) content"
            $record=Product-Picture $window ("$prefix-"+$item.key+'.png') -PhysicalRequired
            $record['command']=$item.cmd
            if($item.button){$record['primary']=[DesktopAcceptanceWindows]::OwnedControlText($window,1010,$c.id)}
            if($item.ids){$record['visibleControlIds']=[DesktopAcceptanceWindows]::VisibleControlIds($window,[int[]]$item.ids)}
            if($item.label){$record['labels']=[DesktopAcceptanceWindows]::StaticLabels($window)}
            $report.captures[$item.key]=$record
            if($item.cls -eq $weatherClass){
                $record['reading']=Get-WeatherObservation $window
                $edit=[DesktopAcceptanceWindows]::FirstChild($window,'Edit')
                $idleGuard.CheckWindow($edit,$c.id,$true)
                [DesktopAcceptanceWindows]::SetText($edit,'南昌')
                # This bundled city has an offline match. Never send Apply or Refresh.
                $idleGuard.Send($window,$c.id,2,$true)
                $null=Wait-Case $c {
                    $idleGuard.CheckWindow($window,$c.id,$true)
                    [DesktopAcceptanceWindows]::OwnedControlText($window,6,$c.id) -eq '请选择城市' -and
                        [DesktopAcceptanceWindows]::ListSelected([DesktopAcceptanceWindows]::FirstChild($window,'ListBox'))
                } 'local Nanchang candidate'
                $results=Product-Picture $window "$prefix-weather-results.png" -PhysicalRequired
                $results['reading']=Get-WeatherObservation $window
                if($results.reading.state -ne 'empty' -or [IO.File]::Exists((Join-Path $c.path 'weather-location.json'))){throw 'The city search changed the empty weather profile.'}
                $report.captures['weather-results']=$results
            }
            if($item.cls -eq '#32770'){$idleGuard.Send($window,$c.id,2,$true)}
            else{[NativePresentationFixture]::CloseOwned($window,$c.id)}
            $null=Wait-Case $c { (Find-Owned $c $item.cls $item.caption) -eq [IntPtr]::Zero } "$($item.key) close"
            Write-Evidence $report "$prefix.json"
        }
        $report.complete=($report.captures.Count -eq $report.expected)
        Write-Evidence $report "$prefix.json"
    }finally{
        try{
            if($c.id -and !$c.process.HasExited){
                $modal=[NativePresentationFixture]::Find($c.id,'#32770','',$true)
                if($modal -ne [IntPtr]::Zero){[NativePresentationFixture]::CloseOwned($modal,$c.id)}
            }
        }finally{Close-Case $c}
    }
}
$layer='PrismGlassRustDesktopLayer'
try{
    if($Tools){
        foreach($theme in 'Sky','Astro'){
            if($ToolTheme -eq 'Both' -or $ToolTheme -eq $theme){Invoke-ToolCapture $theme}
        }
    }
    if($ColdStarts){
        $rounds=@()
        foreach($i in 1..$ColdStarts){
            $c=Start-Case ('cold-'+$i) $true
            try {
                $first=Measure-FirstMask $c
                $dock=Wait-Case $c {
                    if((Find-Owned $c $layer 'PrismGlass 正在开启桌面') -eq [IntPtr]::Zero){ Find-Owned $c $layer 'PrismGlass Dock' }
                } 'first uncovered Dock'
                $present=$c.clock.Elapsed.TotalMilliseconds
                $null=Wait-Case $c { $idleGuard.CheckWindow($dock,$c.id,$true);[DesktopAcceptanceWindows]::ClickAppCenter($dock) } 'native screen hit on the first Dock icon'
                $input=$c.clock.Elapsed.TotalMilliseconds
                $app=Wait-Case $c { Find-Owned $c 'PrismGlassRustWorkspace' 'PrismGlass · 应用与设置' } 'the first painted application centre frame opened by Dock'
                if([GlassScreenReference]::DwmFlush() -lt 0){throw 'Application frame was not presented'}
                $idleGuard.CheckWindow($app,$c.id,$true)
                $usable=$c.clock.Elapsed.TotalMilliseconds
                $mon=[NativePresentationFixture]::GetMonitor($dock)
                if([NativePresentationFixture]::GetMonitor($app).Device -ne $mon.Device){throw 'The native click opened a window on a different display.'}
                $rounds+= [ordered]@{run=$i;monitor=$mon.Device;dpi=$mon.Dpi;hz=$mon.Hz;maskMs=[math]::Round($first,1);uncoveredDockMs=[math]::Round($present,1);nativeClickMs=[math]::Round($input,1);appVisibleMs=[math]::Round($usable,1)}
            }finally{Close-Case $c}
            Write-Evidence $rounds 'cold-runs.json'
        }
        $summary=[ordered]@{}
        foreach($field in 'maskMs','uncoveredDockMs','nativeClickMs','appVisibleMs'){
            $values=@($rounds|ForEach-Object { $_[$field] }|Sort-Object)
            $summary[$field]=[ordered]@{p50=$values[[math]::Ceiling($values.Count*.50)-1];p95=$values[[math]::Ceiling($values.Count*.95)-1];min=$values[0];max=$values[-1]}
        }
        Write-Evidence ([ordered]@{runs=$ColdStarts;entry=$entry;host=$hostBinary;definition='Each sample starts a distinct process with an empty application profile. Wall clock starts before launching the stable entry, includes launcher and preinitialisation. Mask is an owned full-screen cover confirmed by physical hit plus DwmFlush. Native click uses posted pointer messages only after WindowFromPoint returns the Dock. Final point observes the real application centre. Windows file caches were not purged.';nearestRank=$summary}) 'cold-summary.json'
    }
    if($Daily){
        $c=Start-Case 'daily' $true;$observations=[ordered]@{verificationBuild=[ordered]@{version=$release.version;build=$release.build;launcher=$entry;host=$hostBinary}}
        try {
            Host-Owner $c
            $dock=Wait-Case $c { Find-Owned $c $layer 'PrismGlass Dock' } 'Dock on internal screen'
            $null=Wait-Case $c { (Find-Owned $c $layer 'PrismGlass 正在开启桌面') -eq [IntPtr]::Zero } 'opening handoff'
            foreach($item in @(
                @{key='settings';cmd=16;cls='PrismGlassRustWorkspace';caption='PrismGlass · 应用与设置';ids=@()},
                @{key='apps';cmd=12;cls='PrismGlassRustWorkspace';caption='PrismGlass · 应用与设置';ids=@()},
                @{key='widgets';cmd=7;cls='PrismGlassNativeWidget';caption='PrismGlass 桌面组件';ids=@(200,201,202,203,204,205)},
                @{key='notes';cmd=515;cls='PrismGlassPersonalTools';caption='PrismGlass';ids=@()},
                @{key='shelf';cmd=5;cls='PrismGlassScreenshotShelf';caption='PrismGlass 截图晾绳';ids=@(100,101,102,103,104)}
            )){
                Command $c $item.cmd
                $window=Wait-Case $c { Find-Owned $c $item.cls $item.caption } $item.key
                # TestWorkspace -Mode Narrow checks the live 130% DOM in both
                # themes. Test actual product frames here, including WebView2.
                $record=Product-Picture $window ($item.key+'.png') -PhysicalRequired
                if($item.ids.Count){$record['visibleControlIds']=[DesktopAcceptanceWindows]::VisibleControlIds($window,[int[]]$item.ids)}
                if($item.key -eq 'notes'){
                    $note='PrismGlass 本轮随手记 · UTF-8 123'
                    $edit=[DesktopAcceptanceWindows]::FirstChild($window,'Edit')
                    $idleGuard.CheckWindow($edit,$c.id,$true)
                    [DesktopAcceptanceWindows]::SetText($edit,$note)
                    $idleGuard.Send($window,$c.id,1010,$true)
                    $saved=Wait-Case $c { Get-ChildItem -Path $c.path -Recurse -File -Filter '随手记.txt' | Where-Object { [IO.File]::ReadAllText($_.FullName) -eq $note } | Select-Object -First 1 } 'saved private test note'
                    [NativePresentationFixture]::CloseOwned($window,$c.id)
                    $null=Wait-Case $c { (Find-Owned $c $item.cls $item.caption) -eq [IntPtr]::Zero } 'notes closed'
                    Command $c $item.cmd
                    $window=Wait-Case $c { Find-Owned $c $item.cls $item.caption } 'notes reopened'
                    $edit=[DesktopAcceptanceWindows]::FirstChild($window,'Edit')
                    $null=Wait-Case $c { [DesktopAcceptanceWindows]::FieldText($edit) -eq $note } 'the previously saved note in the reopened editor'
                    $record['savedAndReopened']=$true
                }
                if($item.key -eq 'shelf' -and $SkipFilePicker){$record['filePicker']='skipped'}
                if($item.key -eq 'shelf' -and !$SkipFilePicker){
                    $sample=Join-Path $c.path 'qa-image.png';$test=[Drawing.Bitmap]::new(96,64);$g=[Drawing.Graphics]::FromImage($test)
                    try{$g.Clear([Drawing.Color]::CadetBlue);$g.FillRectangle([Drawing.Brushes]::Gold,27,13,31,37);$test.Save($sample,[Drawing.Imaging.ImageFormat]::Png)}finally{$g.Dispose();$test.Dispose()}
                    $idleGuard.Send($window,$c.id,102,$true)
                    $file=Wait-Case $c { Find-Owned $c '#32770' '' } 'PNG import file chooser'
                    $null=Wait-Case $c { $idleGuard.CheckWindow($file,$c.id,$true);[DesktopAcceptanceWindows]::AcceptFile($file,$sample) } 'test PNG path'
                    $null=Wait-Case $c { [DesktopAcceptanceWindows]::VisibleControlIds($window,[int[]]@(116)).Count -eq 1 } 'the edit and save toolbar'
                    $idleGuard.Send($window,$c.id,116,$true)
                    $saved=Wait-Case $c { Get-ChildItem -Path (Join-Path $c.path 'shelf') -Recurse -File -Filter '*.png' -ErrorAction SilentlyContinue | Select-Object -First 1 } 'saved shelf card'
                    $img=[Drawing.Bitmap]::new($saved.FullName)
                    try{if($img.Width -ne 96 -or $img.Height -ne 64 -or $img.GetPixel(35,21).ToArgb() -ne [Drawing.Color]::Gold.ToArgb()){throw 'Saved card differs from the imported test image.'};$record['importedSavedPNG']='96x64, known test pixels verified'}finally{$img.Dispose()}
                }
                $observations[$item.key]=$record
                [NativePresentationFixture]::CloseOwned($window,$c.id)
                $null=Wait-Case $c { (Find-Owned $c $item.cls $item.caption) -eq [IntPtr]::Zero } 'the tested panel to close'
                Write-Evidence $observations 'daily.json'
            }
            Command $c 6
            $weather=Wait-Case $c { Find-Owned $c 'PrismGlassRustWeather' 'PrismGlass' } 'weather panel'
            $edit=[DesktopAcceptanceWindows]::FirstChild($weather,'Edit')
            $idleGuard.CheckWindow($edit,$c.id,$true)
            [DesktopAcceptanceWindows]::SetText($edit,'南昌')
            $observations['weatherSearch']=Product-Picture $weather 'weather-search.png' -PhysicalRequired
            $idleGuard.Send($weather,$c.id,2,$true)
            $null=Wait-Case $c { [DesktopAcceptanceWindows]::ListSelected([DesktopAcceptanceWindows]::FirstChild($weather,'ListBox')) } 'selected Nanchang weather search result'
            $observations['weatherResults']=Product-Picture $weather 'weather-results.png' -PhysicalRequired
            $idleGuard.Send($weather,$c.id,3,$true)
            $timer=[Diagnostics.Stopwatch]::StartNew()
            do {$idleGuard.Wait(140);$idleGuard.CheckWindow($weather,$c.id,$true);$status=[DesktopAcceptanceWindows]::StaticLabels($weather)} while ($status -notmatch '来源|暂不可用|网络|离线' -and $timer.Elapsed.TotalSeconds -lt 22)
            $sky=Product-Picture $weather 'weather-sky.png' -PhysicalRequired;$sky['labels']=[DesktopAcceptanceWindows]::StaticLabels($weather);$sky['reading']=Get-WeatherObservation $weather;$observations['weatherSky']=$sky
            [NativePresentationFixture]::CloseOwned($weather,$c.id);$null=Wait-Case $c { (Find-Owned $c 'PrismGlassRustWeather' 'PrismGlass') -eq [IntPtr]::Zero } 'weather close'
            Command $c 541
            $null=Wait-Case $c { $file=Join-Path $c.path 'appearance.json';(Test-Path -LiteralPath $file) -and (Get-Content -Raw -LiteralPath $file|ConvertFrom-Json).theme -eq 'Astro' } 'isolated Astro theme'
            Command $c 6
            $weather=Wait-Case $c { Find-Owned $c 'PrismGlassRustWeather' 'PrismGlass' } 'weather in Astro'
            $idleGuard.Wait(270)
            $astro=Product-Picture $weather 'weather-astro.png' -PhysicalRequired;$astro['labels']=[DesktopAcceptanceWindows]::StaticLabels($weather);$astro['reading']=Get-WeatherObservation $weather;$observations['weatherAstro']=$astro
            [NativePresentationFixture]::CloseOwned($weather,$c.id);Command $c 2
            $null=Wait-Case $c { $w=Find-Owned $c $layer 'PrismGlass Dock';if($w -ne [IntPtr]::Zero){$r=[GlassScreenReference]::Bounds($w);$r.Height -gt $r.Width} } 'stored left-side Dock layout'
            Write-Evidence $observations 'daily.json'
            [IO.File]::WriteAllText((Join-Path $c.path 'PrismGlass.physical-test'),$hostBinary)
        }finally{Close-Case $c}
    }
    if($ReenterProfile){
        $samples=@()
        foreach($i in 1..3){
            $c=Start-Case ("configured-"+$i) $true $ReenterProfile
            try{
                $first=Measure-FirstMask $c
                $dock=Wait-Case $c {if((Find-Owned $c $layer 'PrismGlass 正在开启桌面') -eq [IntPtr]::Zero){Find-Owned $c $layer 'PrismGlass Dock'}} 'the configured Dock'
                $shown=$c.clock.Elapsed.TotalMilliseconds;$r=[GlassScreenReference]::Bounds($dock);$m=[NativePresentationFixture]::GetMonitor($dock)
                if($r.Height -le $r.Width -or $r.Left -gt ($m.Bounds.Left+$m.Bounds.Right)/2){throw 'The configured left Dock was not restored.'}
                $null=Wait-Case $c {$idleGuard.CheckWindow($dock,$c.id,$true);[DesktopAcceptanceWindows]::ClickAppCenter($dock)} 'first icon of the configured left Dock';$clicked=$c.clock.Elapsed.TotalMilliseconds
                $app=Wait-Case $c { Find-Owned $c 'PrismGlassRustWorkspace' 'PrismGlass · 应用与设置' } 'application centre in the restored session'
                if([GlassScreenReference]::DwmFlush() -lt 0){throw 'Application frame was not presented'}
                $idleGuard.CheckWindow($app,$c.id,$true)
                $samples+=[ordered]@{run=$i;monitor=$m.Device;edge='left';theme=(Get-Content -Raw -LiteralPath (Join-Path $c.path 'appearance.json')|ConvertFrom-Json).theme;
                    maskMs=[math]::Round($first,1);uncoveredDockMs=[math]::Round($shown,1);nativeClickMs=[math]::Round($clicked,1);appVisibleMs=[math]::Round($c.clock.Elapsed.TotalMilliseconds,1)}
            }finally{Close-Case $c}
        }
        Write-Evidence $samples 'configured-reentry.json'
    }
    if($Dual -or $DualFixture){
        $shellBefore=[DesktopAcceptanceWindows]::ShellVisibility()
        $c=Start-Case 'extended' $false
        try {
            Host-Owner $c
            $null=Wait-Case $c { $w=[DesktopAcceptanceWindows]::Owned($c.id,$layer,'PrismGlass Dock');$w.Count -eq 2 -and [DesktopAcceptanceWindows]::Owned($c.id,$layer,'PrismGlass 正在开启桌面').Count -eq 0 } 'both physical Dock windows'
            $screens=@()
            foreach($dock in [DesktopAcceptanceWindows]::Owned($c.id,$layer,'PrismGlass Dock')){
                $idleGuard.CheckWindow($dock,$c.id,$false)
                $m=[NativePresentationFixture]::GetMonitor($dock);$b=$m.Bounds;$area=[GlassScreenReference+Rect]::new($b.Left,$b.Top,$b.Right-$b.Left,$b.Bottom-$b.Top)
                $windows=[ordered]@{}
                foreach($pair in ([ordered]@{dock='PrismGlass Dock';top='PrismGlass 顶栏';left='PrismGlass 左侧栏';right='PrismGlass 右侧栏'}).GetEnumerator()){
                    $idleGuard.Guard()
                    $hits=@([DesktopAcceptanceWindows]::Owned($c.id,$layer,$pair.Value)|Where-Object {[NativePresentationFixture]::GetMonitor($_).Device -eq $m.Device})
                    $windows[$pair.Key]=$hits.Count
                }
                # Fixture wallpaper bypasses sync_explorer and live wallpaper collection.
                # Record geometry only. Do not take thumbnails or store device paths.
                if($DualFixture){
                    if($windows.Values.Where({$_ -ne 1}).Count){throw 'Missing or duplicate display layers'}
                    $screens+= [ordered]@{screen=$m.Device;bounds=@($b.Left,$b.Top,$b.Right,$b.Bottom);dpi=$m.Dpi;hz=$m.Hz;windows=$windows}
                    continue
                }
                $id=[GlassScreenReference]::DisplayPath($m.Device);$message="Display wallpaper snapshot ready · $id"
                $null=Wait-Case $c { $c.log.Count($message) -ge 1 } "wallpaper frame on $($m.Device)"
                $player=[GlassScreenReference]::WallpaperPlayer($area)
                $idleGuard.Guard()
                $frame=[GlassScreenReference]::WallpaperBitmap($player,$area)
                try{$idleGuard.Guard();$img=[Drawing.Bitmap]::FromHbitmap($frame)
                    try{$preview=$img.GetThumbnailImage(200,[int](200*$img.Height/$img.Width),$null,[IntPtr]::Zero);try{$filename='wallpaper-'+$m.Device.Replace('\','').Replace('.','')+'.png';$preview.Save((Join-Path $out $filename),[Drawing.Imaging.ImageFormat]::Png)}finally{$preview.Dispose()}}finally{$img.Dispose()}
                }finally{$null=[GlassScreenReference]::DeleteObject($frame)}
                $screens+= [ordered]@{screen=$m.Device;interface=$id;bounds=@($b.Left,$b.Top,$b.Right,$b.Bottom);dpi=$m.Dpi;hz=$m.Hz;windows=$windows;sourceHwnd=$player.ToInt64();sourceReference=$filename;snapshotCount=$c.log.Count($message)}
            }
            if($screens.Count -ne 2 -or $screens[0].screen -eq $screens[1].screen -or $internalDisplay -notin $screens.screen){throw 'Expected the independent internal panel and one extended display'}
            if(!$DualFixture -and $screens[0].sourceHwnd -eq $screens[1].sourceHwnd){throw 'Both display references resolved to the same player.'}
            $idleGuard.Guard()
        }finally{Close-Case $c}
        $shellAfter=[DesktopAcceptanceWindows]::ShellVisibility()
        Write-Evidence ([ordered]@{version=$release.version;build=$release.build;launcher=$entry;host=$hostBinary;fixtureWallpaper=[bool]$DualFixture;screens=$screens;shellBefore=$shellBefore;shellAfter=$shellAfter;restored=$shellBefore -eq $shellAfter}) 'extended.json'
        if($shellBefore -ne $shellAfter){throw 'Shell visibility has not returned to its pre-launch state.'}
    }
}finally{$idleGuard.Dispose()}
