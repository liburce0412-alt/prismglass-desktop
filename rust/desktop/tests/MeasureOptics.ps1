param([string]$Ffmpeg = 'ffmpeg.exe',[string]$OutputRoot)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out = if($OutputRoot){ (Resolve-Path -LiteralPath $OutputRoot).Path }else{
    (Resolve-Path -LiteralPath (Join-Path $repo 'artifacts/prismglass-rust-desktop/optical')).Path
}
$fixture = Get-Content -Raw -LiteralPath (Join-Path $out fixture.json) | ConvertFrom-Json
$webgl = Get-Content -Raw -LiteralPath (Join-Path $out legacy-renderer.json) | ConvertFrom-Json
$materials = @('A','B','C','D','E','F','G','H','I','J','custom')

Add-Type -AssemblyName System.Drawing.Common
$null = [Drawing.Bitmap]
Add-Type -ReferencedAssemblies @(
    [Drawing.Bitmap].Assembly.Location, [Drawing.Color].Assembly.Location,
    [Drawing.Rectangle].Assembly.Location,
    [System.Runtime.InteropServices.Marshal].Assembly.Location,
    ([Reflection.Assembly]::Load('System.Private.Windows.GdiPlus')).Location,
    ([Reflection.Assembly]::Load('System.Private.Windows.Core')).Location
) -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class OpticalDifference
{
    private static byte[] Pixels(Bitmap bitmap)
    {
        var area = new Rectangle(0, 0, bitmap.Width, bitmap.Height);
        var image = bitmap.LockBits(area, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        try
        {
            var result = new byte[bitmap.Width * bitmap.Height * 4];
            for (int row = 0; row < bitmap.Height; row++)
                Marshal.Copy(IntPtr.Add(image.Scan0, row * image.Stride), result, row * bitmap.Width * 4, bitmap.Width * 4);
            return result;
        }
        finally { bitmap.UnlockBits(image); }
    }

    public static double[] Measure(string first, string second, int x, int y, int width, int height)
    {
        using (var a = new Bitmap(first))
        using (var b = new Bitmap(second))
        {
            if (a.Size != b.Size || x < 0 || y < 0 || x + width > a.Width || y + height > a.Height)
                throw new ArgumentException("Comparison bounds or image sizes do not match");
            byte[] basePixels = Pixels(a), otherPixels = Pixels(b);
            var histogram = new int[256];
            double sum = 0;
            int exact = 0;
            for (int row = y; row < y + height; row++)
                for (int column = x; column < x + width; column++)
                {
                    int offset = (row * a.Width + column) * 4;
                    int maximum = 0;
                    for (int channel = 0; channel < 3; channel++)
                    {
                        int difference = Math.Abs(basePixels[offset + channel] - otherPixels[offset + channel]);
                        histogram[difference]++;
                        maximum = Math.Max(maximum, difference);
                        sum += difference;
                    }
                    if (maximum == 0) exact++;
                }
            double p95 = width * height * 3 * 0.95;
            int count = 0;
            int value = 0;
            for (; value < 255; value++)
            {
                count += histogram[value];
                if (count >= p95) break;
            }
            return new double[] {sum / (width * height * 3), value, 100.0 * exact / (width * height)};
        }
    }
}
'@

function Get-Difference([string]$Old, [string]$New, [int[]]$Area) {
    $numbers = [OpticalDifference]::Measure(
        (Join-Path $out "$Old.png"), (Join-Path $out "$New.png"),
        $Area[0], $Area[1], $Area[2], $Area[3]
    )
    [ordered]@{ mean = [Math]::Round($numbers[0], 3); p95 = $numbers[1]; exactPixelsPercent = [Math]::Round($numbers[2], 2) }
}

$crop = [int[]]$fixture.crop
$plate = [int[]]$fixture.plate
$full = [int[]]@(0,0,$crop[2],$crop[3])
$body = [int[]]@(($plate[0] - $crop[0] + 45),($plate[1] - $crop[1] + 17),($plate[2] - 90),($plate[3] - 34))
$rim = [int[]]@(($plate[0] - $crop[0] + 45),($plate[1] - $crop[1] + 2),($plate[2] - 90),14)
$static = foreach ($theme in @('sky','astro')) {
    foreach ($material in $materials) {
        $old = "legacy-$theme-$material"
        $new = "rust-$theme-$material"
        [ordered]@{ theme=$theme; material=$material; crop=(Get-Difference $old $new $full); body=(Get-Difference $old $new $body); topRim=(Get-Difference $old $new $rim) }
    }
}
$motion = foreach ($material in @('G','I','J','custom')) {
    foreach ($sample in $fixture.samples) {
        $frame = '{0:D2}' -f [int]$sample
        $old = "legacy-motion-$material-$frame"
        $new = "rust-motion-$material-$frame"
        [ordered]@{
            material=$material; frame=$sample; elapsedMs=$sample*$fixture.timestepMs
            oldToRust=(Get-Difference $old $new $full)
            legacyChange=(Get-Difference "legacy-motion-$material-00" $old $full)
            rustChange=(Get-Difference "rust-motion-$material-00" $new $full)
        }
    }
}
function Get-Percentile([double[]]$Values, [double]$Percentile) {
    [Array]::Sort($Values)
    $Values[[Math]::Max(0, [Math]::Ceiling($Values.Length * $Percentile) - 1)]
}
$measurements = [ordered]@{
    nativeBackend=$fixture.backend
    legacyBackend=$webgl.renderer
    units='8-bit RGB channel difference after compositing over the same wallpaper. No DWM or physical presentation measurements.'
    resolution=@($fixture.width,$fixture.height)
    crop=$crop
    bodySample=$body
    topRimSample=$rim
    originalRepeat=(Get-Difference 'legacy-sky-I' 'legacy-sky-I-repeat' $full)
    originalRepaint=(Get-Difference 'legacy-sky-I' 'legacy-sky-I-repaint' $full)
    static=$static
    motion=$motion
    cpuSubmitMs=@{ p50=(Get-Percentile $fixture.timing.submitMs 0.5); p95=(Get-Percentile $fixture.timing.submitMs 0.95) }
    cpuWithSynchronizedReadbackMs=@{ p50=(Get-Percentile $fixture.timing.readbackMs 0.5); p95=(Get-Percentile $fixture.timing.readbackMs 0.95) }
    monitorSceneIsolation=$fixture.monitorSceneIsolation
    negativeOriginAnd125DpiCropEquality=$fixture.negativeOriginAnd125DpiCropEquality
    viewportMaximumChannelDifference=$fixture.viewportMaximumChannelDifference
    viewportDifferentChannels=$fixture.viewportDifferentChannels
    zeroOpacityClearsLayer=$fixture.zeroOpacityClearsLayer
}
$measurements | ConvertTo-Json -Depth 9 | Set-Content -LiteralPath (Join-Path $out comparison.json) -Encoding utf8

$width = $crop[2]
$height = $crop[3]
$gap = 12
$titleHeight = 38
$labelHeight = 26
$ink = [Drawing.SolidBrush]::new([Drawing.Color]::FromArgb(234,243,255))
$font = [Drawing.Font]::new('Microsoft YaHei UI', 10)
$background = [Drawing.Color]::FromArgb(12,20,39)

function Save-Sheet([string]$Filename, [string]$Heading, [object[]]$Rows) {
    $bitmap = [Drawing.Bitmap]::new(($width * 2 + $gap * 3), ($titleHeight + $Rows.Count * ($height + $labelHeight) + $gap))
    $gfx = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $gfx.Clear($background)
        $model = if ($fixture.preset[0].model -eq 'serpantinum') {'PrismGlass WebGL · custom = 蛇形玻璃'}else{'2.0.1 WebGL'}
        $gfx.DrawString("$model  ·  $Heading", $font, $ink, $gap, 12)
        $gfx.DrawString('Rust D3D11', $font, $ink, ($gap * 2 + $width), 12)
        $y = $titleHeight
        foreach ($row in $Rows) {
            $gfx.DrawString($row.Caption, $font, $ink, $gap, ($y + 3))
            $x = $gap
            foreach ($name in @($row.Left,$row.Right)) {
                $picture = [Drawing.Image]::FromFile((Join-Path $out "$name.png"))
                try { $gfx.DrawImageUnscaled($picture, $x, ($y + $labelHeight)) }
                finally { $picture.Dispose() }
                $x += $width + $gap
            }
            $y += $height + $labelHeight
        }
        $bitmap.Save($Filename, [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $gfx.Dispose()
        $bitmap.Dispose()
    }
}

try {
    foreach ($theme in @('sky','astro')) {
        $rows = foreach ($entry in $static.Where({$_.theme -eq $theme})) {
            $style = $entry.material
            @{
                Left="legacy-$theme-$style"; Right="rust-$theme-$style"
                Caption="$style  ·  RGB MAE $($entry.body.mean) / 顶缘 $($entry.topRim.mean)"
            }
        }
        Save-Sheet (Join-Path $out "comparison-$theme.png") $theme $rows
    }
    $motionDir = Join-Path $out ('motion-export-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $motionDir | Out-Null
    $motionDir = (Resolve-Path -LiteralPath $motionDir).Path
    if ([IO.Path]::GetDirectoryName($motionDir) -ne $out) { throw 'Motion workspace escaped evidence directory' }
    try {
        for ($index=0; $index -lt $fixture.samples.Count; $index++) {
            $sample = [int]$fixture.samples[$index]
            $frame = '{0:D2}' -f $sample
            $elapsed = $sample * $fixture.timestepMs
            $point = $fixture.steps[$sample]
            $rows = foreach ($material in @('G','I','J','custom')) {
                @{ Left="legacy-motion-$material-$frame"; Right="rust-motion-$material-$frame"; Caption=$material }
            }
            Save-Sheet (Join-Path $motionDir ('frame-{0:D2}.png' -f $index)) "$elapsed ms  ·  ($($point[0]), $($point[1]))" $rows
        }
        $encoderArgs = @(
            '-hide_banner','-loglevel','error','-y','-framerate','8','-i',(Join-Path $motionDir 'frame-%02d.png'),
            '-vf','pad=ceil(iw/2)*2:ceil(ih/2)*2,tpad=stop_duration=0.6:stop_mode=clone',
            '-c:v','libx264','-crf','17','-pix_fmt','yuv420p','-movflags','+faststart',(Join-Path $out 'comparison-motion-samples.mp4')
        )
        & $Ffmpeg @encoderArgs
        if ($LASTEXITCODE -ne 0) { throw "Motion sample export failed: $LASTEXITCODE" }
    } finally {
        Remove-Item -LiteralPath $motionDir -Recurse -Force
    }
} finally {
    $font.Dispose()
    $ink.Dispose()
}

[pscustomobject]$measurements | Select-Object nativeBackend, legacyBackend, originalRepeat, originalRepaint, cpuSubmitMs, cpuWithSynchronizedReadbackMs
