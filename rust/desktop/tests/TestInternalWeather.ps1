param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$entry = (Resolve-Path -LiteralPath $Executable).Path
$output = [IO.Path]::GetFullPath($OutputDirectory)
$profile = Join-Path $output 'profile'
if (Test-Path -LiteralPath $profile) { throw 'Select a new test directory for the empty-cache check.' }
$null = [IO.Directory]::CreateDirectory($profile)
Add-Type -Path (Join-Path $PSScriptRoot 'NativePresentationFixture.cs')
Add-Type -AssemblyName System.Drawing.Common
Add-Type @'
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
public static class WeatherReview {
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageTimeoutW")] static extern IntPtr WriteText(IntPtr w, uint m, IntPtr wp, string s, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageTimeoutW")] static extern IntPtr ReadText(IntPtr w, uint m, IntPtr wp, StringBuilder s, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint="SendMessageTimeoutW")] static extern IntPtr Message(IntPtr w, uint m, IntPtr wp, IntPtr lp, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out NativeRect bounds);
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [StructLayout(LayoutKind.Sequential)] public struct NativeRect { public int Left, Top, Right, Bottom; }
    public static IntPtr FindOwner(string path) {
        ulong key = 0xcbf29ce484222325UL;
        foreach (byte ch in Encoding.UTF8.GetBytes(Path.GetFullPath(path).Replace('/', '\\').ToLowerInvariant()))
            key = unchecked((key ^ ch) * 0x100000001b3UL);
        return FindWindowW("PrismGlassRustDesktopHost-" + key.ToString("x16"), "PrismGlass 桌面");
    }
    public static void SetQuery(IntPtr edit, string city) {
        if (edit == IntPtr.Zero || WriteText(edit, 12, IntPtr.Zero, city, 2, 1000, out var result) == IntPtr.Zero || result == IntPtr.Zero)
            throw new InvalidOperationException("Cannot enter the city in the native search field.");
    }
    public static bool HasSelectedCity(IntPtr list) {
        return list != IntPtr.Zero && Message(list, 0x188, IntPtr.Zero, IntPtr.Zero, 2, 1000, out var result) != IntPtr.Zero && result.ToInt64() >= 0;
    }
    public static string Labels(IntPtr dialog) {
        var labels = new List<string>();
        IntPtr child = IntPtr.Zero;
        while ((child = FindWindowExW(dialog, child, "Static", null)) != IntPtr.Zero) {
            var text = new StringBuilder(2048);
            if (ReadText(child, 13, (IntPtr)text.Capacity, text, 2, 1000, out var result) != IntPtr.Zero && text.Length != 0)
                labels.Add(text.ToString());
        }
        return string.Join(Environment.NewLine, labels);
    }
}
'@
function Wait-Weather([scriptblock]$Check, [string]$Message, [int]$Seconds = 20) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        $result = & $Check
        if ($result -and ($result -isnot [IntPtr] -or $result.ToInt64() -ne 0)) { return $result }
        if ($process.HasExited) { throw "The launched application exited ($($process.ExitCode)). $Message $($errors.GetAwaiter().GetResult())" }
        Start-Sleep -Milliseconds 120
    } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    throw $Message
}
$dpi = [WeatherReview]::SetThreadDpiAwarenessContext([IntPtr](-4))
$owner = [IntPtr]::Zero
$start = [Diagnostics.ProcessStartInfo]::new($entry)
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardOutput = $true
$start.RedirectStandardError = $true
foreach ($arg in '--monitor','internal','--data-dir',$profile) { $start.ArgumentList.Add($arg) }
$process = [Diagnostics.Process]::Start($start)
$stdout = $process.StandardOutput.ReadToEndAsync()
$errors = $process.StandardError.ReadToEndAsync()
try {
    $owner = Wait-Weather { [WeatherReview]::FindOwner($profile) } 'The desktop owner did not appear.'
    [uint32]$hostId = 0
    $null = [WeatherReview]::GetWindowThreadProcessId($owner,[ref]$hostId)
    $dock = Wait-Weather {
        if (![NativePresentationFixture]::Find($hostId,'PrismGlassRustDesktopLayer','PrismGlass 正在开启桌面',$true).ToInt64()) {
            [NativePresentationFixture]::Find($hostId,'PrismGlassRustDesktopLayer','PrismGlass Dock',$true)
        }
    } 'The opening did not hand over to the internal Dock.' 45
    $screen = [NativePresentationFixture]::GetMonitor($dock)
    [NativePresentationFixture]::Command($owner,6)
    $weather = Wait-Weather { [NativePresentationFixture]::Find($hostId,'PrismGlassRustWeather','PrismGlass · 天气',$true) } 'The weather panel did not open.'
    if ([NativePresentationFixture]::GetMonitor($weather).Device -ne $screen.Device) { throw 'Weather and Dock appeared on different screens.' }
    $edit = [WeatherReview]::FindWindowExW($weather,[IntPtr]::Zero,'Edit',$null)
    $list = [WeatherReview]::FindWindowExW($weather,[IntPtr]::Zero,'ListBox',$null)
    [WeatherReview]::SetQuery($edit,'南昌')
    [NativePresentationFixture]::Command($weather,2)
    $null = Wait-Weather { [WeatherReview]::HasSelectedCity($list) } 'The city search did not select a result.'
    [NativePresentationFixture]::Command($weather,3)
    $report = Wait-Weather {
        $labels = [WeatherReview]::Labels($weather)
        if ($labels -match '南昌' -and $labels -match '来源 微软天气' -and $labels -match '湿度' -and $labels -match '°C') { $labels }
    } 'The empty-cache native panel did not show the MSN reading for Nanchang.' 45
    $bounds = [WeatherReview+NativeRect]::new()
    if (![WeatherReview]::GetWindowRect($weather,[ref]$bounds)) { throw 'The visible weather panel has no bounds.' }
    $bitmap = [Drawing.Bitmap]::new($bounds.Right - $bounds.Left,$bounds.Bottom - $bounds.Top)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try { $graphics.CopyFromScreen($bounds.Left,$bounds.Top,0,0,$bitmap.Size) } finally { $graphics.Dispose() }
        $bitmap.Save((Join-Path $output 'weather-panel.png'),[Drawing.Imaging.ImageFormat]::Png)
    } finally { $bitmap.Dispose() }
    [ordered]@{capturedAt=[DateTimeOffset]::Now.ToString('o'); entry=$entry; host=(Get-Process -Id $hostId).Path; monitor=$screen.Device; dpi=$screen.Dpi; refreshHz=$screen.Hz; panel=$report} |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'weather-panel.json') -Encoding utf8NoBOM
    $report
} finally {
    if ($owner -eq [IntPtr]::Zero) { $owner = [WeatherReview]::FindOwner($profile) }
    if (!$process.HasExited -and $owner -ne [IntPtr]::Zero) { [NativePresentationFixture]::CloseWindow($owner) }
    if (!$process.WaitForExit(10000)) { $process.Kill($true); $process.WaitForExit() }
    [IO.File]::WriteAllText((Join-Path $output 'host.txt'),$stdout.GetAwaiter().GetResult())
    [IO.File]::WriteAllText((Join-Path $output 'errors.txt'),$errors.GetAwaiter().GetResult())
    $process.Dispose()
    if ($dpi -ne [IntPtr]::Zero) { $null = [WeatherReview]::SetThreadDpiAwarenessContext($dpi) }
}
