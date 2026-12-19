param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [Parameter(Mandatory)][string]$SharedWallpaper
)
$ErrorActionPreference='Stop'
$entry=(Resolve-Path -LiteralPath $Executable).Path
$out=[IO.Path]::GetFullPath($OutputDirectory)
$work=[IO.Path]::GetFullPath($WorkDirectory)
$profile=Join-Path $work 'profile'
if (Test-Path -LiteralPath $profile) { throw 'Select a fresh isolated profile.' }
$null=[IO.Directory]::CreateDirectory($out); $null=[IO.Directory]::CreateDirectory($profile)
$shared=[IO.Path]::GetFullPath($SharedWallpaper)
Add-Type -AssemblyName System.Drawing.Common
foreach ($file in 'GlassScreenReference.cs','NativePresentationFixture.cs','DockScreenMetrics.cs') { Add-Type -Path (Join-Path $PSScriptRoot $file) }
function Image-From([IntPtr]$Handle) {
    try { [Drawing.Bitmap]::FromHbitmap($Handle) } finally { $null=[GlassScreenReference]::DeleteObject($Handle) }
}
function Read-Pixels([Drawing.Bitmap]$Image) {
    $area=[Drawing.Rectangle]::new(0,0,$Image.Width,$Image.Height)
    $bits=$Image.LockBits($area,[Drawing.Imaging.ImageLockMode]::ReadOnly,[Drawing.Imaging.PixelFormat]::Format32bppRgb)
    try {
        $stride=[Math]::Abs($bits.Stride); $bytes=[byte[]]::new($stride*$Image.Height)
        if ($bits.Stride -gt 0) { [Runtime.InteropServices.Marshal]::Copy($bits.Scan0,$bytes,0,$bytes.Length) }
        else {
            for ($y=0;$y -lt $Image.Height;$y++) {
                [Runtime.InteropServices.Marshal]::Copy([IntPtr]::Add($bits.Scan0,$y*$bits.Stride),$bytes,$y*$stride,$stride)
            }
        }
        [DockScreenMetrics]::new($bytes,$Image.Width,$Image.Height)
    } finally { $Image.UnlockBits($bits) }
}
function Wait-For([scriptblock]$Read,[string]$What) {
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do {
        $v=& $Read
        if ($v -and ($v -isnot [IntPtr] -or $v -ne [IntPtr]::Zero)) { return $v }
        if ($process.HasExited) { throw "The normal launcher exited waiting for $What." }
        Start-Sleep -Milliseconds 25
    } while($clock.Elapsed.TotalSeconds -lt 20)
    throw "Timed out waiting for $What."
}
function Native-Frame { Image-From ([GlassScreenReference]::PhysicalBitmap($matte,$dock,$r)) }
function Save-Frame([Drawing.Bitmap]$Image,[string]$Name) { $Image.Save((Join-Path $out $Name),[Drawing.Imaging.ImageFormat]::Png) }
$dpi=[GlassScreenReference]::SetThreadDpiAwarenessContext([IntPtr](-4))
$foreground=[GlassScreenReference]::GetForegroundWindow()
$owner=$matte=$anchor=[IntPtr]::Zero
$driver=$process=$source=$background=$null
$handles=@{}
$start=[Diagnostics.ProcessStartInfo]::new($entry)
$start.UseShellExecute=$false; $start.CreateNoWindow=$true; $start.RedirectStandardOutput=$true; $start.RedirectStandardError=$true
foreach($arg in '--monitor','internal','--data-dir',$profile) { $start.ArgumentList.Add($arg) }
try {
    $process=[Diagnostics.Process]::Start($start)
    $lines=[GlassScreenReference+ProductLog]::new($process); $stderr=$process.StandardError.ReadToEndAsync()
    $owner=Wait-For { [GlassScreenReference]::Owner($profile) } 'the selected host'
    [uint32]$id=0; $null=[GlassScreenReference]::GetWindowThreadProcessId($owner,[ref]$id)
    $class='PrismGlassRustDesktopLayer'
    $dock=Wait-For { [NativePresentationFixture]::Find($id,$class,'PrismGlass Dock',$false) } 'the internal Dock'
    $monitor=[NativePresentationFixture]::GetMonitor($dock)
    $s=$monitor.Bounds; $screen=[GlassScreenReference+Rect]::new($s.Left,$s.Top,$s.Right-$s.Left,$s.Bottom-$s.Top)
    $anchor=[GlassScreenReference]::FocusAnchor($screen)
    $displayPath=[GlassScreenReference]::DisplayPath($monitor.Device)
    $msg="Display wallpaper snapshot ready · $displayPath"
    $null=Wait-For { $lines.Count($msg) -ge 1 } 'the selected display wallpaper'
    $source=Image-From ([GlassScreenReference]::WallpaperBitmap([GlassScreenReference]::WallpaperPlayer($screen),$screen))
    $sourceAge=$lines.AgeMs($msg)
    if (!(Test-Path -LiteralPath $shared)) {
        $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($shared))
        $source.Save($shared,[Drawing.Imaging.ImageFormat]::Png)
    }
    $background=[Drawing.Bitmap]::new($shared)
    if ($background.Size -ne $source.Size) { throw 'The shared wallpaper geometry changed.' }
    $handles['wallpaper']=$background.GetHbitmap()
    foreach($pair in @{black=0;white=255}.GetEnumerator()) {
        $v=$pair.Value; $solid=[Drawing.Bitmap]::new($screen.Width,$screen.Height)
        $graphics=[Drawing.Graphics]::FromImage($solid)
        try {
            $graphics.Clear([Drawing.Color]::FromArgb($v,$v,$v)); $handles[$pair.Key]=$solid.GetHbitmap()
        } finally { $graphics.Dispose(); $solid.Dispose() }
    }
    $null=Wait-For { [NativePresentationFixture]::Find($id,$class,'PrismGlass Dock',$true) } 'the visible native Dock'
    $null=Wait-For { [NativePresentationFixture]::Find($id,$class,'PrismGlass 正在开启桌面',$true) -eq [IntPtr]::Zero } 'the finished opening'
    $driver=[NativePresentationFixture+Driver]::new()
    $offX=$screen.Left+[int]($screen.Width*.46); $offY=$screen.Top+[int]($screen.Height*.48)
    $results=[ordered]@{}
    foreach ($edge in 'bottom','left','right') {
        if ($edge -ne 'bottom') { [NativePresentationFixture]::Command($owner,@{left=2;right=3}[$edge]) }
        $dock=Wait-For {
            $w=[NativePresentationFixture]::Find($id,$class,'PrismGlass Dock',$true)
            if ($w -eq [IntPtr]::Zero) { return }
            $b=[GlassScreenReference]::Bounds($w)
            if (($edge -eq 'bottom' -and $b.Width -gt $b.Height) -or
                ($edge -eq 'left' -and $b.Height -gt $b.Width -and $b.Left -lt $screen.Left+$screen.Width/2) -or
                ($edge -eq 'right' -and $b.Height -gt $b.Width -and $b.Left -gt $screen.Left+$screen.Width/2)) { $w }
        } "the normal Dock at $edge"
        $r=[GlassScreenReference]::Bounds($dock)
        if (!$screen.Contains($r)) { throw 'The Dock left the selected internal screen.' }
        if ($matte -eq [IntPtr]::Zero) { $matte=[GlassScreenReference]::Matte($screen,$handles.wallpaper) }
        [GlassScreenReference]::SetMatte($matte,$handles.wallpaper)
        [GlassScreenReference]::Stack($matte,[IntPtr[]]@($dock))
        $safe=[GlassScreenReference+Rect]::new($offX,$offY,2,2)
        $null=[GlassScreenReference]::DeleteObject([GlassScreenReference]::PhysicalBitmap($matte,[IntPtr]::Zero,$safe))
        $null=$driver.MovePhysical($offX,$offY,[IntPtr]::Zero)
        Start-Sleep -Milliseconds 350
        $frames=@{}
        try {
            $frames.rest=Native-Frame
            $vertical=$edge -ne 'bottom'
            $initial=(Read-Pixels $frames.rest).Folder($vertical)
            $x=$r.Left+$initial.X+[int]($initial.Width/2); $y=$r.Top+$initial.Y+[int]($initial.Height/2)
            $hit=$driver.MovePhysical($x,$y,$dock)
            $motion=[Diagnostics.Stopwatch]::StartNew()
            Start-Sleep -Milliseconds 65
            $frames.enter=Native-Frame; $enterAt=$motion.ElapsedMilliseconds
            Start-Sleep -Milliseconds 210
            $frames.hover=Native-Frame; $hoverAt=$motion.ElapsedMilliseconds
            $null=[GlassScreenReference]::DeleteObject([GlassScreenReference]::PhysicalBitmap($matte,[IntPtr]::Zero,$safe))
            $outside=$driver.MovePhysical($offX,$offY,[IntPtr]::Zero)
            $motion.Restart()
            Start-Sleep -Milliseconds 340
            $frames.withdrawn=Native-Frame; $outAt=$motion.ElapsedMilliseconds
            foreach ($color in 'black','white') {
                [GlassScreenReference]::SetMatte($matte,$handles[$color])
                $null=[GlassScreenReference]::DwmFlush(); Start-Sleep -Milliseconds 50
                $frames[$color]=Native-Frame
            }
            $shapes=[ordered]@{}
            foreach ($state in 'rest','enter','hover','withdrawn') {
                $box=(Read-Pixels $frames[$state]).Folder($vertical)
                $shapes[$state]=[ordered]@{ x=$box.X;y=$box.Y;width=$box.Width;height=$box.Height;yellowPixels=$box.Pixels }
            }
            $outline=(Read-Pixels $frames.black).FitOutline((Read-Pixels $frames.white),$edge)
            $results[$edge]=[ordered]@{ windowPx=@($r.Left,$r.Top,$r.Width,$r.Height); actualHit=$hit; pointerCleared=$outside;
                targetPointPx=@($x,$y); sampleTimesMs=@($enterAt,$hoverAt,$outAt); explorer=$shapes; outline=$outline }
            foreach ($state in 'rest','hover','withdrawn','black','white') { Save-Frame $frames[$state] "$edge-$state.png" }
            $clip=[Drawing.Rectangle]::new($r.Left-$screen.Left,$r.Top-$screen.Top,$r.Width,$r.Height)
            $ref=$source.Clone($clip,[Drawing.Imaging.PixelFormat]::Format24bppRgb)
            try { Save-Frame $ref "$edge-wallpaper-source.png" } finally { $ref.Dispose() }
        } finally { foreach ($frame in $frames.Values) { $frame.Dispose() } }
    }
    [ordered]@{capturedAt=[DateTimeOffset]::Now.ToString('o');entry=$entry;host=(Get-Process -Id $id).Path;monitor=$monitor.Device;
        interface=$displayPath;width=$screen.Width;height=$screen.Height;dpi=$monitor.Dpi;refreshHz=$monitor.Hz;
        sharedBackdropSHA256=(Get-FileHash -LiteralPath $shared -Algorithm SHA256).Hash.ToLowerInvariant();realWallpaperReferenceAgeMs=$sourceAge;
        method='Normal launcher, internal screen, isolated configuration. BitBlt(CAPTUREBLT) of guarded DWM window over identical opaque wallpaper. Physical pointer and WindowFromPoint for hover. Black/white DWM pairs estimate 50% coverage and four independently fitted corner radii in physical pixels.';
        edges=$results} | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $out 'measurement.json') -Encoding utf8NoBOM
} catch {
    [IO.File]::WriteAllText((Join-Path $work 'test-error.txt'),($_.Exception.ToString()+[Environment]::NewLine+$_.ScriptStackTrace))
    throw
} finally {
    if ($driver) { $driver.Dispose() }
    if ($matte -ne [IntPtr]::Zero) { $null=[GlassScreenReference]::DestroyWindow($matte) }
    if ($anchor -ne [IntPtr]::Zero) {
        if ([GlassScreenReference]::GetForegroundWindow() -eq $anchor) { $null=[GlassScreenReference]::SetForegroundWindow($foreground) }
        $null=[GlassScreenReference]::DestroyWindow($anchor)
    }
    foreach($handle in $handles.Values) { $null=[GlassScreenReference]::DeleteObject($handle) }
    foreach($bmp in $source,$background) { if($bmp){$bmp.Dispose()} }
    if ($process) {
        if ($owner -eq [IntPtr]::Zero) { $owner=[GlassScreenReference]::Owner($profile) }
        if (!$process.HasExited -and $owner -ne [IntPtr]::Zero) { [NativePresentationFixture]::CloseWindow($owner) }
        if (!$process.WaitForExit(6000)) { $process.Kill($true) }
        $process.WaitForExit()
        [IO.File]::WriteAllText((Join-Path $out 'host.txt'),$lines.ToString()); [IO.File]::WriteAllText((Join-Path $work 'stderr.txt'),$stderr.GetAwaiter().GetResult());$process.Dispose()
    }
    if ($dpi -ne [IntPtr]::Zero) { $null=[GlassScreenReference]::SetThreadDpiAwarenessContext($dpi) }
}
