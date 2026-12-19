# Validation only; this function never starts the selected binary.
function Assert-DesktopHarness($h, [IO.FileInfo]$exe, [string]$repo, [string]$target) {
    $name=$h.target.name
    # Only run known harnesses declared by one of our six packages. Cargo
    # supports debug/deps (classic) and debug/build/<package>/<hash>/out
    # (new target layout); do not broaden this to arbitrary executables.
    $pkg=Split-Path -Leaf (Split-Path -Parent $h.manifest_path)
    $allowed=@{
        desktop=@('prismglass-desktop','legacy_dock','continuous_chrome','material_model_parity')
        display=@('prismglass_display','prismglass-display')
        launch=@('prismglass_launch','prismglass-launch','prismglass-desktop-launcher')
        shelf=@('prismglass_shelf','prismglass-shelf','shelf-probe')
        weather=@('prismglass_weather','prismglass-weather','weather-probe')
        widgets=@('prismglass_widgets','prismglass-widgets','widgets-probe')
    }
    $manifest=[IO.Path]::GetFullPath((Join-Path $repo "rust/$pkg/Cargo.toml"))
    if (!$allowed.ContainsKey($pkg) -or $allowed[$pkg] -cnotcontains $name -or
        [IO.Path]::GetFullPath($h.manifest_path) -ne $manifest) { throw "Unexpected Cargo package or test harness: $name" }
    $rel=[IO.Path]::GetRelativePath($target,$exe.FullName).Replace('\','/')
    $stem=[Regex]::Escape($name.Replace('-','_'))
    $filePattern="${stem}-(?<hash>[0-9a-f]{16})\.exe"
    $classic=$rel -cmatch "^debug/deps/$filePattern$"
    $modern=$rel -cmatch "^debug/build/prismglass-$pkg/(?<unit>[0-9a-f]{16})/out/$filePattern$"
    if ($modern) { $modern=$Matches.unit -ceq $Matches.hash }
    if (!$classic -and !$modern) { throw "Unexpected test executable layout: $rel" }
    $part=$exe
    while ($null -ne $part -and $part.FullName -ne $target) {
        if ($part.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Refusing linked test harness or ancestor' }
        $part=if ($part -is [IO.FileInfo]) { $part.Directory } else { $part.Parent }
    }
    if ($null -eq $part) { throw 'Test harness is not inside the target' }
}
