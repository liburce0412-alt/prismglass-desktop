param(
    [Parameter(Mandatory)][string]$Executable,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$binary = (Resolve-Path -LiteralPath $Executable).Path
$output = [IO.Path]::GetFullPath($OutputDirectory)
$null = [IO.Directory]::CreateDirectory($output)
Add-Type -AssemblyName System.Drawing
foreach ($scene in 'sky','astro','system') {
    $folder = Join-Path $output $scene
    $profile = Join-Path $folder 'profile'
    if (Test-Path -LiteralPath $profile) { throw "Use a fresh review directory. Already exists: $profile" }
    $null = [IO.Directory]::CreateDirectory($profile)
    $start = [Diagnostics.ProcessStartInfo]::new($binary)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($arg in '--verify-monitors','1','--monitor','internal','--data-dir',$profile) { $start.ArgumentList.Add($arg) }
    if ($scene -ne 'system') {
        $start.ArgumentList.Add('--fixture-wallpaper')
        $start.ArgumentList.Add("--$scene")
    }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (!$process.WaitForExit(45000)) {
            $process.Kill($true)
            $process.WaitForExit()
        }
        $log = $stdout.GetAwaiter().GetResult()
        $errors = $stderr.GetAwaiter().GetResult()
        [IO.File]::WriteAllText((Join-Path $folder 'host.txt'),$log)
        [IO.File]::WriteAllText((Join-Path $folder 'error.txt'),$errors)
        if ($process.ExitCode -ne 0) { throw "$scene failed ($($process.ExitCode)) $errors" }
        foreach ($expected in 'Verified desktop','Native sidebars','Left · native icon center','Right · native icon center','Bottom · native icon center') {
            if (!$log.Contains($expected)) { throw "Missing $scene observation: $expected" }
        }
        if ($scene -ne 'system') {
            foreach ($panel in 'left-garden','right-quota') {
                $png = Join-Path $profile "$scene-$panel.png"
                $image = [Drawing.Image]::FromFile($png)
                try {
                    if ($image.Width -lt 1 -or $image.Height -lt 1) {throw "Empty native capture: $png"}
                    Write-Output "$scene $panel · $($image.Width) × $($image.Height)"
                } finally { $image.Dispose() }
            }
        }
        Write-Output "$scene · verified on the physical internal display"
    } finally { $process.Dispose() }
}
