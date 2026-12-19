param([string]$Executable, [switch]$InstalledUpdate)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out = Join-Path $repo 'artifacts/prismglass-rust-desktop'
if (!$Executable) { $Executable = Join-Path $out 'target/debug/prismglass-desktop.exe' }
$exe = (Resolve-Path -LiteralPath $Executable).Path
$root = Join-Path $out ('native-smoke-'+[guid]::NewGuid().ToString('N'))
$profile = Join-Path $root 'profile'
New-Item -ItemType Directory -Path $root | Out-Null

if (!('PrismGlassSmokeWindow' -as [type])) {
 Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class PrismGlassSmokeWindow {
 [StructLayout(LayoutKind.Sequential)] public struct RECT {public int left,top,right,bottom;}
 delegate bool Enumerate(IntPtr hwnd, IntPtr data);
 [DllImport("user32.dll")] static extern bool EnumWindows(Enumerate cb, IntPtr data);
 [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr root, Enumerate cb, IntPtr data);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint owner);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder value, int size);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowTextW(IntPtr hwnd, StringBuilder value, int size);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd,out RECT rect);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd,IntPtr insert,int x,int y,int width,int height,uint flags);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd,IntPtr dc,uint flags);
 [DllImport("user32.dll")] public static extern bool RedrawWindow(IntPtr hwnd,IntPtr box,IntPtr region,uint flags);
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent, int id);
 [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr hwnd, uint message, IntPtr wp, IntPtr lp);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern bool SetWindowTextW(IntPtr hwnd, string value);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr hwnd, uint message, IntPtr wp, StringBuilder lp);
 public static string FirstRow(IntPtr list) {
  var label=new StringBuilder(512); SendMessageW(list,0x189,IntPtr.Zero,label); return label.ToString();
 }
 public static bool SetControlText(IntPtr control, string value) {
  return SendMessageW(control,0x000c,IntPtr.Zero,new StringBuilder(value)) != IntPtr.Zero;
 }
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wp, IntPtr lp);
 public static IntPtr Find(int pid, string prefix) {
  IntPtr found=IntPtr.Zero;
  EnumWindows((h,p)=>{
   uint owner; GetWindowThreadProcessId(h,out owner); if (owner!=pid) return true;
   var name=new StringBuilder(256); GetClassNameW(h,name,name.Capacity);
   if (!name.ToString().StartsWith(prefix,StringComparison.Ordinal)) return true;
   found=h; return false;
  },IntPtr.Zero);
  return found;
 }
 public static string Title(IntPtr hwnd) {
  var title=new StringBuilder(256); GetWindowTextW(hwnd,title,title.Capacity); return title.ToString();
 }
 public static string DialogText(IntPtr hwnd) {
  var text=new StringBuilder();
  EnumChildWindows(hwnd,(child,data)=>{
   var caption=new StringBuilder(1024);
   SendMessageW(child,0x000d,(IntPtr)caption.Capacity,caption);
   text.AppendLine(caption.ToString());
   return true;
  },IntPtr.Zero);
  return text.ToString();
 }
}
'@
}
Add-Type -AssemblyName System.Drawing.Common

function Wait-Find($Process, $Class, [switch]$Ready, [switch]$Visible) {
 $deadline=(Get-Date).AddSeconds(8)
 do {
  if ($Process.HasExited) { throw "Preview process exited with $($Process.ExitCode)" }
  $handle=[PrismGlassSmokeWindow]::Find($Process.Id,$Class)
  if ($handle -ne [IntPtr]::Zero -and (!$Ready -or [PrismGlassSmokeWindow]::Title($handle).EndsWith('100%')) -and
      (!$Visible -or [PrismGlassSmokeWindow]::IsWindowVisible($handle))) { return $handle }
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 throw "Preview did not publish $Class"
}

function Close-Owned($Process, $Window) {
 if ($Process -and !$Process.HasExited) {
  if ($Window -ne [IntPtr]::Zero) { [PrismGlassSmokeWindow]::PostMessageW($Window,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null }
  if (!$Process.WaitForExit(4500)) { Stop-Process -Id $Process.Id }
 }
}

function Save-OwnedWindow($Window, [string]$File) {
 $box=[PrismGlassSmokeWindow+RECT]::new()
 if(![PrismGlassSmokeWindow]::GetWindowRect($Window,[ref]$box)){throw 'Fixture bounds unavailable'}
 if(![PrismGlassSmokeWindow]::RedrawWindow($Window,[IntPtr]::Zero,[IntPtr]::Zero,0x185)){
  throw 'Cannot refresh the fixture and its native controls'
 }
 $picture=[Drawing.Bitmap]::new(($box.right-$box.left),($box.bottom-$box.top))
 try {
  $paint=[Drawing.Graphics]::FromImage($picture)
  try {
   $dc=$paint.GetHdc()
   try { if(![PrismGlassSmokeWindow]::PrintWindow($Window,$dc,0)){throw 'Cannot draw the fixture'} }
   finally { $paint.ReleaseHdc($dc) }
  } finally { $paint.Dispose() }
  $picture.Save((Join-Path $out $File),[Drawing.Imaging.ImageFormat]::Png)
 } finally { $picture.Dispose() }
}

function Save-SettingsWindow($Window, [int]$Width, [string]$File) {
 if(![PrismGlassSmokeWindow]::SetWindowPos($Window,[IntPtr]::Zero,0,0,$Width,640,0x16)){
  throw 'Cannot resize the settings fixture'
 }
 $box=[PrismGlassSmokeWindow+RECT]::new()
 if(![PrismGlassSmokeWindow]::GetWindowRect($Window,[ref]$box) -or ($box.right-$box.left) -ne $Width){
  throw "Settings fixture did not reach width $Width"
 }
 $field=[PrismGlassSmokeWindow+RECT]::new()
 $searchBox=[PrismGlassSmokeWindow]::GetDlgItem($Window,201)
 if(![PrismGlassSmokeWindow]::GetWindowRect($searchBox,[ref]$field) -or
     $field.right -ge $box.right -or ($field.right-$field.left) -lt 96){
  throw 'Settings search did not reflow within the resized window'
 }
 $nav=[PrismGlassSmokeWindow]::GetDlgItem($Window,205)
 if ($nav -ne [IntPtr]::Zero -and [PrismGlassSmokeWindow]::IsWindowVisible($nav)) {
   $rail=[PrismGlassSmokeWindow+RECT]::new()
   if (![PrismGlassSmokeWindow]::GetWindowRect($nav,[ref]$rail) -or
       ($field.left -lt $rail.right -and $field.right -gt $rail.left -and
        $field.top -lt $rail.bottom -and $field.bottom -gt $rail.top)){
     throw 'Settings search overlaps the category navigation'
   }
 }
 foreach ($id in 201..204) {
   $control=[PrismGlassSmokeWindow]::GetDlgItem($Window,$id)
   $bounds=[PrismGlassSmokeWindow+RECT]::new()
   if (![PrismGlassSmokeWindow]::IsWindowVisible($control) -or
       ![PrismGlassSmokeWindow]::GetWindowRect($control,[ref]$bounds) -or
       $bounds.left -lt $box.left -or $bounds.top -lt $box.top -or
       $bounds.right -gt $box.right -or $bounds.bottom -gt $box.bottom -or
       $bounds.right -le $bounds.left -or $bounds.bottom -le $bounds.top) {
     throw "Settings control $id does not fit the resized window"
   }
 }
 Save-OwnedWindow $Window $File
}

$first=$null
$firstWindow=[IntPtr]::Zero
$separate=$null
$separateWindow=[IntPtr]::Zero
try {
 $argument='--preview --fixture-wallpaper --data-dir "'+$profile+'"'
 $first=Start-Process -FilePath $exe -ArgumentList $argument -WindowStyle Hidden -PassThru
 $firstWindow=Wait-Find $first 'PrismGlassRustPreview-' -Ready
 Start-Sleep -Milliseconds 400
 $repeat=Start-Process -FilePath $exe -ArgumentList $argument -WindowStyle Hidden -PassThru
 if (!$repeat.WaitForExit(4500)) { Stop-Process -Id $repeat.Id; throw 'Second instance did not yield' }
 if ($repeat.ExitCode -or $first.HasExited) { throw 'Preview single-instance handshake failed' }
 Write-Output 'PASS repeated launch forwards to the live preview'
 $separate=Start-Process -FilePath $exe -ArgumentList ('--preview --fixture-wallpaper --data-dir "'+(Join-Path $root 'another-profile')+'"') -WindowStyle Hidden -PassThru
 $separateWindow=Wait-Find $separate 'PrismGlassRustPreview-' -Ready
 if ($firstWindow -eq $separateWindow) { throw 'Isolated profile reused another preview window' }
 Close-Owned $separate $separateWindow
 Write-Output 'PASS independent profile creates an independent preview'

 foreach ($choice in @(@(2,'left'),@(3,'right'),@(1,'bottom'))) {
  [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]$choice[0],[IntPtr]::Zero) | Out-Null
  $deadline=(Get-Date).AddSeconds(3)
  do {
   $file = Get-ChildItem -LiteralPath $profile -Filter 'dock-*.json' -File -ErrorAction SilentlyContinue | Select-Object -First 1
   $edge = if ($file) { (Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json).edge } else { '' }
   if ($edge -eq $choice[1]) { break }
   Start-Sleep -Milliseconds 60
  } while ((Get-Date) -lt $deadline)
  if ($edge -ne $choice[1]) { throw "Dock did not save $($choice[1])" }
 }
 Write-Output 'PASS all three Dock placements through the native command handler'

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]14,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $dock=Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
  if($dock.enabled -eq $false){break}
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 if($dock.enabled -ne $false){throw 'Dock off state was not saved'}
 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]15,[IntPtr]::Zero) | Out-Null
 $margin=Wait-Find $first '#32770' -Visible
 if([PrismGlassSmokeWindow]::Title($margin) -ne 'Dock 边距'){throw 'Unexpected margin dialog'}
 $inputBox=[PrismGlassSmokeWindow]::GetDlgItem($margin,1001)
 if($inputBox -eq [IntPtr]::Zero){throw 'Dock margin input is missing'}
 if(![PrismGlassSmokeWindow]::SetControlText($inputBox,'201')){throw 'Cannot enter the invalid test margin'}
 [PrismGlassSmokeWindow]::SendMessageW($margin,0x111,[IntPtr]1,[IntPtr]::Zero) | Out-Null
 if(![PrismGlassSmokeWindow]::IsWindowVisible($margin)){throw 'Dock margin accepted an out-of-range value'}
 if(![PrismGlassSmokeWindow]::SetControlText($inputBox,'62')){throw 'Cannot enter the test margin'}
 [PrismGlassSmokeWindow]::PostMessageW($margin,0x111,[IntPtr]1,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $dock=Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
  if($dock.edgeOffset -eq 62){break}
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 if($dock.edgeOffset -ne 62 -or $dock.enabled -ne $false){throw 'Dock margin edit lost a setting'}
 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]14,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $dock=Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
  if($dock.enabled -eq $true){break}
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 if($dock.enabled -ne $true -or $dock.edgeOffset -ne 62){throw 'Dock on state lost the saved margin'}
 Write-Output 'PASS per-display Dock toggle and native margin dialog validated and saved'

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]30,[IntPtr]::Zero) | Out-Null
 $update=Wait-Find $first '#32770' -Visible
 if([PrismGlassSmokeWindow]::Title($update) -ne 'PrismGlass 桌面版更新'){throw 'Desktop update status entry did not open'}
 $updateText=[PrismGlassSmokeWindow]::DialogText($update)
 $expected=if($InstalledUpdate){'自动检查已'}else{'独立更新器可从正式安装目录使用'}
 if(!$updateText.Contains($expected)){throw "Unexpected desktop update status: $updateText"}
 [PrismGlassSmokeWindow]::PostMessageW($update,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 while([PrismGlassSmokeWindow]::IsWindowVisible($update) -and (Get-Date) -lt $deadline){
  Start-Sleep -Milliseconds 30
 }
 if([PrismGlassSmokeWindow]::IsWindowVisible($update)){throw 'Desktop update status did not close'}
 Write-Output 'PASS native desktop version and update-status command opened'

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]6,[IntPtr]::Zero) | Out-Null
 $weather=Wait-Find $first 'PrismGlassRustWeather' -Visible
 [PrismGlassSmokeWindow]::PostMessageW($weather,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
 Write-Output 'PASS native weather and city panel opened'

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]12,[IntPtr]::Zero) | Out-Null
 $apps=Wait-Find $first 'PrismGlassRustAppCenter' -Visible
 $list=[PrismGlassSmokeWindow]::GetDlgItem($apps,104)
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $count=[PrismGlassSmokeWindow]::SendMessageW($list,0x18b,[IntPtr]::Zero,[IntPtr]::Zero).ToInt64()
  if($count -gt 0){break}
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 if ($count -le 0) { throw 'Native App Center did not display Windows Start menu entries' }
 $firstLabel=[PrismGlassSmokeWindow]::FirstRow($list)
 if(!$firstLabel){throw 'Native App Center has an empty selected label'}
 $search=[PrismGlassSmokeWindow]::GetDlgItem($apps,103)
 [PrismGlassSmokeWindow]::SetWindowTextW($search,$firstLabel) | Out-Null
 $found=[PrismGlassSmokeWindow]::SendMessageW($list,0x18b,[IntPtr]::Zero,[IntPtr]::Zero).ToInt64()
 if($found -lt 1 -or $found -gt $count){throw 'App Center search did not find the selected label'}
 [PrismGlassSmokeWindow]::PostMessageW($apps,0x111,[IntPtr]105,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $config=(Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json)
  $pin=$config.order | Where-Object shortcut | Select-Object -First 1
  if($pin){break}
  Start-Sleep -Milliseconds 50
 } while ((Get-Date) -lt $deadline)
 if(!$pin){throw 'App Center did not persist the selected shortcut'}
 [PrismGlassSmokeWindow]::PostMessageW($apps,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
 Write-Output "PASS native App Center loaded $count Windows shortcuts, searched and pinned a selection"

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]5,[IntPtr]::Zero) | Out-Null
 $shelf=Wait-Find $first 'PrismGlassScreenshotShelf' -Visible
 Write-Output 'PASS native screenshot shelf opened'
 [PrismGlassSmokeWindow]::PostMessageW($shelf,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]18,[IntPtr]::Zero) | Out-Null
 $backlight=Wait-Find $first 'PrismGlassRustBacklight' -Visible
 $level=[PrismGlassSmokeWindow]::GetDlgItem($backlight,303)
 $apply=[PrismGlassSmokeWindow]::GetDlgItem($backlight,301)
 if(!$level -or !$apply){throw 'Native backlight controls missing'}
 $deadline=(Get-Date).AddSeconds(10)
 do {
  $backlightText=[PrismGlassSmokeWindow]::DialogText($backlight)
  if(!$backlightText.Contains('正在读取设备背光')){break}
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 if($backlightText.Contains('正在读取设备背光')){throw 'Backlight read did not finish'}
 if([PrismGlassSmokeWindow]::IsWindowEnabled($apply)){throw 'Backlight offered an unchanged or unread value for application'}
 $hasReading=$backlightText -match '设备读回 (\d+)%'
 if($hasReading) {
  $actual=[int]$Matches[1]
  Save-OwnedWindow $backlight 'backlight-native.png'
  $device=[PrismGlassSmokeWindow]::Title($backlight)
  $testLevel=if($actual -lt 100){$actual+1}else{$actual-1}
  [PrismGlassSmokeWindow]::SendMessageW($level,0x405,[IntPtr]1,[IntPtr]$testLevel) | Out-Null
  [PrismGlassSmokeWindow]::SendMessageW($backlight,0x114,[IntPtr]0,$level) | Out-Null
  if(![PrismGlassSmokeWindow]::IsWindowEnabled($apply)){throw 'A verified reading did not enable the changed setting'}
  Write-Output ("PASS native backlight read-only · $device · " + ($backlightText -split '\r?\n' | Where-Object {$_ -like '设备读回*'} | Select-Object -First 1))
 } else {
  Write-Output ("PASS native backlight kept Apply unavailable · " + ($backlightText -split '\r?\n' | Where-Object {$_} | Select-Object -First 1))
 }
 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x7e,[IntPtr]0,[IntPtr]0) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $invalid=[PrismGlassSmokeWindow]::DialogText($backlight).Contains('显示器连接已变化')
  if($invalid){break}
  Start-Sleep -Milliseconds 40
 } while ((Get-Date) -lt $deadline)
 if(!$invalid -or [PrismGlassSmokeWindow]::IsWindowEnabled($apply)){throw 'Backlight retained a stale target after topology change'}
 [PrismGlassSmokeWindow]::PostMessageW($backlight,0x10,[IntPtr]::Zero,[IntPtr]::Zero) | Out-Null
 Write-Output 'PASS display-change notification canceled the selected backlight target'

 [PrismGlassSmokeWindow]::PostMessageW($firstWindow,0x111,[IntPtr]16,[IntPtr]::Zero) | Out-Null
 $settings=Wait-Find $first 'PrismGlassRustSettings' -Visible
 $search=[PrismGlassSmokeWindow]::GetDlgItem($settings,201)
 $list=[PrismGlassSmokeWindow]::GetDlgItem($settings,202)
 $scale=[PrismGlassSmokeWindow]::GetDlgItem($settings,203)
 if(!$search -or !$list -or !$scale){throw 'Native settings controls are missing'}
 Save-SettingsWindow $settings 980 'welcome-sky-wide.png'
 if(![PrismGlassSmokeWindow]::SetControlText($search,'向左')){throw 'Settings search rejected the query'}
 $resultCount=[PrismGlassSmokeWindow]::SendMessageW($list,0x18b,[IntPtr]::Zero,[IntPtr]::Zero).ToInt64()
 if($resultCount -ne 1 -or ![PrismGlassSmokeWindow]::FirstRow($list).Contains('左侧')){throw 'Settings search missed the Dock action'}
 [PrismGlassSmokeWindow]::PostMessageW($search,0x100,[IntPtr]13,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 do {
  $dock=Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json
  if($dock.edge -eq 'left'){break}
  Start-Sleep -Milliseconds 60
 } while ((Get-Date) -lt $deadline)
 if($dock.edge -ne 'left'){throw 'Keyboard activation did not change the Dock edge'}
 Write-Output 'PASS native settings search opened a real Dock action via Enter'

 [PrismGlassSmokeWindow]::SendMessageW($scale,0x14e,[IntPtr]3,[IntPtr]::Zero) | Out-Null
 [PrismGlassSmokeWindow]::PostMessageW($settings,0x111,[IntPtr](0x10000+203),$scale) | Out-Null
 $scaleFile=Join-Path $profile 'welcome.json'
 $deadline=(Get-Date).AddSeconds(3)
 while(!(Test-Path -LiteralPath $scaleFile) -and (Get-Date) -lt $deadline){Start-Sleep -Milliseconds 30}
 if((Get-Content -LiteralPath $scaleFile -Raw | ConvertFrom-Json).textScale -ne 130){throw 'Settings text enlargement did not save'}
 Save-SettingsWindow $settings 560 'welcome-sky-narrow.png'
 if(![PrismGlassSmokeWindow]::SetControlText($search,'Astro')){throw 'Cannot search for Astro'}
 [PrismGlassSmokeWindow]::PostMessageW($search,0x100,[IntPtr]13,[IntPtr]::Zero) | Out-Null
 Start-Sleep -Milliseconds 200
 if(![PrismGlassSmokeWindow]::SetControlText($search,'')){throw 'Cannot clear the settings query'}
 Save-SettingsWindow $settings 560 'welcome-astro-narrow.png'
 Save-SettingsWindow $settings 980 'welcome-astro-wide.png'
 [PrismGlassSmokeWindow]::PostMessageW($search,0x100,[IntPtr]27,[IntPtr]::Zero) | Out-Null
 $deadline=(Get-Date).AddSeconds(3)
 while([PrismGlassSmokeWindow]::IsWindowVisible($settings) -and (Get-Date) -lt $deadline){Start-Sleep -Milliseconds 30}
 if([PrismGlassSmokeWindow]::IsWindowVisible($settings)){throw 'Escape did not close settings'}
 Write-Output 'PASS settings accepted 130% text, drew Sky and Astro at 560/980 px, and closed via Escape'

 Close-Owned $first $firstWindow
 if (!$first.HasExited -or $first.ExitCode) { throw 'Preview did not shut down cleanly' }
}
finally {
 Close-Owned $separate $separateWindow
 Close-Owned $first $firstWindow
 $resolved=(Resolve-Path -LiteralPath $root).Path
 if ((Split-Path -Parent $resolved) -ne $out -or (Split-Path -Leaf $resolved) -notmatch '^native-smoke-[0-9a-f]{32}$') {
  throw 'Unexpected preview smoke test directory'
 }
 Remove-Item -LiteralPath $resolved -Recurse -Force
}
