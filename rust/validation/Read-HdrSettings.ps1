param([string]$Output, [switch]$OpenPage, [switch]$BothDisplays)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$uia = [Windows.Automation.AutomationElement]
$scope = [Windows.Automation.TreeScope]
$all = [Windows.Automation.Condition]::TrueCondition
function SettingsWindow {
    foreach ($window in $uia::RootElement.FindAll($scope::Children, $all)) {
        try {$view=$window.Current} catch [Windows.Automation.ElementNotAvailableException] {continue}
        if(!$view.ProcessId){continue}
        $process = Get-Process -Id $view.ProcessId -ErrorAction SilentlyContinue
        if ($process.ProcessName -eq 'SystemSettings' -or ($view.ClassName -eq 'ApplicationFrameWindow' -and $view.Name -in '设置','Settings')) {return $window}
    }
}
function ReadControls($window) {
    foreach ($element in $window.FindAll($scope::Descendants, $all)) {
        $control = $element.Current
        $type = $control.ControlType.ProgrammaticName -replace '^ControlType\.', ''
        if ($type -eq 'Slider' -or $type -eq 'ComboBox' -or $control.Name -match 'HDR|SDR|Q27G2S|内置显示|内部显示|内建显示') {
            $details = [ordered]@{type=$type; name=$control.Name; id=$control.AutomationId}
            $pattern = $null
            if ($type -eq 'Slider' -and $element.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$pattern)) {
                $range=$pattern.Current
                $details.range=@($range.Minimum,$range.Maximum); $details.value=$range.Value; $details.readOnly=$range.IsReadOnly
            }
            [pscustomobject]$details
        }
    }
}
function TargetPicker($window) {
    $id='SystemSettings_Display_AdvancedDisplaySettingsTargetSelection_ComboBox'
    $condition=[Windows.Automation.PropertyCondition]::new($uia::AutomationIdProperty,$id)
    $window.FindFirst($scope::Descendants,$condition)
}
function TargetChoices($picker) {
    $expand=$picker.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern)
    if($expand.Current.ExpandCollapseState -eq 'Collapsed'){$expand.Expand()}
    $items=[Windows.Automation.PropertyCondition]::new($uia::ControlTypeProperty,[Windows.Automation.ControlType]::ListItem)
    $picker.FindAll($scope::Descendants,$items)
}
function SelectTarget($window,[string]$label) {
    $picker=TargetPicker $window
    $matches=@(TargetChoices $picker | Where-Object {$_.Current.Name -ceq $label})
    if($matches.Count -ne 1){throw "Cannot uniquely select the Windows display named $label"}
    # Only the page's monitor picker is changed. RangeValuePattern is strictly read-only here.
    $matches[0].GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $expand=$picker.GetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern)
    if($expand.Current.ExpandCollapseState -eq 'Expanded'){$expand.Collapse()}
}
function ReadSelected($window,[string]$label) {
    $until=[DateTime]::UtcNow.AddSeconds(4)
    $prior=''
    do {
        Start-Sleep -Milliseconds 220
        $selected=@((TargetPicker $window).GetCurrentPattern([Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        $current=@(ReadControls $window)
        $values=@($current | Where-Object {$_.id -eq 'SystemSettings_Display_AdvancedColorBrightnessSlider_Slider'})
        if($selected.Count -eq 1 -and $selected[0].Current.Name -ceq $label -and $values.Count -eq 1){
            $headings=@($current | Where-Object {$_.type -eq 'Text' -and $_.name -match '^(HDR|SDR) 内容亮度$'} | Select-Object -ExpandProperty name -Unique)
            $reading=[pscustomobject]@{display=$label;headings=$headings;slider=$values[0]}
            $sample=$reading | ConvertTo-Json -Depth 4 -Compress
            if($sample -ceq $prior){return $reading}
            $prior=$sample
        }
    } while([DateTime]::UtcNow -lt $until)
    throw "Windows did not report the HDR content slider for $label"
}
$window=SettingsWindow
$opened=$null -eq $window
try {
    if ($opened -or $OpenPage) {
        $uri = [Diagnostics.ProcessStartInfo]::new('ms-settings:display-hdr')
        $uri.UseShellExecute=$true
        $null=[Diagnostics.Process]::Start($uri)
    }
    $deadline=[DateTime]::UtcNow.AddSeconds(10)
    do {
        $window=SettingsWindow
        $controls=if($window){@(ReadControls $window)}else{@()}
        if (@($controls | Where-Object {$_.type -eq 'Slider' -and ($_.name + $_.id) -match 'HDR|SDR|WhiteLevel'}).Count) {break}
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $deadline)
    $report=[ordered]@{measuredAt=[DateTimeOffset]::Now.ToString('o'); uri='ms-settings:display-hdr'; launched=($opened -or $OpenPage.IsPresent); controls=@($controls)}
    if($BothDisplays){
        $picker=TargetPicker $window
        $selected=@($picker.GetCurrentPattern([Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        if($selected.Count -ne 1){throw 'No unique previous selection to restore'}
        $previous=$selected[0].Current.Name
        try {
            $names=@(TargetChoices $picker | ForEach-Object {$_.Current.Name} | Sort-Object -Unique)
            if($names.Count -lt 2){throw 'The Windows HDR page did not enumerate two displays'}
            $report.displays=@(foreach($name in $names){SelectTarget $window $name; ReadSelected $window $name})
        } finally {SelectTarget $window $previous}
        $report.restored=(ReadSelected $window $previous).display
    }
    $json=$report | ConvertTo-Json -Depth 5
    if($Output){[IO.File]::WriteAllText([IO.Path]::GetFullPath($Output),$json)}
    $json
    if (!@($controls | Where-Object {$_.type -eq 'Slider' -and ($_.name + $_.id) -match 'HDR|SDR|WhiteLevel'}).Count) {throw 'Windows HDR content slider was not present in the observed Settings window'}
} finally {
    if($window -and $opened){$close=$null; if($window.TryGetCurrentPattern([Windows.Automation.WindowPattern]::Pattern,[ref]$close)){$close.Close()}}
}
