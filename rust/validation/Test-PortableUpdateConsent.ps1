# Windows PowerShell 5.1+ / pwsh. Opens only an independently SHA-256-verified
# candidate ZIP in a fresh temporary directory. No normal GUI startup, release
# check, external requests, installation, registry writes or user profile input.
param(
    [Parameter(Mandatory)][string]$Archive,
    [Parameter(Mandatory)][ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedSha256
)
$ErrorActionPreference='Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { throw 'This runtime check requires Windows' }
$file=Get-Item -LiteralPath $Archive
$digest=(Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
if ($digest -ine $ExpectedSha256) { throw 'ZIP SHA-256 differs; no files extracted and no processes started' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
$root=Join-Path ([IO.Path]::GetTempPath()) ('PrismGlass-Consent-' + [guid]::NewGuid().ToString('N'))
$null=[IO.Directory]::CreateDirectory($root)
try {
    $zip=[IO.Compression.ZipFile]::OpenRead($file.FullName)
    try {
        $seedEntry=$zip.GetEntry('seed.json')
        if (!$seedEntry -or $seedEntry.Length -gt 65536) { throw 'Missing or oversized seed' }
        $reader=New-Object IO.StreamReader($seedEntry.Open())
        try { $seed=$reader.ReadToEnd() | ConvertFrom-Json } finally { $reader.Dispose() }
        $release=$seed.release
        if ($release.product -cne 'prismglass-desktop' -or $release.version -cnotmatch '^[0-9]+\.[0-9]+\.[0-9]+$' -or $release.build -cnotmatch '^[0-9a-f]{16}$') { throw 'Invalid candidate identity' }
        $versionDir="versions/$($release.version)-$($release.build)/"
        $names=@('seed.json','prismglass-desktop-launcher.exe','PrismGlass.ico')
        $names+=@('manifest.json','LICENSE.txt','THIRD-PARTY.txt','prismglass-desktop.exe' | ForEach-Object { $versionDir+$_ })
        if ($zip.Entries.Count -ne $names.Count -or @($names | Where-Object { !$zip.GetEntry($_) }).Count) { throw 'Unexpected archive layout' }
        foreach ($name in $names) {
            $entry=$zip.GetEntry($name)
            if ($entry.Length -gt 512MB) { throw 'Oversized archive entry' }
            $path=Join-Path $root $name
            $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$path,$false)
        }
    } finally { $zip.Dispose() }
    $launcher=Join-Path $root 'prismglass-desktop-launcher.exe'
    function Status {
        $out=(& $launcher --update-status | Out-String)
        if ($LASTEXITCODE) { throw "Launcher status exited $LASTEXITCODE" }
        $out | ConvertFrom-Json
    }
    $fresh=Status
    if ($fresh.active.product -cne $release.product -or $fresh.active.version -cne $release.version -or
        $fresh.active.build -cne $release.build -or $fresh.automatic -ne $false -or $null -ne $fresh.pending) { throw 'Fresh launcher identity or automatic-update default differs' }
    & $launcher --automatic-updates on
    if ($LASTEXITCODE -or (Status).automatic -ne $true) { throw 'Explicit enable did not persist' }
    & $launcher --automatic-updates off
    if ($LASTEXITCODE -or (Status).automatic -ne $false -or (Test-Path -LiteralPath (Join-Path $root 'offered.json'))) { throw 'Disable did not persist or unexpectedly staged a release' }
    $hostExe=Join-Path $root ($versionDir+'prismglass-desktop.exe')
    [ordered]@{release=$release; archiveSha256=$digest; freshAutomatic=$false; explicitOn=$true; explicitOff=$false;
        launchMode='launcher status and flags only; no GUI, network release check or real profile';
        launcherAuthenticode=[string](Get-AuthenticodeSignature $launcher).Status; hostAuthenticode=[string](Get-AuthenticodeSignature $hostExe).Status} | ConvertTo-Json
} finally {
    $dir=Get-Item -LiteralPath $root -ErrorAction SilentlyContinue
    if ($dir -and $dir.Name -match '^PrismGlass-Consent-[a-f0-9]{32}$' -and !($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $dir.FullName -Recurse -Force
    }
}
