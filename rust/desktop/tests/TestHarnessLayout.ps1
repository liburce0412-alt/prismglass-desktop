# No binaries are executed: exercise both Cargo layouts with empty temp files.
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'Assert-DesktopHarness.ps1')
$repo=(Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path
$root=Join-Path ([IO.Path]::GetTempPath()) ("prism-harness-"+[guid]::NewGuid().ToString('N'))
$hash='1234567890abcdef'
try {
    $count=0
    function Case($pkg,$name,$path,$expected) {
        $file=Join-Path $root $path
        $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file))
        [IO.File]::WriteAllBytes($file,[byte[]]@())
        $h=@{target=@{name=$name};manifest_path=Join-Path $repo "rust/$pkg/Cargo.toml"}
        $actual=$true
        try { Assert-DesktopHarness $h (Get-Item -LiteralPath $file) $repo $root } catch { $actual=$false }
        if ($actual -ne $expected) { throw "Unexpected harness result: $pkg, $name, $path; expected $expected" }
    }
    foreach ($name in 'prismglass-desktop','legacy_dock','material_model_parity','continuous_chrome') {
        $stem=$name.Replace('-','_')
        Case desktop $name "debug/deps/$stem-$hash.exe" $true
        Case desktop $name "debug/build/prismglass-desktop/$hash/out/$stem-$hash.exe" $true
        $count+=2
    }
    Case display prismglass_display "debug/build/prismglass-display/$hash/out/prismglass_display-$hash.exe" $true
    Case launch prismglass-desktop-launcher "debug/deps/prismglass_desktop_launcher-$hash.exe" $true
    Case desktop unexpected "debug/deps/unexpected-$hash.exe" $false
    Case launch continuous_chrome "debug/deps/continuous_chrome-$hash.exe" $false
    Case desktop continuous_chrome "debug/build/prismglass-desktop/0000000000000000/out/continuous_chrome-$hash.exe" $false
    Case desktop continuous_chrome "debug/other/continuous_chrome-$hash.exe" $false
    Case desktop continuous_chrome "debug/deps/legacy_dock-$hash.exe" $false
    Write-Output "$($count+7) harness selections matched; no test binary was started."
} finally {
    if ([IO.Directory]::Exists($root)) { [IO.Directory]::Delete($root,$true) }
}
