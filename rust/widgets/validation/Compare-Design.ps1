param([string] $Reference = (Join-Path $PSScriptRoot 'sky-astro-design-reference.png'))

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing.Common
$referenceImage = [Drawing.Image]::FromFile((Resolve-Path -LiteralPath $Reference).Path)
$sky = [Drawing.Image]::FromFile((Join-Path $PSScriptRoot 'ambient-redesign-sky.png'))
$astro = [Drawing.Image]::FromFile((Join-Path $PSScriptRoot 'ambient-redesign-astro.png'))
$font = [Drawing.Font]::new('Microsoft YaHei UI', 11)
$sheet = [Drawing.Bitmap]::new(772, 924)
$graphics = [Drawing.Graphics]::FromImage($sheet)
try {
    $graphics.Clear([Drawing.Color]::FromArgb(18, 26, 42))
    $graphics.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $originalX = @(45, 536, 1027)
    $native = @($sky, $astro)
    for ($theme = 0; $theme -lt 2; $theme++) {
        $offset = $theme * 462
        $themeName = @('Sky', 'Astro')[$theme]
        $graphics.DrawString("$themeName · 同比例设计原型", $font, [Drawing.Brushes]::White, 10, ($offset + 5))
        $sourceY = @(83, 562)[$theme]
        for ($widget = 0; $widget -lt 3; $widget++) {
            $from = [Drawing.Rectangle]::new($originalX[$widget], $sourceY, 465, 373)
            $to = [Drawing.Rectangle]::new((10 + $widget * 254), ($offset + 28), 244, 196)
            $graphics.DrawImage($referenceImage, $to, $from, [Drawing.GraphicsUnit]::Pixel)
        }
        $graphics.DrawString("$themeName · Rust Win32 / Direct2D", $font, [Drawing.Brushes]::White, 10, ($offset + 228))
        $graphics.DrawImage($native[$theme], 0, ($offset + 245), 772, 216)
    }
    $sheet.Save((Join-Path $PSScriptRoot 'design-native-comparison.png'), [Drawing.Imaging.ImageFormat]::Png)
} finally {
    $graphics.Dispose()
    $sheet.Dispose()
    $font.Dispose()
    $astro.Dispose()
    $sky.Dispose()
    $referenceImage.Dispose()
}
