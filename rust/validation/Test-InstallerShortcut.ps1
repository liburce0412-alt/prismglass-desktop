# Exercise actual local .lnk files on a disposable Windows runner. Never launches a target.
$ErrorActionPreference = 'Stop'
if (-not ('PrismGlass.Validation.InstallerShortcut' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'InstallerShortcut.cs') }
$dir = [IO.Directory]::CreateTempSubdirectory('prismglass-shortcut-')
$shell = $null
try {
    $shell = New-Object -ComObject WScript.Shell
    $target = Join-Path $dir.FullName '独立 launcher.exe'
    $other = Join-Path $dir.FullName 'other launcher.exe'
    [IO.File]::WriteAllText($target, 'invalid executable; read only')
    [IO.File]::WriteAllText($other, 'separate file')
    $index = 0
    function Fixture([string]$path, [string]$arguments) {
        $script:index += 1
        $link = Join-Path $dir.FullName "入口 $script:index.lnk"
        $shortcut = $shell.CreateShortcut($link)
        try { $shortcut.TargetPath = $path; $shortcut.Arguments = $arguments; $shortcut.Save() }
        finally { $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shortcut) }
        return $link
    }
    function Reject([string]$link) {
        $message = $null
        try { $null = [PrismGlass.Validation.InstallerShortcut]::VerifiedTarget($link, $target) } catch { $message = $_.Exception.ToString() }
        if (-not $message -or $message -notmatch 'expected=\[' -or $message -notmatch 'raw=\[') { throw "Missing expected rejection and target diagnostic: $link" }
    }
    $good = Fixture $target ''
    $verified = [PrismGlass.Validation.InstallerShortcut]::VerifiedTarget($good, $target)
    if (-not [IO.File]::Exists($verified)) { throw 'Verified Unicode startup target is not a file' }
    # An alternate spelling of the very same existing file must pass.
    $same = [IO.Path]::Combine($dir.FullName, '.', [IO.Path]::GetFileName($target))
    $null = [PrismGlass.Validation.InstallerShortcut]::VerifiedTarget($good, $same)
    Reject (Fixture $other '')
    Reject (Fixture $target '--unexpected')
    Reject (Fixture (Join-Path $dir.FullName 'missing.exe') '')
    Write-Output 'Unicode .lnk: correct and alternate same target accepted; other, extra arguments, absent target rejected'
} finally {
    if ($shell) { $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($shell) }
    $dir.Delete($true)
}
