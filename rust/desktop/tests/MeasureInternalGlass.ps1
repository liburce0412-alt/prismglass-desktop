param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [string]$SharedWallpaper,
    [string]$BaselineDirectory,
    [switch]$CheckRefresh,
    [ValidateRange(5,600)][int]$IdleSeconds=12,
    [switch]$MetricsOnly,
    [ValidateSet('Sky','Astro')][string]$FixtureTheme='Sky',
    [switch]$InternalOnlyUnattended
)
$ErrorActionPreference = 'Stop'
if($InternalOnlyUnattended -and !$MetricsOnly){throw 'InternalOnlyUnattended requires MetricsOnly. Live wallpaper comparison takes foreground focus.'}
$entry = (Resolve-Path -LiteralPath $Executable).Path
$hostBinary=$entry
if([IO.Path]::GetFileName($entry) -eq 'prismglass-desktop-launcher.exe'){
    $install=Split-Path -Parent $entry
    $release=(Get-Content -Raw -LiteralPath (Join-Path $install 'manifest.json')|ConvertFrom-Json).release
    $hostBinary=(Resolve-Path -LiteralPath (Join-Path $install ("versions/{0}-{1}/prismglass-desktop.exe" -f $release.version,$release.build))).Path
}
$out = [IO.Path]::GetFullPath($OutputDirectory)
$work = [IO.Path]::GetFullPath($WorkDirectory)
if($MetricsOnly -and ($CheckRefresh -or $BaselineDirectory -or $SharedWallpaper)){throw 'MetricsOnly uses a generated scene without live wallpaper references or refresh.'}
if(!$MetricsOnly -and !$SharedWallpaper){throw 'Provide SharedWallpaper for a live wallpaper comparison.'}
if(!$MetricsOnly -and $PSBoundParameters.ContainsKey('FixtureTheme')){throw 'FixtureTheme requires MetricsOnly.'}
$baseline=if ($BaselineDirectory) { (Resolve-Path -LiteralPath $BaselineDirectory).Path }
$oldMeasurements=if ($baseline) { Get-Content -Raw -LiteralPath (Join-Path $baseline 'measurement.json') | ConvertFrom-Json }
$profile = if($MetricsOnly){Join-Path $work ('sidebar-qa-'+[guid]::NewGuid().ToString('N'))}else{Join-Path $work 'profile'}
$shared = if($MetricsOnly){Join-Path $profile 'sidebar-qa-scene.png'}else{[IO.Path]::GetFullPath($SharedWallpaper)}
if (Test-Path -LiteralPath $profile) { throw 'Use an empty work directory for each run.' }
$null = [IO.Directory]::CreateDirectory($out)
$null = [IO.Directory]::CreateDirectory($profile)
Add-Type -AssemblyName System.Drawing.Common
Add-Type -Path (Join-Path $PSScriptRoot 'GlassScreenReference.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'NativePresentationFixture.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'ComposedSidebars.cs')
function Write-GlassSample {
    Add-Type -AssemblyName System.Windows.Forms
    $panel=[Windows.Forms.Screen]::AllScreens | Where-Object DeviceName -eq $internalDisplay
    if(!$panel){throw 'Internal display is unavailable'}
    $canvas=[Drawing.Bitmap]::new($panel.Bounds.Width,$panel.Bounds.Height)
    $g=[Drawing.Graphics]::FromImage($canvas)
    $stripe=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(126,172,217,205))
    try{
        $g.Clear([Drawing.Color]::FromArgb(51,84,139))
        for($x=19;$x -lt $canvas.Width;$x+=107){$g.FillRectangle($stripe,$x,0,24,$canvas.Height)}
        for($y=41;$y -lt $canvas.Height;$y+=83){$g.FillRectangle($stripe,0,$y,$canvas.Width,17)}
        $canvas.Save($shared,[Drawing.Imaging.ImageFormat]::Png)
    }finally{$stripe.Dispose();$g.Dispose();$canvas.Dispose()}
    $id=[GlassScreenReference]::DisplayPath($internalDisplay)
    @{theme=$FixtureTheme;liveGlassBackground=$false;sidebars=@{$id=@{left=$true;right=$true;leftAutoHide=$false;rightAutoHide=$false}}} |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $profile 'appearance.json') -Encoding utf8NoBOM
}
function Read-Bitmap([IntPtr]$Handle) {
    try { [Drawing.Bitmap]::FromHbitmap($Handle) }
    finally { $null = [GlassScreenReference]::DeleteObject($Handle) }
}
function Read-Source {
    $guard.Guard()
    if($MetricsOnly){return [Drawing.Bitmap]::new($shared)}
    Read-Bitmap ([GlassScreenReference]::WallpaperBitmap($player,$screen))
}
function Read-GlassRegion([IntPtr]$Window,$Region){
    $guard.CheckWindow($Window,$hostId,$true)
    $bounds=[GlassScreenReference]::Bounds($Window)
    $image=Read-Bitmap ([GlassScreenReference]::PhysicalBitmap($matte,$Window,$Region))
    try{
        $guard.CheckWindow($Window,$hostId,$true)
        if(![GlassScreenReference]::Bounds($Window).Equals($bounds)){throw 'Layer moved during capture'}
        $image
    }catch{$image.Dispose();throw}
}
function Show-Backing {
    if([ComposedSidebars]::InternalDisplay() -ne $internalDisplay){throw 'Display topology changed'}
    foreach($window in $layers.Values){$guard.CheckWindow($window,$hostId,$true)}
    [GlassScreenReference]::Stack($matte,[IntPtr[]]$layers.Values)
}
function Wait-For([scriptblock]$Read, [string]$What) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $guard.Guard()
        $value = & $Read
        if ($value -and ($value -isnot [IntPtr] -or $value.ToInt64() -ne 0)) { return $value }
        if ($process.HasExited) { throw "The product exited while waiting for $What." }
        $guard.Wait(30)
    } while ($timer.Elapsed.TotalSeconds -lt 35)
    throw "Timed out waiting for $What."
}
function Measure-Band([Drawing.Bitmap]$Glass,[Drawing.Bitmap]$Source,[string]$Kind) {
    $n=0; $s=0.0; $g=0.0; $ss=0.0; $gg=0.0; $sg=0.0; $diff=0.0
    $detailN=0; $sourceEnergy=0.0; $glassEnergy=0.0; $crossEnergy=0.0
    # Use unlabelled interior bands. DWM composition, foreground text and icons are not a reference.
    for ($y=2; $y -lt $Glass.Height-2; $y+=3) {
        $guard.Guard()
        $v = ($y+0.5)/$Glass.Height
        for ($x=2; $x -lt $Glass.Width-2; $x+=3) {
            $u = ($x+0.5)/$Glass.Width
            $included = switch($Kind) {
                'top' { ($u -gt .18 -and $u -lt .40 -or $u -gt .60 -and $u -lt .76) -and $v -gt .25 -and $v -lt .65 }
                'dock' { $u -gt .06 -and $u -lt .94 -and $v -gt .06 -and $v -lt .15 }
                'left' { $u -gt .10 -and $u -lt .17 -and $v -gt .06 -and $v -lt .94 }
                'right' { $u -gt .83 -and $u -lt .90 -and $v -gt .06 -and $v -lt .94 }
            }
            if (!$included) { continue }
            $a=$Source.GetPixel($x,$y); $b=$Glass.GetPixel($x,$y)
            $i=.2126*$a.R+.7152*$a.G+.0722*$a.B; $j=.2126*$b.R+.7152*$b.G+.0722*$b.B
            $n++; $s+=$i; $g+=$j; $ss+=$i*$i; $gg+=$j*$j; $sg+=$i*$j
            $diff+=([Math]::Abs([int]$a.R-$b.R)+[Math]::Abs([int]$a.G-$b.G)+[Math]::Abs([int]$a.B-$b.B))/3
            $nextX=$x; $nextY=$y
            if ($Kind -in 'top','dock') { $nextX+=12 } else { $nextY+=12 }
            if ($nextX -ge $Glass.Width -or $nextY -ge $Glass.Height) { continue }
            $a=$Source.GetPixel($nextX,$nextY); $b=$Glass.GetPixel($nextX,$nextY)
            $sd=(.2126*$a.R+.7152*$a.G+.0722*$a.B)-$i; $gd=(.2126*$b.R+.7152*$b.G+.0722*$b.B)-$j
            $detailN++; $sourceEnergy+=$sd*$sd; $glassEnergy+=$gd*$gd; $crossEnergy+=$sd*$gd
        }
    }
    if ($n -lt 20) { throw "Too few independent pixels in $Kind." }
    $sv=[Math]::Max(0,$ss/$n-($s/$n)*($s/$n)); $gv=[Math]::Max(0,$gg/$n-($g/$n)*($g/$n))
    [ordered]@{ pixels=$n; meanRgbError=[Math]::Round($diff/$n,3); sourceLumaMean=[Math]::Round($s/$n,3);
        outputLumaMean=[Math]::Round($g/$n,3); sourceLumaSd=[Math]::Round([Math]::Sqrt($sv),3);
        outputLumaSd=[Math]::Round([Math]::Sqrt($gv),3);
        correlation=if ($sv -gt .01 -and $gv -gt .01) { [Math]::Round(($sg/$n-($s/$n)*($g/$n))/[Math]::Sqrt($sv*$gv),4) };
        sourceDetailRms12px=[Math]::Round([Math]::Sqrt($sourceEnergy/$detailN),3);
        glassDetailRms12px=[Math]::Round([Math]::Sqrt($glassEnergy/$detailN),3);
        detailAlignment12px=if ($sourceEnergy*$glassEnergy -gt .001) { [Math]::Round($crossEnergy/[Math]::Sqrt($sourceEnergy*$glassEnergy),4) }
    }
}
$internalDisplay=[ComposedSidebars]::InternalDisplay()
$guard=[NativePresentationFixture+Driver]::new($IdleSeconds,$internalDisplay,$InternalOnlyUnattended.IsPresent)
$foreground = [GlassScreenReference]::GetForegroundWindow()
[uint32]$hostId=0
$owner=$anchor=$matte=$matteBitmap=$grayBitmap=[IntPtr]::Zero
$process=$null; $source=$null; $background=$null; $gray=$null; $startupSource=$null; $refreshSource=$null
$start = [Diagnostics.ProcessStartInfo]::new($entry)
$start.UseShellExecute=$false; $start.CreateNoWindow=$true
$start.RedirectStandardOutput=$true; $start.RedirectStandardError=$true
foreach ($arg in '--monitor','internal','--data-dir',$profile) { $start.ArgumentList.Add($arg) }
try {
    if($MetricsOnly){
        Write-GlassSample
        $start.ArgumentList.Add('--fixture-wallpaper')
        $start.Environment['PRISMGLASS_SIDEBAR_QA']='1'
    }
    $guard.Guard()
    $process=[Diagnostics.Process]::Start($start)
    $stdout=[GlassScreenReference+ProductLog]::new($process); $stderr=$process.StandardError.ReadToEndAsync()
    $owner=Wait-For { [GlassScreenReference]::Owner($profile) } 'the isolated native desktop host'
    $hostId=[NativePresentationFixture]::HostProcess($owner,$process,$hostBinary)
    $class='PrismGlassRustDesktopLayer'
    $dock=Wait-For { [NativePresentationFixture]::Find($hostId,$class,'PrismGlass Dock',$false) } 'the internal Dock'
    $guard.CheckWindow($dock,$hostId,$true)
    $monitor=[NativePresentationFixture]::GetMonitor($dock)
    $area=$monitor.Bounds
    $screen=[GlassScreenReference+Rect]::new($area.Left,$area.Top,$area.Right-$area.Left,$area.Bottom-$area.Top)
    if($MetricsOnly){
        $displayPath=$null
    }else{
        $player=[GlassScreenReference]::WallpaperPlayer($screen)
        $guard.Guard()
        $anchor=[GlassScreenReference]::FocusAnchor($screen)
        if($anchor -eq [IntPtr]::Zero -or [GlassScreenReference]::GetForegroundWindow() -ne $anchor){throw 'Unable to activate the fixture anchor'}
        $displayPath=[GlassScreenReference]::DisplayPath($monitor.Device)
    }
    $message="Display wallpaper snapshot ready · $displayPath"
    if ($CheckRefresh) {
        $null=Wait-For { $stdout.Count($message) -ge 1 } 'the normal startup wallpaper snapshot'
        $startupSource=Read-Source
        $startupReferenceAge=$stdout.AgeMs($message)
    }
    $captured=[ordered]@{}
    $layers=[ordered]@{}
    foreach ($pair in ([ordered]@{top='PrismGlass 顶栏';dock='PrismGlass Dock';left='PrismGlass 左侧栏';right='PrismGlass 右侧栏'}).GetEnumerator()) {
        $layers[$pair.Key]=Wait-For { [NativePresentationFixture]::Find($hostId,$class,$pair.Value,$true) } $pair.Key
    }
    $null=Wait-For { [NativePresentationFixture]::Find($hostId,$class,'PrismGlass 正在开启桌面',$true) -eq [IntPtr]::Zero } 'the opening to finish'
    $guard.Wait(600)
    if($MetricsOnly){
        $flag=Join-Path $profile 'sidebar-qa-ready.txt'
        if(!(Test-Path -LiteralPath $flag) -or [IO.File]::ReadAllText($flag) -ne '1'){throw 'The host did not confirm sample data. No capture allowed.'}
    }
    $source=Read-Source
    if (!(Test-Path -LiteralPath $shared)) {
        $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($shared))
        $source.Save($shared,[Drawing.Imaging.ImageFormat]::Png)
    }
    $background=[Drawing.Bitmap]::new($shared)
    if ($background.Width -ne $screen.Width -or $background.Height -ne $screen.Height) { throw 'The shared reference uses a different physical mode.' }
    $sharedHash=(Get-FileHash -LiteralPath $shared -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($baseline -and $oldMeasurements.sharedWallpaperSHA256 -ne $sharedHash) { throw 'The two candidates did not use the same opaque wallpaper reference.' }
    $matteBitmap=$background.GetHbitmap()
    $gray=[Drawing.Bitmap]::new($screen.Width,$screen.Height)
    $brush=[Drawing.Graphics]::FromImage($gray)
    try { $brush.Clear([Drawing.Color]::FromArgb(100,100,100)) } finally { $brush.Dispose() }
    $grayBitmap=$gray.GetHbitmap()
    $guard.Guard()
    $matte=[GlassScreenReference]::Matte($screen,$matteBitmap)
    $physical=@{}
    foreach ($phase in 'wallpaper','neutral') {
        $guard.Guard()
        $next=if ($phase -eq 'neutral') { $grayBitmap } else { $matteBitmap }
        [GlassScreenReference]::SetMatte($matte,$next)
        Show-Backing
        $guard.Wait(90)
        if([GlassScreenReference]::DwmFlush() -lt 0){throw 'The test backing did not present'}
        $guard.Guard()
        $point=[GlassScreenReference+Rect]::new($screen.Left+[int]($screen.Width*.48),$screen.Top+[int]($screen.Height*.52),4,4)
        $calibration=Read-Bitmap ([GlassScreenReference]::PhysicalBitmap($matte,[IntPtr]::Zero,$point))
        try {
            $guard.Guard()
            $actual=$calibration.GetPixel(2,2)
            $expected=if ($phase -eq 'neutral') { [Drawing.Color]::FromArgb(100,100,100) }
                else { $background.GetPixel($point.Left-$screen.Left+2,$point.Top-$screen.Top+2) }
            if ([Math]::Abs([int]$actual.R-$expected.R)+[Math]::Abs([int]$actual.G-$expected.G)+[Math]::Abs([int]$actual.B-$expected.B) -gt 24) {
                throw "Windows did not present the reference patch ($phase, $actual, $expected)."
            }
        } finally { $calibration.Dispose() }
        $physical[$phase]=@{}
        $source.Dispose(); $source=Read-Source
        $clock=[Diagnostics.Stopwatch]::StartNew()
        try {
            foreach ($pair in $layers.GetEnumerator()) {
                $r=[GlassScreenReference]::Surface($pair.Value,$pair.Key,$screen,$monitor.Dpi)
                $bitmap=Read-GlassRegion $pair.Value $r
                $physical[$phase][$pair.Key]=@{ image=$bitmap; rect=$r; offsetMs=$clock.ElapsedMilliseconds }
            }
            foreach ($pair in $layers.GetEnumerator()) {
                $item=$physical[$phase][$pair.Key]; $r=$item.rect
                $clip=[Drawing.Rectangle]::new($r.Left-$screen.Left,$r.Top-$screen.Top,$r.Width,$r.Height)
                $reference=$source.Clone($clip,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
                try {
                    $guard.Guard()
                    if(!$MetricsOnly){
                        $item.image.Save((Join-Path $out "$($pair.Key)-$phase.png"),[Drawing.Imaging.ImageFormat]::Png)
                        $reference.Save((Join-Path $out "$($pair.Key)-$phase-source.png"),[Drawing.Imaging.ImageFormat]::Png)
                    }
                    if (!$MetricsOnly -and $phase -eq 'wallpaper' -and !$baseline) {
                        $fixed=$background.Clone($clip,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
                        try { $fixed.Save((Join-Path $out "$($pair.Key)-shared-background.png"),[Drawing.Imaging.ImageFormat]::Png) }
                        finally { $fixed.Dispose() }
                    }
                    if(!$captured.Contains($pair.Key)) { $captured[$pair.Key]=[ordered]@{bounds=@($r.Left,$r.Top,$r.Width,$r.Height)} }
                    $metrics=Measure-Band $item.image $reference $pair.Key
                    $metrics['sourceToScreenMs']=$item.offsetMs
                    if($phase -eq 'neutral' -and $metrics.sourceLumaSd -lt .5) {
                        throw "The reference is flat in the $($pair.Key) band."
                    }
                    $captured[$pair.Key][$phase]=$metrics
                    if ($baseline) {
                        $oldBounds=$oldMeasurements.surfaces.($pair.Key).bounds
                        if (($oldBounds -join ',') -ne (@($r.Left,$r.Top,$r.Width,$r.Height) -join ',')) {
                            throw "The earlier $($pair.Key) capture used different physical coordinates."
                        }
                        # Compare both presentations against this very same independent source frame.
                        $old=[Drawing.Bitmap]::new((Join-Path $baseline "$($pair.Key)-$phase.png"))
                        try { $captured[$pair.Key]["earlierOnSameSource_$phase"]=Measure-Band $old $reference $pair.Key }
                        finally { $old.Dispose() }
                    }
                    if ($phase -eq 'neutral' -and $startupSource) {
                        # The default material intentionally holds its startup frame as the film moves on.
                        $first=$startupSource.Clone($clip,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
                        try {
                            $first.Save((Join-Path $out "$($pair.Key)-startup-source.png"),[Drawing.Imaging.ImageFormat]::Png)
                            $captured[$pair.Key]['neutralOnStartupSource']=Measure-Band $item.image $first $pair.Key
                            if ($baseline) {
                                $old=[Drawing.Bitmap]::new((Join-Path $baseline "$($pair.Key)-neutral.png"))
                                try { $captured[$pair.Key]['earlierNeutralOnStartupSource']=Measure-Band $old $first $pair.Key }
                                finally { $old.Dispose() }
                            }
                        } finally { $first.Dispose() }
                    }
                } finally { $reference.Dispose() }
            }
        } finally {
            foreach($item in $physical[$phase].Values) { $item.image.Dispose() }
        }
    }
    $null=[GlassScreenReference]::DestroyWindow($matte)
    $matte=[IntPtr]::Zero
    $refresh=$null; $astro=$null
    if ($CheckRefresh) {
        $startup=$stdout.Count($message)
        $guard.Wait(2350)
        $beforeRefresh=$stdout.Count($message)
        if ($startup -ne 1 -or $beforeRefresh -ne 1) { throw "Snapshot count before explicit refresh: $startup / $beforeRefresh" }
        # Normal desktop WM_COMMAND for the top bar's 刷新壁纸玻璃采样 action (Action::Refresh).
        $guard.Send($owner,$hostId,543,$false)
        $null=Wait-For { $stdout.Count($message) -ge 2 } 'the top-bar refresh to complete'
        $afterRefresh=$stdout.Count($message)
        $refreshSource=Read-Source
        $refreshReferenceAge=$stdout.AgeMs($message)
        $guard.Wait(2350)
        $afterIdle=$stdout.Count($message)
        if ($afterRefresh -ne 2 -or $afterIdle -ne 2) { throw "Snapshot count after explicit refresh: $afterRefresh / $afterIdle" }
        $refresh=[ordered]@{startup=$startup; startupReferenceReadyMsAfterSuccessLog=$startupReferenceAge; after2350msIdle=$beforeRefresh; afterTopBarCommand=$afterRefresh; afterFurther2350msIdle=$afterIdle; command=543}
        $astro=[ordered]@{command=541; refreshReferenceReadyMsAfterSuccessLog=$refreshReferenceAge; surfaces=[ordered]@{}}
        $matte=[GlassScreenReference]::Matte($screen,$grayBitmap)
        Show-Backing
        $sky=@{}
        try {
            foreach ($name in 'top','right') {
                $r=[GlassScreenReference]::Surface($layers[$name],$name,$screen,$monitor.Dpi)
                $sky[$name]=Read-GlassRegion $layers[$name] $r
            }
            # Same product action the top-bar theme button dispatches. Its settings are inside the fresh profile.
            $guard.Send($owner,$hostId,541,$false)
            $null=Wait-For {
                $prefs=Join-Path $profile 'appearance.json'
                (Test-Path -LiteralPath $prefs) -and (Get-Content -Raw -LiteralPath $prefs | ConvertFrom-Json).theme -eq 'Astro'
            } 'the native theme action to select Astro'
            $guard.Wait(150)
            if([GlassScreenReference]::DwmFlush() -lt 0){throw 'The updated theme did not present'}
            foreach ($name in 'top','right') {
                $r=[GlassScreenReference]::Surface($layers[$name],$name,$screen,$monitor.Dpi)
                $night=Read-GlassRegion $layers[$name] $r
                $clip=[Drawing.Rectangle]::new($r.Left-$screen.Left,$r.Top-$screen.Top,$r.Width,$r.Height)
                $reference=$refreshSource.Clone($clip,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
                try {
                    $night.Save((Join-Path $out "$name-astro.png"),[Drawing.Imaging.ImageFormat]::Png)
                    $sky[$name].Save((Join-Path $out "$name-sky-before-astro.png"),[Drawing.Imaging.ImageFormat]::Png)
                    $reference.Save((Join-Path $out "$name-theme-source.png"),[Drawing.Imaging.ImageFormat]::Png)
                    $astro.surfaces[$name]=[ordered]@{
                        astroAgainstWallpaper=Measure-Band $night $reference $name
                        skyAgainstWallpaper=Measure-Band $sky[$name] $reference $name
                        astroAgainstSky=Measure-Band $night $sky[$name] $name
                    }
                } finally { $night.Dispose(); $reference.Dispose() }
            }
        } finally { foreach($image in $sky.Values) { $image.Dispose() } }
        $astro['snapshotCountAfterTheme']=$stdout.Count($message)
    }
    $guard.Guard()
    [ordered]@{
        capturedAt=[DateTimeOffset]::Now.ToString('o'); entry=$entry; host=(Get-Process -Id $hostId).Path;
        monitor=$monitor.Device; displayInterface=$displayPath; screen=@($screen.Left,$screen.Top,$screen.Width,$screen.Height); dpi=$monitor.Dpi; refreshHz=$monitor.Hz;
        internalOnlyUnattended=$InternalOnlyUnattended.IsPresent;
        reference=if($MetricsOnly){"Generated two-axis test pattern, $FixtureTheme, isolated public-data host, no image output"}else{'PrintWindow(PW_RENDERFULLCONTENT) of the monitor-sized Lively mpv child under Explorer; each phase sampled independently'}
        presentation='physical DWM screen rectangles captured with BitBlt(CAPTUREBLT); opaque nonactivating wallpaper or RGB(100,100,100) reference behind all tested layers';
        launch=if($MetricsOnly){'--monitor internal --fixture-wallpaper --data-dir <sample profile>'}else{'--monitor internal --data-dir <empty profile>'}
        liveGlassBackground=if($MetricsOnly){$false}else{'product default'}
        sharedWallpaperSHA256=$sharedHash
        surfaces=$captured; snapshotCounts=$refresh; astro=$astro
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $out 'measurement.json') -Encoding utf8NoBOM
} finally {
    if ($matte -ne [IntPtr]::Zero) { $null=[GlassScreenReference]::DestroyWindow($matte) }
    if ($anchor -ne [IntPtr]::Zero) {
        try{$guard.Guard();if ([GlassScreenReference]::GetForegroundWindow() -eq $anchor) { $null=[GlassScreenReference]::SetForegroundWindow($foreground) }}
        catch{Write-Verbose 'Leave the current foreground untouched after external input.'}
        $null=[GlassScreenReference]::DestroyWindow($anchor)
    }
    foreach ($handle in $matteBitmap,$grayBitmap) { if ($handle -ne [IntPtr]::Zero) { $null=[GlassScreenReference]::DeleteObject($handle) } }
    foreach ($bmp in $source,$background,$gray,$startupSource,$refreshSource) { if($bmp) { $bmp.Dispose() } }
    $guard.Dispose()
    if ($process) {
        if (!$process.HasExited -and $hostId) { [NativePresentationFixture]::CloseOwned($owner,$hostId) }
        elseif(!$process.HasExited){$process.Kill($true)}
        if (!$process.WaitForExit(6000)) { $process.Kill($true); $process.WaitForExit() }
        $process.WaitForExit()
        [IO.File]::WriteAllText((Join-Path $work 'host.txt'),$stdout.ToString())
        if(!$MetricsOnly){
            $stdout.ToString() -split '\r?\n' | Where-Object { $_ -match '^(PrismGlass native desktop|Display wallpaper |Optical glass|Display surfaces ready|Display input available)' } |
                Set-Content -LiteralPath (Join-Path $out 'host.txt') -Encoding utf8NoBOM
        }
        [IO.File]::WriteAllText((Join-Path $work 'errors.txt'),$stderr.GetAwaiter().GetResult())
        $process.Dispose()
    }
}
