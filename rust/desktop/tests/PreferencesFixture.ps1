# Invoked by TestIsolatedHost.ps1 -Preferences after creating its private profile.
if (!('PrismGlassPreferencesWindow' -as [type])) {
 Add-Type @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
public static class PrismGlassPreferencesWindow {
 [StructLayout(LayoutKind.Sequential)]
 public struct Rect { public int Left, Top, Right, Bottom; }
 [StructLayout(LayoutKind.Sequential)]
 struct MonitorInfo { public uint Size; public Rect Monitor, Work; public uint Flags; }
 [DllImport("user32.dll")] static extern bool GetMonitorInfoW(IntPtr monitor,ref MonitorInfo value);
 public static Rect WorkArea(IntPtr window) {
  var info=new MonitorInfo {Size=(uint)Marshal.SizeOf<MonitorInfo>()};
  if (!GetMonitorInfoW(MonitorFromWindow(window,2),ref info)) throw new InvalidOperationException("Cannot read monitor work area");
  return info.Work;
 }
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr hwnd,uint flags);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd,out Rect rect);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd,out Rect rect);
 [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
 [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
 [DllImport("user32.dll", SetLastError=true)] static extern IntPtr GetThreadDesktop(uint threadId);
 [DllImport("user32.dll", SetLastError=true)] static extern bool SetThreadDesktop(IntPtr desktop);
 [DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
 [DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
 [DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc,IntPtr bitmap);
 [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr bitmap);
 [DllImport("gdi32.dll")] static extern bool GdiFlush();
 [DllImport("gdi32.dll")] static extern IntPtr CreateDIBSection(IntPtr dc,ref BitmapHeader info,uint usage,out IntPtr pixels,IntPtr section,uint offset);
 [StructLayout(LayoutKind.Sequential)]
 struct BitmapHeader { public uint Size; public int Width, Height; public ushort Planes, Bits;
  public uint Compression, ImageSize; public int XPerMeter, YPerMeter; public uint Used, Important; }
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd,IntPtr insert,int x,int y,int w,int h,uint flags);
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr hwnd,int id);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd,uint message,IntPtr wp,IntPtr lp);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd,uint message,IntPtr wp,IntPtr lp);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr hwnd,uint message,IntPtr wp,StringBuilder text);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr hwnd,StringBuilder text,int capacity);
 public static string Title(IntPtr hwnd) {
  var value=new StringBuilder(256);
  GetWindowTextW(hwnd,value,value.Capacity);
  return value.ToString();
 }
 public static bool Search(IntPtr hwnd,string text) {
  return SendMessageW(hwnd,0x0c,IntPtr.Zero,new StringBuilder(text))!=IntPtr.Zero;
 }
 public static string[] Rows(IntPtr list) {
  var count=SendMessageW(list,0x18b,IntPtr.Zero,IntPtr.Zero).ToInt32();
  var rows=new string[count];
  for (int i=0;i<count;i++) {
   var value=new StringBuilder(256);
   if (SendMessageW(list,0x189,(IntPtr)i,value).ToInt32()<0) throw new InvalidOperationException("List box text unavailable");
   rows[i]=value.ToString();
  }
  return rows;
 }
 static bool Painted(IntPtr pixels,int width,int height) {
  for (int y=12;y<height;y+=31)
   for (int x=12;x<width;x+=29)
    if ((Marshal.ReadInt32(pixels,(y*width+x)*4)&0x00ffffff)!=0) return true;
  return false;
 }
 static byte[] DrawClient(IntPtr window) {
  if (!GetClientRect(window,out var rect)) throw new InvalidOperationException("Client area unavailable");
  int width=rect.Right, height=rect.Bottom, stride=(width*3+3)&~3;
  var header=new BitmapHeader{Size=40,Width=width,Height=-height,Planes=1,Bits=32};
  IntPtr dc=CreateCompatibleDC(IntPtr.Zero);
  if (dc==IntPtr.Zero) throw new InvalidOperationException("Cannot allocate an offscreen DC");
  IntPtr bitmap=CreateDIBSection(dc,ref header,0,out var pixels,IntPtr.Zero,0);
  if (bitmap==IntPtr.Zero) { DeleteDC(dc); throw new InvalidOperationException("Cannot allocate the offscreen DIB"); }
  IntPtr prior=SelectObject(dc,bitmap);
  try {
   PrintWindow(window,dc,3);
   GdiFlush();
   if (!Painted(pixels,width,height)) {
    SendMessageW(window,0x317,dc,(IntPtr)0x1c);
    GdiFlush();
   }
   if (!Painted(pixels,width,height)) throw new InvalidOperationException("Settings HWND returned no painted pixels");
   byte[] rgba=new byte[width*height*4];
   Marshal.Copy(pixels,rgba,0,rgba.Length);
   using (var stream=new MemoryStream())
   using (var file=new BinaryWriter(stream)) {
    file.Write((ushort)0x4d42); file.Write(54+stride*height); file.Write(0); file.Write(54);
    file.Write(40); file.Write(width); file.Write(-height); file.Write((ushort)1); file.Write((ushort)24);
    file.Write(0); file.Write(stride*height); file.Write(0); file.Write(0); file.Write(0); file.Write(0);
    var row=new byte[stride];
    for (int y=0;y<height;y++) {
     for (int x=0;x<width;x++) Buffer.BlockCopy(rgba,(y*width+x)*4,row,x*3,3);
     file.Write(row);
    }
    return stream.ToArray();
   }
  } finally { SelectObject(dc,prior); DeleteObject(bitmap); DeleteDC(dc); }
 }
 public static byte[] Capture(IntPtr desktop,IntPtr window) {
  byte[] bitmap=null; Exception error=null;
  var reader=new Thread(()=> {
   var original=GetThreadDesktop(GetCurrentThreadId());
   if (original==IntPtr.Zero || !SetThreadDesktop(desktop)) {
    error=new InvalidOperationException("Cannot attach the capture thread to the private desktop ("+Marshal.GetLastWin32Error()+")");
    return;
   }
   SetThreadDpiAwarenessContext((IntPtr)(-4));
   try { bitmap=DrawClient(window); }
   catch (Exception e) { error=e; }
   finally { SetThreadDesktop(original); }
  }){IsBackground=true};
  reader.Start();
  if (!reader.Join(5000)) throw new TimeoutException("Settings capture timed out");
  if (error!=null) throw error;
  return bitmap;
 }
}
'@
}
Add-Type -AssemblyName System.Drawing.Common

function Wait-PreferencesCheck([scriptblock]$Check, [string]$Description) {
 $timer = [Diagnostics.Stopwatch]::StartNew()
 do {
  if (& $Check) { return }
  Start-Sleep -Milliseconds 35
 } while ($timer.Elapsed.TotalSeconds -lt 8)
 throw $Description
}

function Window-Bounds([IntPtr]$Window) {
 $rect = [PrismGlassPreferencesWindow+Rect]::new()
 if (![PrismGlassPreferencesWindow]::GetWindowRect($Window,[ref]$rect)) { throw 'Cannot read fixture bounds' }
 $rect
}

function Post-PreferencesMessage([IntPtr]$Window, [uint32]$Message, [int]$Action, [IntPtr]$Control) {
 if (![PrismGlassPreferencesWindow]::PostMessageW($Window,$Message,[IntPtr]$Action,$Control)) {
  throw 'Cannot post a native settings action'
 }
}

function Select-Category([IntPtr]$Window, [IntPtr]$Navigation, [int]$Index, [string]$Name) {
 $result = [PrismGlassPreferencesWindow]::SendMessageW($Navigation,0x186,[IntPtr]$Index,[IntPtr]::Zero)
 if ($result.ToInt32() -ne $Index) { throw "Cannot select the $Name category" }
 Post-PreferencesMessage $Window 0x111 (0x10000+205) $Navigation
 Wait-PreferencesCheck { [PrismGlassPreferencesWindow]::Title($Window).EndsWith($Name) } "Did not activate the $Name category"
}

function Save-PreferencesWindow([IntPtr]$Desktop, [IntPtr]$Window, [string]$Name) {
 # The Host schedules the glass background separately from the synchronous control layout.
 Start-Sleep -Milliseconds 350
 $buffer = [PrismGlassPreferencesWindow]::Capture($Desktop,$Window)
 $stream = [IO.MemoryStream]::new($buffer)
 try {
  $image = [Drawing.Bitmap]::FromStream($stream)
  try {
   $sample = [Collections.Generic.HashSet[int]]::new()
   for ($y=12; $y -lt $image.Height; $y+=31) {
    for ($x=12; $x -lt $image.Width; $x+=29) { [void]$sample.Add($image.GetPixel($x,$y).ToArgb()) }
   }
   if ($sample.Count -lt 8) { throw 'The owned HWND returned an empty settings render' }
   $image.Save((Join-Path $out $Name),[Drawing.Imaging.ImageFormat]::Png)
   "$Name $($image.Width)×$($image.Height)"
  } finally { $image.Dispose() }
 } finally { $stream.Dispose() }
}

function Assert-PreferencesControls([IntPtr]$Window, [int[]]$Ids) {
 $outer = Window-Bounds $Window
 foreach ($id in $Ids) {
  $control = [PrismGlassPreferencesWindow]::GetDlgItem($Window,$id)
  if ($control -eq [IntPtr]::Zero -or ![PrismGlassPreferencesWindow]::IsWindowVisible($control)) {
   throw "Native settings control $id is missing"
  }
  $bounds = Window-Bounds $control
  if ($bounds.Left -lt $outer.Left -or $bounds.Top -lt $outer.Top -or
      $bounds.Right -gt $outer.Right -or $bounds.Bottom -gt $outer.Bottom -or
      $bounds.Right -le $bounds.Left -or $bounds.Bottom -le $bounds.Top) {
   throw "Native settings control $id is clipped by the window"
  }
 }
}

$checks = [Collections.Generic.List[string]]::new()
$inspect = [Action[IntPtr,uint32]] {
 param([IntPtr]$Desktop,[uint32]$HostId)
 $dpiContext = [PrismGlassPreferencesWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
 try {
  Wait-PreferencesCheck {
   $dock = [PrismGlassIsolatedHost]::FindOwned($Desktop,$HostId,'PrismGlassRustDesktopLayer','PrismGlass Dock')
   if ($dock -eq [IntPtr]::Zero -or ![PrismGlassPreferencesWindow]::IsWindowVisible($dock)) { return $false }
   # The normal host discards settings commands until the selected screen finishes its handoff.
   Post-PreferencesMessage $dock 0x111 16 ([IntPtr]::Zero)
   $settings = [PrismGlassIsolatedHost]::FindOwned($Desktop,$HostId,'PrismGlassRustSettings',$null)
   $settings -ne [IntPtr]::Zero -and [PrismGlassPreferencesWindow]::IsWindowVisible($settings)
  } 'The normal Host did not open Settings on the selected display'
  $dock = [PrismGlassIsolatedHost]::FindOwned($Desktop,$HostId,'PrismGlassRustDesktopLayer','PrismGlass Dock')
  $settings = [PrismGlassIsolatedHost]::FindOwned($Desktop,$HostId,'PrismGlassRustSettings',$null)
  $inner = [PrismGlassPreferencesWindow]::MonitorFromWindow($dock,0)
  if ($inner -eq [IntPtr]::Zero -or [PrismGlassPreferencesWindow]::MonitorFromWindow($settings,0) -ne $inner) {
   throw 'Settings did not open on the same monitor as the Host Dock'
  }
  $dpi = [PrismGlassPreferencesWindow]::GetDpiForWindow($settings)
  $checks.Add("Normal Host opened native settings on the selected monitor at $dpi DPI")
  $controls = @(201..206)
  Assert-PreferencesControls $settings $controls
  $search = [PrismGlassPreferencesWindow]::GetDlgItem($settings,201)
  $results = [PrismGlassPreferencesWindow]::GetDlgItem($settings,202)
  $scale = [PrismGlassPreferencesWindow]::GetDlgItem($settings,203)
  $activate = [PrismGlassPreferencesWindow]::GetDlgItem($settings,204)
  $navigation = [PrismGlassPreferencesWindow]::GetDlgItem($settings,205)
  $categories = [PrismGlassPreferencesWindow]::Rows($navigation)
  $wanted = @('开始使用','外观','天气城市','桌面组件','Dock','歌词与媒体','显示器','截图与晾绳','本机工具','启动与更新')
  if (($categories -join '|') -ne ($wanted -join '|')) { throw "Unexpected settings categories $($categories -join ', ')" }
  if ([PrismGlassPreferencesWindow]::Title($settings) -notmatch '开始使用$') { throw 'Settings did not start on the home category' }
  $checks.Add((Save-PreferencesWindow $Desktop $settings 'settings-sky-home.png'))

  Select-Category $settings $navigation 1 '外观'
  $appearanceRows = [PrismGlassPreferencesWindow]::Rows($results)
  if ('切换主题' -notin $appearanceRows -or '天气与城市设置' -in $appearanceRows) { throw 'Appearance category contents are incorrect' }
  $checks.Add((Save-PreferencesWindow $Desktop $settings 'settings-sky-appearance.png'))
  Select-Category $settings $navigation 7 '截图与晾绳'
  $captureRows = [PrismGlassPreferencesWindow]::Rows($results)
  if ('配置截图与晾绳' -notin $captureRows -or '切换主题' -in $captureRows) { throw 'Capture category contents are incorrect' }
  $checks.Add('Verified the ten category labels and real Appearance and Capture content')

  if (![PrismGlassPreferencesWindow]::Search($search,'HDR 内容亮度')) { throw 'The edit rejected the display keywords' }
  $rows = [PrismGlassPreferencesWindow]::Rows($results)
  if ($rows.Length -ne 1 -or $rows[0] -ne '打开 Windows HDR 设置') { throw 'Global search missed the display result from another category' }
  if (![PrismGlassPreferencesWindow]::Search($search,'zzprismglassqa')) { throw 'The edit rejected the empty-result query' }
  if ([PrismGlassPreferencesWindow]::Rows($results)[0] -ne '没有匹配的设置' -or [PrismGlassPreferencesWindow]::IsWindowEnabled($activate)) {
   throw 'Empty search should disable activation'
  }
  if (![PrismGlassPreferencesWindow]::Search($search,'南昌') -or [PrismGlassPreferencesWindow]::Rows($results)[0] -ne '天气与城市设置') {
   throw 'The weather keyword did not find the city action'
  }
  Post-PreferencesMessage $activate 0xf5 0 ([IntPtr]::Zero)
  Wait-PreferencesCheck {
   $weather = [PrismGlassIsolatedHost]::FindOwned($Desktop,$HostId,'PrismGlassRustWeather',$null)
   $weather -ne [IntPtr]::Zero -and [PrismGlassPreferencesWindow]::IsWindowVisible($weather)
  } 'Open selected did not show the native weather settings window'
  $weather = [PrismGlassIsolatedHost]::FindOwned($Desktop,$HostId,'PrismGlassRustWeather',$null)
  if ([PrismGlassPreferencesWindow]::MonitorFromWindow($weather,0) -ne $inner) { throw 'Weather settings did not remain on the selected monitor' }
  $first=Window-Bounds $weather
  $work=[PrismGlassPreferencesWindow]::WorkArea($settings)
  if ([Math]::Abs(($first.Left+$first.Right)-($work.Left+$work.Right)) -gt 3 -or
      [Math]::Abs(($first.Top+$first.Bottom)-($work.Top+$work.Bottom)) -gt 3) {
   throw 'Weather did not open in the centre of the invoking display work area'
  }
  $x=$first.Left+[Math]::Min(40,[Math]::Max(0,$work.Right-$first.Right))
  $y=$first.Top+[Math]::Min(20,[Math]::Max(0,$work.Bottom-$first.Bottom))
  if (![PrismGlassPreferencesWindow]::SetWindowPos($weather,[IntPtr]::Zero,$x,$y,0,0,0x15)) {throw 'Cannot reposition fixture weather window'}
  Post-PreferencesMessage $weather 0x10 0 ([IntPtr]::Zero)
  Wait-PreferencesCheck { ![PrismGlassPreferencesWindow]::IsWindowVisible($weather) } 'Weather did not close after moving'
  Post-PreferencesMessage $activate 0xf5 0 ([IntPtr]::Zero)
  Wait-PreferencesCheck { [PrismGlassPreferencesWindow]::IsWindowVisible($weather) } 'Weather did not reopen'
  $again=Window-Bounds $weather
  if ($again.Left -ne $x -or $again.Top -ne $y) {throw 'Reopening weather lost its user-selected position on the same display'}
  Post-PreferencesMessage $weather 0x10 0 ([IntPtr]::Zero)
  Wait-PreferencesCheck { ![PrismGlassPreferencesWindow]::IsWindowVisible($weather) } 'Weather settings did not close'
  $checks.Add("Weather centred on its invoking monitor at ($($first.Left),$($first.Top)); after being moved it reopened at ($x,$y)")
  if (![PrismGlassPreferencesWindow]::Search($search,'astro') -or [PrismGlassPreferencesWindow]::Rows($results)[0] -ne '切换主题') {
   throw 'The case-insensitive Astro search missed the theme action'
  }
  $checks.Add('Verified cross-category keyword matching, the disabled empty result, and Astro search')
  Post-PreferencesMessage $search 0x100 13 ([IntPtr]::Zero)
  $appearance = Join-Path $profile 'appearance.json'
  Wait-PreferencesCheck { (Test-Path -LiteralPath $appearance) -and (Get-Content -LiteralPath $appearance -Raw | ConvertFrom-Json).theme -eq 'Astro' } 'Enter did not switch the normal Host theme'
  $listBounds=[PrismGlassPreferencesWindow+Rect]::new()
  if (![PrismGlassPreferencesWindow]::GetClientRect($results,[ref]$listBounds)) {throw 'Settings list client area is unavailable'}
  $itemHeight=[PrismGlassPreferencesWindow]::SendMessageW($results,0x1a1,[IntPtr]::Zero,[IntPtr]::Zero).ToInt32()
  $chipPoint=[IntPtr](([int]($itemHeight/2) -shl 16) -bor ($listBounds.Right-[int](38*$dpi/96)))
  foreach($expectedTheme in 'Sky','Astro') {
   Post-PreferencesMessage $results 0x201 1 $chipPoint
   Post-PreferencesMessage $results 0x202 0 $chipPoint
   Wait-PreferencesCheck { (Get-Content -LiteralPath $appearance -Raw | ConvertFrom-Json).theme -eq $expectedTheme } "Single-click settings action did not switch to $expectedTheme"
  }
  $outside=[IntPtr](([int]($itemHeight/2) -shl 16) -bor 10)
  Post-PreferencesMessage $results 0x201 1 $chipPoint
  Post-PreferencesMessage $results 0x202 0 $outside
  Post-PreferencesMessage $results 0x202 0 $chipPoint
  Start-Sleep -Milliseconds 160
  if ((Get-Content -LiteralPath $appearance -Raw | ConvertFrom-Json).theme -ne 'Astro') {throw 'Cancelled or unpaired release activated a settings action'}
  $checks.Add('The visible action on a result row switched themes in both directions with one click')
  Select-Category $settings $navigation 0 '开始使用'
  $checks.Add((Save-PreferencesWindow $Desktop $settings 'settings-astro-home.png'))

  $rowHeight = [PrismGlassPreferencesWindow]::SendMessageW($navigation,0x1a1,[IntPtr]::Zero,[IntPtr]::Zero).ToInt32()
  if ([PrismGlassPreferencesWindow]::SendMessageW($scale,0x14e,[IntPtr]3,[IntPtr]::Zero).ToInt32() -ne 3) { throw '130% is not offered by the scale control' }
  Post-PreferencesMessage $settings 0x111 (0x10000+203) $scale
  $welcome = Join-Path $profile 'welcome.json'
  Wait-PreferencesCheck { (Test-Path -LiteralPath $welcome) -and (Get-Content -LiteralPath $welcome -Raw | ConvertFrom-Json).textScale -eq 130 } '130% text scale did not persist to the private profile'
  if ([PrismGlassPreferencesWindow]::SendMessageW($navigation,0x1a1,[IntPtr]::Zero,[IntPtr]::Zero).ToInt32() -le $rowHeight) {
   throw 'The selected text scale did not increase the native navigation row'
  }
  $width = [int][Math]::Round(560*$dpi/96.0)
  $height = [int][Math]::Round(640*$dpi/96.0)
  if (![PrismGlassPreferencesWindow]::SetWindowPos($settings,[IntPtr]::Zero,0,0,$width,$height,0x16)) { throw 'Cannot resize native Settings' }
  $box = Window-Bounds $settings
  if (($box.Right-$box.Left) -ne $width -or ($box.Bottom-$box.Top) -ne $height) { throw 'Native settings frame did not resize to 560×640 DIPs' }
  Assert-PreferencesControls $settings $controls
  $checks.Add((Save-PreferencesWindow $Desktop $settings 'settings-astro-130-compact.png'))
  $checks.Add('130% persisted and increased native row height, and all controls fit the resized frame')
  Select-Category $settings $navigation 9 '启动与更新'
  if ('桌面版版本与更新状态' -notin [PrismGlassPreferencesWindow]::Rows($results)) {
   throw 'The last navigation category cannot be reached in the compact settings window'
  }
  $checks.Add('The compact navigation reached the last category and displayed its actual update actions')
  if (![PrismGlassPreferencesWindow]::SetWindowPos($settings,[IntPtr]::Zero,0,0,[int](460*$dpi/96),$height,0x16)) {throw 'Cannot resize to 460 DIPs'}
  $categoriesButton=[PrismGlassPreferencesWindow]::GetDlgItem($settings,206)
  Wait-PreferencesCheck { ![PrismGlassPreferencesWindow]::IsWindowVisible($navigation) -and [PrismGlassPreferencesWindow]::Title($categoriesButton) -eq '启动与更新' } 'Narrow category selector is missing'
  Assert-PreferencesControls $settings @(201,202,203,204,206)
  if (![PrismGlassPreferencesWindow]::Search($search,'南昌') -or [PrismGlassPreferencesWindow]::Rows($results)[0] -ne '天气与城市设置') {throw 'Compact category menu broke global search'}
  $checks.Add('At 460 DIPs the current category moved into the header and global search stayed usable at 130%')

  Post-PreferencesMessage $search 0x100 27 ([IntPtr]::Zero)
  Wait-PreferencesCheck { ![PrismGlassPreferencesWindow]::IsWindowVisible($settings) } 'Escape did not dismiss native settings'
  Post-PreferencesMessage $dock 0x111 16 ([IntPtr]::Zero)
  Wait-PreferencesCheck { [PrismGlassPreferencesWindow]::IsWindowVisible($settings) } 'The Host did not reopen the native settings instance'
  if ([PrismGlassPreferencesWindow]::SendMessageW($scale,0x147,[IntPtr]::Zero,[IntPtr]::Zero).ToInt32() -ne 3) { throw 'The reopened window dropped 130%' }
  $checks.Add('Escape dismissed settings and the normal Host reopened it with 130% retained')
 } finally {
  if ($dpiContext -ne [IntPtr]::Zero) {
   [void][PrismGlassPreferencesWindow]::SetThreadDpiAwarenessContext($dpiContext)
  }
 }
}

$log = Join-Path $out 'settings-host.txt'
$status = [PrismGlassIsolatedHost]::Preferences($exe,('PrismGlassPreferencesTest-'+$suffix),$profile,$log,$inspect,!$PreferencesOnActiveDisplays)
if ($status) { throw "The normal Host exited with code $status" }
$checks.Add('The normal Host exited through WM_CLOSE with code zero')
[ordered]@{
 measuredAt=[DateTimeOffset]::Now.ToString('o')
 executable=$exe
 executableWrittenAt=(Get-Item -LiteralPath $exe).LastWriteTime.ToString('o')
 launch=if($PreferencesOnActiveDisplays){'Normal Host on active displays with fixture wallpaper on an unswitched non-input Windows desktop'}else{'Normal Host with --monitor internal and fixture wallpaper on an unswitched non-input Windows desktop'}
 checks=@($checks)
} | ConvertTo-Json -Depth 4 | Tee-Object -FilePath (Join-Path $out 'settings-results.json')
