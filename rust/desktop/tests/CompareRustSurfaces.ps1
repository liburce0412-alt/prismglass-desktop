# Recombine the two software-captured layers at native resolution for inspection.
# This is a diagnostic of geometry and ink. It does not capture DWM or an input desktop.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InputDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.Drawing
$root = (Resolve-Path -LiteralPath $InputDirectory).Path
$composited = Join-Path $root 'composited'
[void](New-Item -Path $composited -ItemType Directory -Force)
function Read-Report([string]$Name) {
    Get-Content -LiteralPath (Join-Path $root $Name) -Raw | ConvertFrom-Json -AsHashtable
}
function Get-Offset([double]$Coordinate) {
    [int][Math]::Round($Coordinate,[MidpointRounding]::AwayFromZero)
}
function Measure-Delta([object[]]$New,[object[]]$Old) {
    if ($New.Count -ne 4 -or $Old.Count -ne 4) {throw 'Expected x, y, width, height'}
    for ($i=0;$i -lt 4;$i++) { [Math]::Round(($New[$i] - $Old[$i]),2) }
}
$reports = @(Get-ChildItem -LiteralPath (Join-Path $root 'glass') -Filter '*-layout.json' -File)
if (!$reports.Count) {throw 'No glass captures found'}
$result = foreach ($report in $reports) {
    $layout = Get-Content -LiteralPath $report.FullName -Raw | ConvertFrom-Json -AsHashtable
    $prefix = $layout.prefix
    if ($prefix -notmatch '^(sky|astro)-x-?\d+-y-?\d+-\d+dpi$') {throw "Unexpected fixture prefix $prefix"}
    $top = Read-Report "glass/$prefix-top-geometry.json"
    $reference = Read-Report "reference-2.0.1/$prefix-measurements.json"
    $embedded = @{}
    foreach ($side in @('left','right')) {
        $surface = Read-Report "embedded/$prefix-$side-measurements.json"
        foreach ($frame in @($surface,$reference)) {
            if (($frame.screen -join ',') -ne ($layout.screen -join ',') -or $frame.dpi -ne $layout.dpi -or $frame.theme -ne $layout.theme) {
                throw "Mismatched screen/DPI/theme in fixture $prefix"
            }
        }
        foreach ($record in $surface.captures) {
            $record['measurements']="embedded/$prefix-$side-measurements.json"
            $embedded[$record.id] = $record
        }
    }
    if ($reference.captures.Count -ne 31 -or $layout.panels.Count -ne 20 -or $top.Count -ne 3 -or $embedded.Count -ne 27) {
        throw "Incomplete set for $prefix"
    }
    foreach ($page in $reference.captures) {
        $label = $page.id
        if ($label -notmatch '^(left|right|life|top)-[a-z]+$') {throw "Unknown surface $label"}
        $path = "$prefix-$label.png"
        $output = Join-Path $composited $path
        $layerId = switch -Regex ($label) {
            '^left-(lyrics|style|motion)$' {'left-music'}
            '^life-gardentools$' {'life-garden'}
            '^right-(trail|leftcards|rightcards|files)$' {'right-manage'}
            default {$label}
        }
        $surface = $layout.panels[$layerId]
        $panel = if ($surface) { $surface.panel } else { $top[$label] }
        $record = $embedded[$label]
        $glass = [Drawing.Bitmap]::FromFile((Join-Path $root "glass/$prefix-$layerId.png"))
        try {
            $offset = $null
            $drawn = $null
            $ink = $null
            if ($record) {
                $ink = [Drawing.Bitmap]::FromFile((Join-Path $root "embedded/$path"))
                try {
                    $x = (Get-Offset ($panel[0] + $layout.screen[0])) - $layout.screen[0] - $surface.layer[0]
                    $y = (Get-Offset ($panel[1] + $layout.screen[1])) - $layout.screen[1] - $surface.layer[1]
                    $offset = @($x,$y)
                    $drawn = @($ink.Width,$ink.Height)
                    if ([Math]::Abs($panel[2]-$ink.Width) -gt 2 -or [Math]::Abs($panel[3]-$ink.Height) -gt 2 -or
                        $x -lt 0 -or $y -lt 0 -or $ink.Width+$x -gt $glass.Width+2 -or $ink.Height+$y -gt $glass.Height+2) {
                        throw "$path content ($($drawn -join ', ')) does not fit the backing surface ($($panel -join ', '))"
                    }
                    $graphics = [Drawing.Graphics]::FromImage($glass)
                    try {
                        $graphics.DrawImageUnscaled($ink,[int]$x,[int]$y)
                    } finally { $graphics.Dispose() }
                } finally { $ink.Dispose() }
            } elseif ($label -notmatch '^top-|^right-calculator$') {
                throw "Missing embedded content for $path"
            }
            $glass.Save($output,[Drawing.Imaging.ImageFormat]::Png)
            [pscustomobject][ordered]@{
                fixture=$prefix
                id=$label
                build=$reference.build
                webview2=$reference.webview2
                screen=$layout.screen
                dpi=$layout.dpi
                theme=$layout.theme
                installed=$page.panel
                rust=$panel
                delta=@(Measure-Delta $panel $page.panel)
                embeddedOffset=$offset
                embeddedRasterSize=$drawn
                embeddedPanel=if ($record) {$record.panel} else {$null}
                controlMeasurements=if ($record) {$record.measurements} else {$null}
                installedImage="reference-2.0.1/$prefix-$label-crop.png"
                rustImage="composited/$path"
                rustSource=if ($record) {'D3D11 glass and WebView2 content at their physical pixel offsets'} else {'D3D11 and Direct2D'}
            }
        } finally { $glass.Dispose() }
    }
}
if ($result.Count -ne $reports.Count*31) {throw 'Incomplete comparison'}
$result | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $root 'surface-comparison.json') -Encoding utf8NoBOM
# Every thumbnail has the same scale. Keep full-resolution sources next to it.
foreach ($display in $result | Group-Object fixture) {
    $side = @($display.Group | Where-Object id -NotLike 'top-*')
    $sheet = [Drawing.Bitmap]::new(1430,2030)
    $canvas = [Drawing.Graphics]::FromImage($sheet)
    $font = [Drawing.Font]::new('Segoe UI',10)
    try {
        $canvas.Clear([Drawing.Color]::FromArgb(56,77,106))
        $canvas.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        for ($n=0;$n -lt $side.Count;$n++) {
            $item=$side[$n]
            $x=8+($n%5)*283
            $y=4+[int][Math]::Floor($n/5)*336
            $canvas.DrawString($item.id,$font,[Drawing.Brushes]::White,$x,$y)
            $image=[Drawing.Bitmap]::FromFile((Join-Path $root $item.rustImage))
            try {
                $factor=[Math]::Min(0.365,269/$image.Width)
                $canvas.DrawImage($image,$x,($y+22),[int]($image.Width*$factor),[int]($image.Height*$factor))
            } finally {$image.Dispose()}
        }
        $sheet.Save((Join-Path $root ($display.Name+'-overview.png')),[Drawing.Imaging.ImageFormat]::Png)
    } finally {$canvas.Dispose();$font.Dispose();$sheet.Dispose()}
}
Write-Output "$($result.Count) views across $($reports.Count) display/theme combinations. Delta is Rust minus installed in physical pixels."
$result | Group-Object id | ForEach-Object {
    [pscustomobject]@{ Id=$_.Name; Frames=$_.Count; Delta=(($_.Group | ForEach-Object { $_.delta -join ', ' } | Select-Object -Unique) -join ' / ') }
} | Format-Table -AutoSize
