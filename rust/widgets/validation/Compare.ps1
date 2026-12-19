param([string] $Legacy = (Join-Path $PSScriptRoot '../../../artifacts/tests'))
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing.Common
$names = @('Bonsai', 'Tide', 'Orrery', 'Photo')
$labels = @('盆景', '潮汐', '星仪', '照片')
$pairs = foreach ($kind in $names) {
    [Drawing.Image]::FromFile((Resolve-Path -LiteralPath (Join-Path $Legacy "ambient-$kind.png")).Path)
    [Drawing.Image]::FromFile((Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "native-$kind.png")).Path)
}
$cellWidth = [int](($pairs | Measure-Object -Property Width -Maximum).Maximum + 14)
$cellHeight = [int](($pairs | Measure-Object -Property Height -Maximum).Maximum + 16)
$output = [Drawing.Bitmap]::new($cellWidth * 4 + 8, $cellHeight * 2 + 82)
$graphics = [Drawing.Graphics]::FromImage($output)
$heading = [Drawing.Font]::new('Microsoft YaHei UI', 11)
try {
    $graphics.Clear([Drawing.Color]::FromArgb(16, 25, 38))
    $graphics.DrawString('Rainmeter 原生记录', $heading, [Drawing.Brushes]::White, 12, 8)
    $graphics.DrawString('Rust Win32 候选', $heading, [Drawing.Brushes]::White, 12, ($cellHeight + 43))
    for ($index = 0; $index -lt 4; $index++) {
        $x = 10 + $index * $cellWidth
        $graphics.DrawString($labels[$index], $heading, [Drawing.Brushes]::LightSteelBlue, $x, 31)
        $graphics.DrawImageUnscaled($pairs[2 * $index], $x, 55)
        $graphics.DrawImageUnscaled($pairs[2 * $index + 1], $x, ($cellHeight + 65))
    }
    $output.Save((Join-Path $PSScriptRoot 'rainmeter-rust-comparison.png'), [Drawing.Imaging.ImageFormat]::Png)
} finally {
    foreach ($pair in $pairs) { $pair.Dispose() }
    $heading.Dispose()
    $graphics.Dispose()
    $output.Dispose()
}
