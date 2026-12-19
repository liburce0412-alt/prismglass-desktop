# Exercise the normal Rust host, both DComp rails and the real WebView2 popup.
# The only pixel path is the guarded screen BitBlt in GlassScreenReference.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory,
    [Parameter(Mandatory)][string]$WorkDirectory,
    [ValidateSet('Sky','Astro')][string[]]$Themes=@('Sky','Astro'),
    [ValidateNotNullOrEmpty()][ValidateSet('Left','Right')][string[]]$Sides=@('Left','Right'),
    [ValidateSet('Reference','Photo','Stripes')][string]$Scene='Reference',
    [ValidateRange(5,600)][int]$IdleSeconds=12,
    # 0.1.4 has no public-data handshake. Limit it to safe pages.
    [switch]$Basic,
    [switch]$InternalOnlyUnattended
)
$ErrorActionPreference='Stop'
if($Basic -and $Scene -ne 'Reference'){throw 'The baseline host supports only the reference scene'}
$entry=(Resolve-Path -LiteralPath $Executable -ErrorAction Stop).Path
$out=[IO.Path]::GetFullPath($OutputDirectory)
$work=[IO.Path]::GetFullPath($WorkDirectory)
$null=[IO.Directory]::CreateDirectory($out)
$null=[IO.Directory]::CreateDirectory($work)
$report=Join-Path $out 'composed-sidebars.json'
if(Test-Path -LiteralPath $report){throw 'Select a fresh output directory'}
Add-Type -AssemblyName System.Drawing.Common
foreach($file in 'ComposedSidebars.cs','GlassScreenReference.cs','NativePresentationFixture.cs'){
    Add-Type -Path (Join-Path $PSScriptRoot $file)
}
$probe=Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'InstalledSurfaces.js')
$internal=[ComposedSidebars]::InternalDisplay()
if($InternalOnlyUnattended){
    $guard=[NativePresentationFixture+Driver]::new($IdleSeconds,$internal,$true)
}else{
    $idle=[ComposedSidebars]::IdleMilliseconds()
    if($idle -lt 1000*$IdleSeconds){throw 'Input desktop is active. No host launched.'}
    $guard=[NativePresentationFixture+Driver]::new()
}
$records=[Collections.Generic.List[object]]::new()
$issues=[Collections.Generic.List[string]]::new()
$layer='PrismGlassRustDesktopLayer'

function Wait-SidebarCondition([scriptblock]$Check,[string]$Label,[int]$Seconds=13) {
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do {
        $guard.Guard()
        if($app.HasExited){throw "Test host exited while waiting for $Label"}
        $value=& $Check
        if($value -and ($value -isnot [IntPtr] -or $value -ne [IntPtr]::Zero)){return $value}
        Start-Sleep -Milliseconds 24
    } while($watch.Elapsed.TotalSeconds -lt $Seconds)
    throw "Timed out waiting for $Label"
}

function Get-SidebarRect($box) {
    [GlassScreenReference+Rect]::new($box[0],$box[1],$box[2]-$box[0],$box[3]-$box[1])
}

function Invoke-SidebarScript([string]$Js) {
    $guard.Guard()
    $request=@{method='Runtime.evaluate';id=1;params=@{expression=$Js;returnByValue=$true}}
    $reply=$bridge.Exchange(($request|ConvertTo-Json -Compress -Depth 6))|ConvertFrom-Json -Depth 12
    if($reply.id -ne 1 -or $reply.error -or $reply.result.exceptionDetails){throw 'The sidebar page rejected the state probe'}
    $reply.result.result.value
}

function Open-SidebarProbe {
    $file=Wait-SidebarCondition {
        Get-ChildItem -LiteralPath (Join-Path $profilePath 'workspace-runtime') -Recurse -File -Filter 'DevToolsActivePort' -ErrorAction SilentlyContinue |
            Where-Object Length -gt 3 | Select-Object -First 1
    } 'the private WebView2 endpoint'
    $port=[int]([IO.File]::ReadAllLines($file.FullName)[0])
    if($port -lt 1 -or $port -gt 65535){throw 'Invalid local WebView2 port'}
    $pageName=if($right){'shelf.html'}else{'sidedock.html'}
    $ws=Wait-SidebarCondition {
        $pages=Invoke-RestMethod -Uri "http://127.0.0.1:$port/json/list" -NoProxy -MaximumRedirection 0 -TimeoutSec 2
        $pages | Where-Object { $_.type -eq 'page' -and $_.url -ceq "https://prism-workspace.local/$pageName" } |
            Select-Object -First 1 -ExpandProperty webSocketDebuggerUrl
    } "the packaged $pageName"
    [ComposedSidebars+Page]::new($ws,$port)
}

function Get-SidebarPopup {
    $window=[NativePresentationFixture]::Find($targetPid,'PrismGlassRustSidebarPage',$popupTitle,$true)
    if([ComposedSidebars]::PageReady($window,$rail)){return $window}
}

function New-SidebarBacking($r) {
    if($Scene -ne 'Reference'){
        $photo=[Drawing.Bitmap]::FromFile((Join-Path $profilePath 'sidebar-qa-scene.png'))
        try{
            if($photo.Width -ne $screen.Width -or $photo.Height -ne $screen.Height){throw 'The internal display changed before sampling'}
            $rect=[Drawing.Rectangle]::new($r.Left-$screen.Left,$r.Top-$screen.Top,$r.Width,$r.Height)
            $part=$photo.Clone($rect,[Drawing.Imaging.PixelFormat]::Format32bppArgb)
            try{return $part.GetHbitmap()}finally{$part.Dispose()}
        }finally{$photo.Dispose()}
    }
    # Vertical contrast stripes, no pure white or horizontal joins. The D3D
    # scene itself uses the built-in fixture wallpaper for repeatable optics.
    $bitmap=[Drawing.Bitmap]::new($r.Width,$r.Height)
    $g=[Drawing.Graphics]::FromImage($bitmap)
    $brush=[Drawing.Drawing2D.LinearGradientBrush]::new(
        [Drawing.Rectangle]::new(0,0,$r.Width,$r.Height),
        [Drawing.Color]::FromArgb(54,92,137),[Drawing.Color]::FromArgb(173,153,209),0.0)
    $stripe=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(157,215,208))
    try {
        $g.FillRectangle($brush,0,0,$r.Width,$r.Height)
        for($x=52;$x -lt $r.Width;$x+=179){$g.FillRectangle($stripe,$x,0,21,$r.Height)}
        $bitmap.GetHbitmap()
    }finally{$stripe.Dispose();$brush.Dispose();$g.Dispose();$bitmap.Dispose()}
}

function Write-SidebarScene {
    Add-Type -AssemblyName System.Windows.Forms
    $panel=[Windows.Forms.Screen]::AllScreens | Where-Object DeviceName -eq $internal
    if(!$panel){throw 'Internal screen not available'}
    $bounds=$panel.Bounds
    $scenePath=Join-Path $profilePath 'sidebar-qa-scene.png'
    $canvas=[Drawing.Bitmap]::new($bounds.Width,$bounds.Height)
    try{
        $g=[Drawing.Graphics]::FromImage($canvas)
        try{
            if($Scene -eq 'Photo'){
                $img=[Drawing.Image]::FromFile((Resolve-Path (Join-Path $PSScriptRoot '../../../src/LiquidDesktop/companion-web/companion-scene.jpg')).Path)
                try{
                    $s=[Math]::Max($bounds.Width/[double]$img.Width,$bounds.Height/[double]$img.Height)
                    $w=[int][Math]::Ceiling($img.Width*$s)
                    $h=[int][Math]::Ceiling($img.Height*$s)
                    $g.InterpolationMode=[Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                    $g.DrawImage($img,[Drawing.Rectangle]::new(($bounds.Width-$w)/2,($bounds.Height-$h)/2,$w,$h))
                }finally{$img.Dispose()}
            }else{
                $g.Clear([Drawing.Color]::FromArgb(48,74,128))
                $stripe=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(157,215,208))
                try{
                    for($x=28;$x -lt $bounds.Width;$x+=109){$g.FillRectangle($stripe,$x,0,14,$bounds.Height)}
                }finally{$stripe.Dispose()}
            }
        }finally{$g.Dispose()}
        $canvas.Save($scenePath,[Drawing.Imaging.ImageFormat]::Png)
    }finally{$canvas.Dispose()}
}

function Get-WhiteEdges([Drawing.Bitmap]$Image,$panel,$crop) {
    $rect=[Drawing.Rectangle]::new(0,0,$Image.Width,$Image.Height)
    $data=$Image.LockBits($rect,[Drawing.Imaging.ImageLockMode]::ReadOnly,[Drawing.Imaging.PixelFormat]::Format32bppArgb)
    try{
        $bytes=[byte[]]::new($data.Stride*$Image.Height)
        [Runtime.InteropServices.Marshal]::Copy($data.Scan0,$bytes,0,$bytes.Length)
        $radius=if($right){26}else{28}
        [ComposedSidebars]::MeasureEdges($bytes,$data.Stride,$panel.Left-$crop.Left,$panel.Top-$crop.Top,
            $panel.Width,$panel.Height,[int][Math]::Ceiling($radius*$scale))
    }finally{$Image.UnlockBits($data)}
}

function Save-SidebarFrame([string]$Label,[IntPtr]$Popup,$Dom,[int]$TriggerX,[int]$TriggerY){
    $guard.Guard()
    if([ComposedSidebars]::InternalDisplay() -ne $internal -or [NativePresentationFixture]::GetMonitor($rail).Device -ne $internal){
        throw 'The internal display changed'
    }
    $clip=Get-SidebarRect ([ComposedSidebars]::ClipBounds($rail))
    $target=$rail
    $panel=$null
    if($Popup -ne [IntPtr]::Zero){
        if(![ComposedSidebars]::PageReady($Popup,$rail)){throw 'Sidebar popup has not been committed'}
        $target=$Popup
        $panel=[GlassScreenReference]::Bounds($Popup)
        if([Math]::Abs($Dom.width-$panel.Width) -gt 2 -or [Math]::Abs($Dom.height-$panel.Height) -gt 2){
            $issues.Add("$Label has different WebView2 and native panel bounds")
        }
    }elseif($Label -eq 'right-calculator'){
        $panel=[GlassScreenReference+Rect]::new($clip.Left,$clip.Top,$anchor.Left-[int](16*$scale)-$clip.Left,$clip.Height)
    }
    # Read both windows together, including a small safety border outside the rounded corners.
    $crop=[GlassScreenReference+Rect]::new($clip.Left-6,$clip.Top-6,$clip.Width+12,$clip.Height+12)
    if(!$screen.Contains($crop) -or !$backing.Contains($crop) -or ($panel -and !$crop.Contains($panel))){
        throw "$Label is outside the controlled internal-screen area"
    }
    if([GlassScreenReference]::DwmFlush() -lt 0){throw 'The sidebar did not present'}
    $guard.Guard()
    $capture=[GlassScreenReference]::PhysicalBitmap($matte,$target,$crop,$targetPid)
    try {
        $guard.Guard()
        if([ComposedSidebars]::InternalDisplay() -ne $internal -or
            !(Get-SidebarRect ([ComposedSidebars]::ClipBounds($rail))).Equals($clip) -or
            ($Popup -ne [IntPtr]::Zero -and ![GlassScreenReference]::Bounds($Popup).Equals($panel))){
            throw "The $Label window moved during capture"
        }
        $image=[Drawing.Bitmap]::FromHbitmap($capture)
        $filename=$theme.ToLowerInvariant()+'-'+$Label+'.png'
        try{
            # A newly shown STATIC can exist in the Z order before it paints.
            # Check known border pixels on the opaque backing before saving.
            $expected=[Drawing.Bitmap]::FromHbitmap($bitmap)
            try {
                foreach($x0 in 2,($image.Width-3)){
                    foreach($y0 in 2,($image.Height-3)){
                        $ref=$expected.GetPixel($x0+$crop.Left-$backing.Left,$y0+$crop.Top-$backing.Top)
                        $pixel=$image.GetPixel($x0,$y0)
                        foreach($ch in 'R','G','B'){
                            if([Math]::Abs([int]$pixel.$ch-$ref.$ch) -gt 6){
                                throw "The controlled backing has not reached DWM. No $Label frame saved."
                            }
                        }
                    }
                }
            }finally{$expected.Dispose()}
            $white=if($panel){Get-WhiteEdges $image $panel $crop}
            if($white.Fault){$issues.Add("$filename contains a second pair of white corners")}
            $image.Save((Join-Path $out $filename),[Drawing.Imaging.ImageFormat]::Png)
        }finally{$image.Dispose()}
    }finally{$null=[GlassScreenReference]::DeleteObject($capture)}
    $records.Add([ordered]@{
        theme=$theme;state=$Label;image=$filename;display=$internal;dpi=$display.Dpi;scale=$scale
        screen=@($screen.Left,$screen.Top,$screen.Width,$screen.Height)
        crop=@($crop.Left,$crop.Top,$crop.Width,$crop.Height);trigger=@($TriggerX,$TriggerY)
        panel=if($panel){@($panel.Left,$panel.Top,$panel.Width,$panel.Height)}
        webView=$Dom;edgeScan=$white
        peakScreenY=if($white -and $white.PeakRow -ge 0){$panel.Top+$white.PeakRow}
    })
    Write-Host "$filename  paired white rows $($white.PairedRows)"
}

function Get-SidebarPageState([string]$Name) {
    # Keep text, addresses, hover titles, paths and application data out of the report.
    $js=@"
(() => {
  if (!surfaceProbe.ready('$Name') || document.body.dataset.theme !== '$theme') return null;
  const panel = document.querySelector('#detail, #panel');
  const rect = panel.getBoundingClientRect();
  if ('$Name' === 'right-files') {
    if (document.querySelector('#path').textContent !== '此电脑 · 常用位置与驱动器'
         || !document.querySelector('#list .entry')) return null;
  }
  const shown = e => e.getClientRects().length > 0 && e.checkVisibility({visibilityProperty:true,opacityProperty:true});
  const controls = [...panel.querySelectorAll('button,input,select,textarea,summary')].filter(shown);
  const shortcuts = [...panel.querySelectorAll('[data-widget-page=folders] button')].filter(shown).map(e=>{
    const r=e.getBoundingClientRect();
    return [r.x,r.y,r.width,r.height].map(Math.round);
  });
  return {width:Math.round(rect.width),height:Math.round(rect.height),dpr:devicePixelRatio,
          viewport:[innerWidth,innerHeight],controls:controls.length,shortcuts};
})()
"@
    Invoke-SidebarScript $js
}

function Test-SidebarGroup([bool]$Right,[Collections.IDictionary]$Cases) {
    $side=if($right){'right'}else{'left'}
    $caption=if($right){'PrismGlass 右侧栏'}else{'PrismGlass 左侧栏'}
    $popupTitle=if($right){'PrismGlass 桌面空间'}else{'PrismGlass 侧栏详情'}
    $rail=Wait-SidebarCondition { [NativePresentationFixture]::Find($targetPid,$layer,$caption,$true) } "$side rail"
    $frame=[GlassScreenReference]::Bounds($rail)
    $anchor=Get-SidebarRect ([ComposedSidebars]::ClipBounds($rail))
    if([Math]::Abs($anchor.Width-88*$scale) -gt 2){throw "$side rail width $($anchor.Width) does not match its collapsed width $(88*$scale)"}
    $backing=[GlassScreenReference+Rect]::new($frame.Left-8,$frame.Top-8,$frame.Width+16,$frame.Height+16)
    if(!$screen.Contains($backing)){throw 'The test backing does not fit the internal display'}
    $matte=[IntPtr]::Zero
    $bridge=$null
    $bitmap=New-SidebarBacking $backing
    try{
        $guard.Guard()
        $matte=[GlassScreenReference]::Matte($backing,$bitmap)
        [ComposedSidebars]::BackWithMatte($matte,$rail)
        [GlassScreenReference]::CommitMatte($matte)
        Start-Sleep -Milliseconds 90
        Save-SidebarFrame "$side-closed" ([IntPtr]::Zero) $null 0 0
        $x=[int](($anchor.Left+$anchor.Right)/2)
        foreach($case in $Cases.GetEnumerator()){
            $state=$case.Key
            $id=$state -replace '-after-.*$',''
            $title=$case.Value[0]
            $y=$anchor.Top+[int]($case.Value[1]*$scale)
            $guard.Guard()
            [ComposedSidebars]::SelectCard($rail,$targetPid,$x,$y)
            $null=Wait-SidebarCondition {
                [NativePresentationFixture]::Find($targetPid,$layer,"$caption · $title · ",$true) -eq $rail
            } "$state selection"
            if($state -eq 'right-calculator'){
                $null=Wait-SidebarCondition {
                    !(Get-SidebarPopup) -and (Get-SidebarRect ([ComposedSidebars]::ClipBounds($rail))).Width -ge $frame.Width-1
                } 'the native calculator'
                Start-Sleep -Milliseconds 110
                Save-SidebarFrame $state ([IntPtr]::Zero) $null $x $y
                continue
            }
            $popup=Wait-SidebarCondition { Get-SidebarPopup } "$state popup"
            if(!$bridge){
                $bridge=Open-SidebarProbe
                if(!(Invoke-SidebarScript $probe)){throw 'Could not attach the installed-page measurement probe'}
            }
            foreach($sub in @($state)+@($case.Value|Select-Object -Skip 2)){
                $name=if($sub -eq $state){$id}else{$sub}
                if($sub -ne $state){
                    $action=switch($sub){
                        'left-both' { "document.querySelector('[data-tab=both]').click();true" }
                        {$_ -in 'life-garden','life-gallery','life-quote'} { "surfaceProbe.life('$sub')" }
                        default { "surfaceProbe.detail('$sub')" }
                    }
                    if(!(Invoke-SidebarScript $action)){throw "Could not enter $sub"}
                }
                $null=Wait-SidebarCondition { Get-SidebarPageState $name } "the active $name DOM"
                # Let animation and ResizeObserver complete. Two matching window
                # rectangles are required after the final subpage command.
                $null=Wait-SidebarCondition {
                    if((Get-SidebarPopup) -ne $popup){return $false}
                    $before=[GlassScreenReference]::Bounds($popup)
                    Start-Sleep -Milliseconds 145
                    [GlassScreenReference]::Bounds($popup).Equals($before) -and (Get-SidebarPopup) -eq $popup
                } "$name presentation"
                $dom=Get-SidebarPageState $name
                if(!$dom -or !$dom.controls){throw "Missing controls on $name"}
                if($id -eq 'left-folders' -and $dom.shortcuts.Count -ne 4){throw 'Expected all four shortcut buttons'}
                Save-SidebarFrame $sub $popup $dom $x $y
            }
        }
        # Both groups end on a pinned card. Select its slot again to dismiss it.
        $guard.Guard()
        [ComposedSidebars]::SelectCard($rail,$targetPid,$x,$y)
        $null=Wait-SidebarCondition {
            !(Get-SidebarPopup) -and (Get-SidebarRect ([ComposedSidebars]::ClipBounds($rail))).Equals($anchor)
        } "$side collapse"
        Start-Sleep -Milliseconds 70
        Save-SidebarFrame "$side-dismissed" ([IntPtr]::Zero) $null $x $y
    }finally{
        if($bridge){$bridge.Dispose()}
        if($matte -ne [IntPtr]::Zero){$null=[GlassScreenReference]::DestroyWindow($matte)}
        $null=[GlassScreenReference]::DeleteObject($bitmap)
    }
}

# The trigger positions use the default order from Rail::slot in physical monitor scale.
# Move directly between different heights. In particular, do not dismiss the previous
# page before opening Folders, which would mask stale corners after an HWND resize.
$leftCases=[ordered]@{
    'left-folders'=@('常用位置',373)
    'left-focus'=@('专注',301)
    'left-folders-after-focus'=@('常用位置',373)
    'left-performance'=@('性能',517)
    'left-folders-after-performance'=@('常用位置',373)
}
$rightCases=[ordered]@{
    'right-notes'=@('随手记',129)
    'right-tasks'=@('待办',203)
}
if(!$Basic){
    $leftCases+=[ordered]@{
        'left-network'=@('网络',51,'left-both')
        'left-battery'=@('电池',107)
        'left-weather'=@('天气',157)
        'left-music'=@('音乐',229,'left-lyrics','left-style','left-motion')
        'left-folders-after-music'=@('常用位置',373)
        'left-tools'=@('工具',445)
        'left-garden'=@('生活',589,'life-garden','life-gardentools','life-gallery','life-quote')
        'left-folders-after-quote'=@('常用位置',373)
    }
    $rightCases+=[ordered]@{
        'right-countdown'=@('倒计时',277)
        'right-links'=@('收藏链接',351)
        'right-quota'=@('Codex 周额度',55)
        'right-manage'=@('管理',480,'right-trail','right-rightcards','right-leftcards','right-files')
    }
    # The native calculator takes keyboard focus when its slot opens.
    if($InternalOnlyUnattended){
        $rightCases['right-notes-after-manage']=@('随手记',129)
    }else{
        $rightCases['right-calculator']=@('计算器',425)
        $rightCases['right-notes-after-calculator']=@('随手记',129)
    }
}

$complete=$false
try {
    foreach($theme in $Themes){
        $guard.Guard()
        if([ComposedSidebars]::InternalDisplay() -ne $internal){throw 'Display configuration changed'}
        $profileName='sidebar-qa-'+[guid]::NewGuid().ToString('N')
        $profilePath=(New-Item -ItemType Directory -Path (Join-Path $work $profileName)).FullName
        $app=$null
        $owner=[IntPtr]::Zero
        try{
            $id=[GlassScreenReference]::DisplayPath($internal)
            $appearance=@{
                theme=$theme;liveGlassBackground=$false;reducedMotion=$false
                sidebars=@{$id=@{left=$true;right=$true;leftAutoHide=$false;rightAutoHide=$false}}
            }
            $appearance|ConvertTo-Json -Depth 4|Set-Content -LiteralPath (Join-Path $profilePath 'appearance.json') -Encoding utf8NoBOM
            if($Scene -ne 'Reference'){Write-SidebarScene}
            $si=[Diagnostics.ProcessStartInfo]::new($entry)
            $si.UseShellExecute=$false
            $si.CreateNoWindow=$true
            $si.RedirectStandardOutput=$true
            $si.RedirectStandardError=$true
            $si.Environment['PRISMGLASS_SIDEBAR_QA']='1'
            $si.Environment['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS']='--remote-debugging-address=127.0.0.1 --remote-debugging-port=0'
            foreach($arg in '--monitor','internal','--fixture-wallpaper','--data-dir',$profilePath){$si.ArgumentList.Add($arg)}
            $guard.Guard()
            $app=[Diagnostics.Process]::Start($si)
            $stdout=$app.StandardOutput.ReadToEndAsync()
            $stderr=$app.StandardError.ReadToEndAsync()
            $owner=Wait-SidebarCondition { [GlassScreenReference]::Owner($profilePath) } 'test host'
            [uint32]$targetPid=0
            $null=[GlassScreenReference]::GetWindowThreadProcessId($owner,[ref]$targetPid)
            $dock=Wait-SidebarCondition {
                if([NativePresentationFixture]::Find($targetPid,$layer,'PrismGlass 正在开启桌面',$true) -eq [IntPtr]::Zero){
                    [NativePresentationFixture]::Find($targetPid,$layer,'PrismGlass Dock',$true)
                }
            } 'startup handoff'
            $display=[NativePresentationFixture]::GetMonitor($dock)
            if($display.Device -ne $internal){throw 'Host is not on the intended internal display'}
            $area=$display.Bounds
            $screen=Get-SidebarRect @($area.Left,$area.Top,$area.Right,$area.Bottom)
            # At 1600 px integer division returns an Int32, selecting Clamp(int)
            # and rounding the upper limit of 1.25 down to 1.
            $scale=[Math]::Clamp([Math]::Min(($screen.Height-240)/680.0,($screen.Width-48)/852.0),0.5,1.25)
            if(!$Basic){
                $signal=Join-Path $profilePath 'sidebar-qa-ready.txt'
                if(!(Test-Path -LiteralPath $signal -PathType Leaf) -or [IO.File]::ReadAllText($signal).Trim() -ne '1'){
                    throw 'Missing opt-in to public sample data. Refusing to open data-bearing panels.'
                }
            }
            if('Left' -in $Sides){Test-SidebarGroup $false $leftCases}
            if('Right' -in $Sides){Test-SidebarGroup $true $rightCases}
        }catch{
            $issues.Add($_.Exception.Message)
            throw
        }finally{
            if($app){
                if(!$app.HasExited){
                    if(!$owner){$owner=[GlassScreenReference]::Owner($profilePath)}
                    if($owner -ne [IntPtr]::Zero){[NativePresentationFixture]::CloseWindow($owner)}
                    if(!$app.WaitForExit(6500)){$app.Kill($true);$app.WaitForExit()}
                }
                $app.Dispose()
            }
            # Only remove the fresh per-run disposable browser data and profile.
            $item=Get-Item -LiteralPath $profilePath -Force
            if($item.Name -ne $profileName -or $item.Parent.FullName -ne $work -or
                $item.FullName -ne $profilePath -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){
                throw 'Unexpected test profile location'
            }
            for($n=0;$n -lt 40;$n++){
                try{Remove-Item -LiteralPath $item.FullName -Recurse -Force -ErrorAction Stop;break}
                catch{if($n -eq 39){throw};Start-Sleep -Milliseconds 250}
            }
            if(Test-Path -LiteralPath $profilePath){throw 'Test profile still exists'}
        }
    }
    $complete=$true
}finally{
    $guard.Dispose()
    [ordered]@{
        executable=$entry;basic=[bool]$Basic;allFramesCaptured=$complete;issues=$issues
        passed=($complete -and !$issues.Count)
        scene=$Scene;matchedBacking=($Scene -ne 'Reference');themes=$Themes;sides=$Sides
        internalOnlyUnattended=$InternalOnlyUnattended.IsPresent
        omittedCases=@(if($InternalOnlyUnattended -and !$Basic -and 'Right' -in $Sides){'right-calculator';'right-notes-after-calculator'})
        method='Physical BitBlt after DwmFlush. Known opaque backing with checked borders. Input messages sent to host-owned sidebar slots. Embedded page navigation uses a private loopback WebView2 endpoint.'
        coordinateSystem='Internal display physical pixels. Rectangles are x, y, width, height. PeakRow is relative to panel top.'
        cornerCriterion='Each RGB channel >= 248, channel span <= 4. At least 4 white pixels at each panel edge in two consecutive interior rows, excluding outer top and bottom corners.'
        records=$records
    }|ConvertTo-Json -Depth 12|Set-Content -LiteralPath $report -Encoding utf8NoBOM
}
if($issues.Count){throw ($issues -join [Environment]::NewLine)}
Write-Output "Checked $($records.Count) physical sidebar frames. See $report"
