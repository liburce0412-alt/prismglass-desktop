param([string]$OutputRoot, [switch]$MeasureFrames)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../../..')).Path
$out = if ($OutputRoot) { (Resolve-Path -LiteralPath $OutputRoot).Path } else {
    (Resolve-Path -LiteralPath (Join-Path $repo 'artifacts/prismglass-rust-desktop/startup')).Path
}
$inputs = @('near','waiting','handoff')
$fixture = Join-Path $out ("compare-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $fixture | Out-Null
try {
    $legacy = Join-Path $fixture 'Legacy.cs'
    @'
using System;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
internal static class Compare {
    [STAThread] static void Main(string[] args) {
        const int w=960, h=540;
        var art = new StartupArtwork();
        var root = new Grid {
            Background = new ImageBrush(new BitmapImage(new Uri(Path.Combine(args[0], "astro-wallpaper.png")))) {
                Stretch=Stretch.Fill
            }
        };
        root.Children.Add(art);
        var frames = new[]{"near","waiting","handoff"};
        var labels = new[]{"正在打开桌面预览","正在确认桌面呈现","桌面已就绪"};
        var times = new[]{0.045, 3.35, 3.61};
        var progress = new[]{0.12, 0.86, 1.0};
        for (int i=0;i<frames.Length;i++) {
            art.SetFrame(times[i], false);
            art.SetProgress(progress[i], labels[i]);
            root.Measure(new Size(w,h));
            root.Arrange(new Rect(0,0,w,h));
            root.UpdateLayout();
            var image = new RenderTargetBitmap(w,h,96,96,PixelFormats.Pbgra32);
            image.Render(root);
            var encoder = new PngBitmapEncoder();
            encoder.Frames.Add(BitmapFrame.Create(image));
            using(var output=File.Create(Path.Combine(args[1], "legacy-"+frames[i]+".png"))) {
                encoder.Save(output);
            }
        }
        if (args.Length > 2) {
            var pixels = new byte[w*h*4];
            using(var output=File.CreateText(Path.Combine(args[1],"legacy-animation-frames.csv"))) {
                output.WriteLine("frame,scriptTimeMs,renderAndReadbackMs");
                for (int frame=-8; frame<120; frame++) {
                    double time=Math.Max(0,frame)/30.0;
                    long before=Stopwatch.GetTimestamp();
                    art.SetFrame(time,false);
                    art.SetProgress(time>=3.4 ? 1.0 : Math.Max(0.12,time/3.4*.86),
                        time>=3.4 ? "桌面已就绪" : "正在确认桌面呈现");
                    root.UpdateLayout();
                    var image=new RenderTargetBitmap(w,h,96,96,PixelFormats.Pbgra32);
                    image.Render(root);
                    image.CopyPixels(pixels,w*4,0);
                    double elapsed=(Stopwatch.GetTimestamp()-before)*1000.0/Stopwatch.Frequency;
                    if(frame>=0) output.WriteLine(string.Format(CultureInfo.InvariantCulture,
                        "{0},{1:F3},{2:F6}",frame,time*1000,elapsed));
                }
            }
        }
    }
}
'@ | Set-Content -LiteralPath $legacy -Encoding utf8
    $fw = "$env:WINDIR/Microsoft.NET/Framework64/v4.0.30319"
    $exe = Join-Path $fixture 'compare.exe'
    $source = Join-Path $repo 'src/LiquidDesktop/StartupArtwork.cs'
    $logo = Join-Path $repo 'assets/Brand/prismglass-logo-refined.png'
    & "$fw/csc.exe" /nologo "/out:$exe" "/r:$fw/WPF/WindowsBase.dll" "/r:$fw/WPF/PresentationCore.dll" "/r:$fw/WPF/PresentationFramework.dll" "/r:$fw/WPF/UIAutomationTypes.dll" /r:System.Xaml.dll ("/resource:$logo,PrismGlass.Startup.png") $source $legacy
    if ($LASTEXITCODE) { throw 'Legacy render compilation failed' }
    $arguments = @($out, $fixture)
    if ($MeasureFrames) { $arguments += 'measure-frames' }
    & $exe @arguments
    if ($LASTEXITCODE) { throw 'Legacy render failed' }
    if ($MeasureFrames) {
        Copy-Item -LiteralPath (Join-Path $fixture 'legacy-animation-frames.csv') -Destination $out -Force
    }
    $story = Join-Path $repo 'artifacts/startup-progress-20261119/storyboard.png'
    $single = @()
    if (Test-Path -LiteralPath $story) {
        $single += '-i',$story
        $storyRows = '[0:v]scale=480:810,setsar=1[story];'
        $offset = 1
    } else {
        $storyRows = ''
        $offset = 0
    }
    foreach ($name in $inputs) {
        $single += '-i',"$fixture/legacy-$name.png",'-i',"$out/astro-$name.png"
    }
    $columns = @()
    for ($i=0;$i -lt 2;$i++) {
        $labels = for ($j=0;$j -lt 3;$j++) { "[$($offset+2*$j+$i):v]" }
        $columns += ($labels -join '') + "vstack=inputs=3,scale=480:810,setsar=1[c$i]"
    }
    $stack = if ($offset) { '[story][c0][c1]hstack=inputs=3' } else { '[c0][c1]hstack=inputs=2' }
    & ffmpeg -hide_banner -loglevel error -y @single -filter_complex ($storyRows+($columns -join ';')+';'+$stack) -frames:v 1 "$out/startup-astro-comparison.png"
    if ($LASTEXITCODE) { throw 'Legacy/current comparison PNG failed' }
    $skyAstro = @()
    foreach ($theme in @('sky','astro')) {
        foreach ($name in $inputs) {
            $skyAstro += '-i',"$out/$theme-$name.png"
        }
    }
    & ffmpeg -hide_banner -loglevel error -y @skyAstro -filter_complex '[0:v][1:v][2:v]hstack=inputs=3[sky];[3:v][4:v][5:v]hstack=inputs=3[astro];[sky][astro]vstack=inputs=2,scale=1536:-1' -frames:v 1 "$out/startup-review.png"
    if ($LASTEXITCODE) { throw 'Sky/Astro preview PNG failed' }
}
finally {
    $resolved = (Resolve-Path -LiteralPath $fixture).Path
    if ((Split-Path -Parent $resolved) -ne $out -or (Split-Path -Leaf $resolved) -notmatch '^compare-[0-9a-f]{32}$') {
        throw 'Unexpected startup comparison scratch path'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
