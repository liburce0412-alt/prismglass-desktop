param(
    [ValidateSet('Build','Verify','Start','Status','Tone','FocusEditor','Close')][string]$Action = 'Build',
    [string]$Display = 'Q27G2S',
    [ValidatePattern('^[A-Za-z0-9-]{1,22}$')][string]$Marker = 'PG-LAN',
    [string]$StatePath,
    [switch]$Compact,
    [switch]$PlayOnce
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$destination = Join-Path $repo 'artifacts/prismglass-rust-desktop/phone-edit'
$null = [IO.Directory]::CreateDirectory($destination)
$executable = Join-Path $destination 'PhoneEditTarget.exe'
$sourceFile = Join-Path $PSScriptRoot 'PhoneEditTarget.cs'

function Build-Target {
    $compiler = Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
    $compilerArguments = @('/nologo','/target:winexe','/platform:x64',"/out:$executable",
        '/r:System.Windows.Forms.dll','/r:System.Drawing.dll','/r:System.Web.Extensions.dll',$sourceFile)
    $messages = & $compiler @compilerArguments
    if ($LASTEXITCODE) { throw ($messages -join [Environment]::NewLine) }
}

function Select-Target {
    if ($Display -match '^(?:\\\\\.\\)?(DISPLAY[0-9]+)$') {
        return @{ source = ('\\.\' + $Matches[1].ToUpperInvariant()); label = $Display }
    }
    $live = & python -X utf8 (Join-Path $repo 'rust/validation/physical_displays.py')
    if ($LASTEXITCODE) { throw '活动显示查询失败。可用已核实的 Windows DISPLAY 编号。' }
    $targets = ($live | ConvertFrom-Json).targets
    $selected = if ($Display -eq 'internal') {
        @($targets | Where-Object output -in 'internal','DisplayPort embedded')
    } else {
        @($targets | Where-Object name -eq $Display)
    }
    if ($selected.Count -ne 1 -or !$selected[0].desktop) { throw "找不到唯一活动屏幕 $Display" }
    if (@($targets | Where-Object source -eq $selected[0].source).Count -ne 1) {
        throw '复制的输出共享同一桌面，无法单独放置测试窗。'
    }
    return @{ source = $selected[0].source; label = $selected[0].name }
}

function Start-Target([string]$Mode, [string]$Report, $Screen) {
    $start = [Diagnostics.ProcessStartInfo]::new($executable)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    foreach ($argument in @($Mode, $Report, $Marker, $Screen.source, $Screen.label,
        [string][int]$Compact.IsPresent, [string][int]$PlayOnce.IsPresent)) {
        $start.ArgumentList.Add($argument)
    }
    return [Diagnostics.Process]::Start($start)
}

if ($Action -eq 'Build') {
    Build-Target
    Get-Item -LiteralPath $executable | Select-Object FullName, Length
    return
}
if (!$StatePath) {
    if ($Action -in 'Status','Tone','FocusEditor','Close') { throw '需要本次启动返回的 -StatePath。' }
    $StatePath = Join-Path $destination ($Action.ToLowerInvariant() + '-' + [guid]::NewGuid().ToString('N') + '.json')
}
$StatePath = [IO.Path]::GetFullPath($StatePath)
if ((Split-Path -Parent $StatePath) -ne $destination -or [IO.Path]::GetExtension($StatePath) -ne '.json') {
    throw "测试状态文件应位于 $destination"
}

if ($Action -in 'Status','Tone','FocusEditor','Close') {
    $state = Get-Content -LiteralPath $StatePath -Raw | ConvertFrom-Json
    if ($Action -eq 'Status') { $state | ConvertTo-Json -Depth 5; return }
    if ($state.closed) { $state | ConvertTo-Json -Depth 5; return }
    $process = Get-Process -Id $state.pid -ErrorAction Stop
    try {
        if ($process.Path -ne $executable -or $process.MainWindowTitle -cne $state.title -or
            $process.MainWindowHandle.ToInt64() -ne $state.hwnd) {
            throw '进程和窗口标识与本次夹具不符。'
        }
        if ($Action -in 'Tone','FocusEditor') {
            Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
            $automation=[Windows.Automation.AutomationElement]
            $window=$automation::FromHandle($process.MainWindowHandle)
            if ($Action -eq 'FocusEditor') {
                $editor=$automation::FromHandle([IntPtr]$state.editorHwnd)
                if ($editor.Current.ProcessId -ne $process.Id -or $editor.Current.ClassName -ne 'Edit') {throw '未找到本次测试的文字框。'}
                if (!(New-Object -ComObject WScript.Shell).AppActivate($process.Id)) {throw '测试窗口未能切到前台。'}
                $editor.SetFocus()
                return
            }
            $button=$window.FindFirst([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.PropertyCondition]::new($automation::NameProperty,'测试短音'))
            if (!$button -or $button.Current.ProcessId -ne $process.Id) {throw '未找到本次测试的短音按钮。'}
            $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
            return
        }
        if (!$process.CloseMainWindow() -or !$process.WaitForExit(4000)) { throw '测试窗未正常关闭。' }
        Get-Content -LiteralPath $StatePath -Raw
    } finally { $process.Dispose() }
    return
}

if (Test-Path -LiteralPath $StatePath) { throw "状态文件已存在，请使用本次独立路径 $StatePath" }
if ($Action -eq 'Verify') {
    Build-Target
    $process = Start-Target 'verify' $StatePath @{ source = 'fixture'; label = 'hidden verification' }
    try {
        if (!$process.WaitForExit(5000)) { $process.Kill(); throw '隐藏验证超时。' }
        if ($process.ExitCode) { throw "隐藏验证返回 $($process.ExitCode)。" }
        Get-Content -LiteralPath $StatePath -Raw
    } finally { $process.Dispose() }
    return
}

if (!(Test-Path -LiteralPath $executable) -or (Get-Item -LiteralPath $sourceFile).LastWriteTimeUtc -gt
    (Get-Item -LiteralPath $executable).LastWriteTimeUtc) { Build-Target }
$screen = Select-Target
$point = Start-Target 'start' $StatePath $screen
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(8)
    while (!(Test-Path -LiteralPath $StatePath) -and !$point.HasExited -and [DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 45
    }
    if (!(Test-Path -LiteralPath $StatePath)) {
        if (!$point.HasExited) { $point.Kill(); throw '测试窗启动超时。' }
        throw "测试窗启动返回 $($point.ExitCode)，请核对屏幕 $($screen.source)。"
    }
    $published = Get-Content -LiteralPath $StatePath -Raw | ConvertFrom-Json
    [pscustomobject]@{ statePath=$StatePath; processId=$published.pid; title=$published.title;
        display=$published.display; source=$published.source; bounds=$published.bounds; editorHwnd=$published.editorHwnd } |
        ConvertTo-Json -Depth 5
} finally { $point.Dispose() }
