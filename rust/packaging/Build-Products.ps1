param(
    [ValidateSet('Desktop','Companion','Both')][string]$Product = 'Both',
    [string]$Toolchain = 'stable',
    [string]$TargetDirectory,
    [Parameter(Mandatory)][string]$Iscc,
    [string]$FFmpeg,
    [string]$MediaMtx,
    [switch]$FingerprintOnly,
    [switch]$PortableDesktop,
    [string]$Output = 'artifacts/rust-migration/packages'
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$out = [IO.Path]::GetFullPath($Output, $repo)
$compiler = (Resolve-Path -LiteralPath $Iscc).Path
$oldBuildId = $env:PRISMGLASS_BUILD_ID
Push-Location -LiteralPath $repo
try {
    $hostInfo = @(rustc "+$Toolchain" -Vv)
    if ($LASTEXITCODE) { throw 'Select an installed Rust Windows toolchain' }
    $triple = (($hostInfo | Where-Object { $_ -like 'host: *' }) -replace '^host: ', '').Trim()
    if ($triple -notmatch '^x86_64-pc-windows-(gnu|msvc)$') { throw "Expected Windows x64, got $triple" }
    $info = cargo "+$Toolchain" metadata --format-version 1 --locked --filter-platform $triple | ConvertFrom-Json -AsHashtable -Depth 100
    if ($LASTEXITCODE) { throw 'Cannot resolve the locked Cargo workspace' }
    if (!$TargetDirectory) { $TargetDirectory = $info.target_directory }
    $target = [IO.Path]::GetFullPath($TargetDirectory, $repo)
    $packages = @{}
    foreach ($pkg in $info.packages) { $packages[$pkg.id] = $pkg }
    $nodes = @{}
    foreach ($node in $info.resolve.nodes) { $nodes[$node.id] = $node.deps }

    foreach ($kind in $(if ($Product -eq 'Both') { 'Desktop','Companion' } else { $Product })) {
        $name = 'prismglass-' + $kind.ToLowerInvariant()
        $main = @($info.packages | Where-Object name -ceq $name)
        if ($main.Count -ne 1) { throw "Expected one Cargo package named $name" }
        $version = $main[0].version
        $folder = "PrismGlass$kind"
        $title = if ($kind -eq 'Desktop') { 'PrismGlass 美化桌面' } else { 'PrismGlass 伴随屏' }
        $appId = "PrismGlass.Rust.$kind"
        $startup = if ($kind -eq 'Desktop') { '' } else { '--hidden' }
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        $todo = [Collections.Generic.Stack[string]]::new()
        $todo.Push($main[0].id)
        $launcherPackage = ($info.packages | Where-Object name -ceq 'prismglass-launch').id
        $todo.Push($launcherPackage)
        while ($todo.Count) {
            $id = $todo.Pop()
            if (!$seen.Add($id)) { continue }
            foreach ($dep in $nodes[$id]) {
                if (@($dep.dep_kinds | Where-Object { $_.kind -ne 'dev' }).Count) { $todo.Push($dep.pkg) }
            }
        }
        $inputs = [Collections.Generic.SortedDictionary[string,string]]::new([StringComparer]::Ordinal)
        $localSources = foreach ($id in $seen) {
            $pkg = $packages[$id]
            if ($pkg.source) { continue }
            $base = Split-Path $pkg.manifest_path
            Get-Item -LiteralPath $pkg.manifest_path
            foreach ($sub in 'src','web','assets','build.rs') {
                $path = Join-Path $base $sub
                if (Test-Path -LiteralPath $path -PathType Leaf) { Get-Item -LiteralPath $path }
                elseif (Test-Path -LiteralPath $path -PathType Container) { Get-ChildItem -LiteralPath $path -Recurse -File }
            }
        }
        $common = @('Cargo.toml','Cargo.lock','LICENSE','assets/Brand/prismglass-icon-refined.ico','rust/packaging/PrismGlass.iss','rust/packaging/Build-Products.ps1','packaging/ChineseSimplified.isl')
        if ($kind -eq 'Desktop') {
            $common += 'src/LiquidDesktop/WeatherCities.zh-CN.tsv','src/LiquidDesktop/weather-scenes.png','src/LiquidDesktop/companion-web/companion-scene.jpg','src/LiquidDesktop/app-center-pinyin.txt','src/LiquidDesktop/app-center-pinyin-LICENSE.txt','licenses/GeoNames-CC-BY-4.0.txt','integrations/Pegline/LICENSE','tools/PrismNpu/main.py'
            $common += 'assets/Brand/prismglass-icon-refined-256.png','rust/packaging/desktop_icon.rs'
            $common += @(Get-Content -LiteralPath 'rust/desktop/src/workspace/assets.txt' | ForEach-Object { "src/LiquidDesktop/$_" })
            $localSources += @(Get-ChildItem -LiteralPath 'assets/Cursors' -File)
            # A widget can embed project-owned Rainmeter images independently of its executable host.
            $localSources += @(Get-ChildItem -LiteralPath 'rainmeter/PrismGlass/@Resources' -File -Recurse | Where-Object Extension -in '.png','.jpg','.jpeg','.ttf','.otf')
        } else {
            $common += 'src/LiquidDesktop/companion-web/companion-scene.jpg'
        }
        foreach ($file in @($localSources) + @(Get-Item -LiteralPath $common)) {
            $relative = [IO.Path]::GetRelativePath($repo, $file.FullName).Replace('\','/')
            $inputs[$relative] = (Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()
        }
        $files = [ordered]@{}
        $extraNotices = @('LICENSE')
        if ($kind -eq 'Companion') {
            if (!$FFmpeg -or !$MediaMtx) { throw 'Supply the FFmpeg and MediaMTX executables for the independent companion installer' }
            $files['media/ffmpeg.exe'] = (Resolve-Path -LiteralPath $FFmpeg).Path
            $files['media/mediamtx.exe'] = (Resolve-Path -LiteralPath $MediaMtx).Path
            foreach ($entry in $files.GetEnumerator()) { $inputs[$entry.Key] = (Get-FileHash -LiteralPath $entry.Value).Hash.ToLowerInvariant() }
            $extraNotices += (Join-Path (Split-Path (Split-Path $files['media/ffmpeg.exe'])) 'LICENSE'), (Join-Path (Split-Path $files['media/mediamtx.exe']) 'LICENSE')
        } else {
            $extraNotices += 'licenses/GeoNames-CC-BY-4.0.txt','integrations/Pegline/LICENSE','licenses/NASA-Lunar-Near-Side.txt','assets/Cursors/LICENSE.md','src/LiquidDesktop/app-center-pinyin-LICENSE.txt','licenses/glasswork-MIT.txt'
            $extraNotices += 'licenses/glasswork-NOTICE.txt','licenses/webgl-apple-liquid-glass-MIT.txt','licenses/SunCalc-BSD-2-Clause.txt',
                'licenses/windhawk-macos-minimize-MIT.txt','licenses/stage-manager-for-windows-MIT.txt','licenses/microsoft-win32-capture-MIT.txt',
                'licenses/WebView2-1.0.3650.58-LICENSE.txt','licenses/WebView2-1.0.3650.58-NOTICE.txt'
        }
        $notice = [Text.StringBuilder]::new()
        $null = $notice.AppendLine("$title $version").AppendLine('Windows x64 · internal preview').AppendLine()
        if ($kind -eq 'Desktop') {
            $null = $notice.AppendLine('Weather observations and forecasts: Microsoft MSN Weather (https://www.msn.cn/zh-cn/weather/forecast). The weather panel credits the data provider listed for each report.').AppendLine()
        }
        foreach ($license in $extraNotices) {
            $null = $notice.AppendLine((Split-Path (Split-Path ([IO.Path]::GetFullPath($license))) -Leaf)).AppendLine((Get-Content -LiteralPath $license -Raw)).AppendLine()
        }
        foreach ($id in ($seen | Sort-Object)) {
            $pkg = $packages[$id]
            if (!$pkg.source) { continue }
            $null = $notice.AppendLine("$($pkg.name) $($pkg.version) · $($pkg.license)").AppendLine([string]$pkg.repository)
            $base = Split-Path $pkg.manifest_path
            $licenses = @(Get-ChildItem -LiteralPath $base -File | Where-Object Name -match '^(licen[sc]e|copying|notice|copyright|unlicense)(\.|-|$)')
            if ($pkg.license_file) { $licenses += Get-Item -LiteralPath ([IO.Path]::GetFullPath($pkg.license_file, $base)) }
            foreach ($license in ($licenses | Sort-Object FullName -Unique)) {
                $null = $notice.AppendLine([IO.File]::ReadAllText($license.FullName))
            }
            $null = $notice.AppendLine()
        }
        $noticeText = $notice.ToString()
        $sha = [Security.Cryptography.SHA256]
        $inputs['THIRD-PARTY.txt'] = [Convert]::ToHexString($sha::HashData([Text.Encoding]::UTF8.GetBytes($noticeText))).ToLowerInvariant()
        $identity = @($hostInfo) + @("release $triple $name $version") + @($inputs.GetEnumerator() | ForEach-Object { $_.Key + ' ' + $_.Value })
        $build = [Convert]::ToHexString($sha::HashData([Text.Encoding]::UTF8.GetBytes(($identity -join [char]10)))).Substring(0,16).ToLowerInvariant()
        if ($FingerprintOnly) { [pscustomobject]@{product=$name; version=$version; build=$build}; continue }
        $env:PRISMGLASS_BUILD_ID = $build
        & cargo "+$Toolchain" build --locked --release --target-dir $target -p $name -p prismglass-launch --bin $name --bin "$name-launcher"
        if ($LASTEXITCODE) { throw "Rust build failed for $name" }
        $exe = Join-Path $target "release/$name.exe"
        $launcher = Join-Path $target "release/$name-launcher.exe"
        $reported = & $exe --build-info | ConvertFrom-Json
        if ($LASTEXITCODE -or $reported.product -ne $name -or $reported.build -ne $build -or $reported.version -ne $version) { throw "Packaged host identity mismatch for $name ($build)" }
        $bundle = Join-Path $out "$name/$version-$build"
        $null = [IO.Directory]::CreateDirectory($bundle)
        Copy-Item -LiteralPath $launcher -Destination (Join-Path $bundle "$name-launcher.exe")
        $notices = Join-Path $bundle 'THIRD-PARTY.txt'
        [IO.File]::WriteAllText($notices, $noticeText)
        $files["$name.exe"] = $exe
        $files['LICENSE.txt'] = (Resolve-Path -LiteralPath 'LICENSE').Path
        $files['THIRD-PARTY.txt'] = $notices
        $releaseAssets = Join-Path $bundle 'release-assets'
        $null = [IO.Directory]::CreateDirectory($releaseAssets)
        foreach ($key in @($files.Keys)) {
            $source = $files[$key]
            $assetPath = Join-Path $releaseAssets $key.Replace('/','-')
            if (!(Test-Path -LiteralPath $assetPath)) { [IO.File]::Copy($source, $assetPath) }
            elseif ((Get-FileHash -LiteralPath $source).Hash -ne (Get-FileHash -LiteralPath $assetPath).Hash) {
                throw "Same build identity produced different asset $key"
            }
            $files[$key] = $assetPath
        }
        $assets = foreach ($entry in $files.GetEnumerator()) {
            $file = Get-Item -LiteralPath $entry.Value
            [ordered]@{path=$entry.Key; size=$file.Length; sha256=(Get-FileHash -LiteralPath $file.FullName).Hash.ToLowerInvariant()}
        }
        $manifest = Join-Path $bundle 'manifest.json'
        $releaseId = [ordered]@{product=$name; version=$version; build=$build}
        $offered = Join-Path $bundle 'offered.json'
        $releaseId | ConvertTo-Json | Set-Content -LiteralPath $offered -Encoding utf8NoBOM
        [ordered]@{schema=1; release=$releaseId; files=@($assets)} |
            ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
        $identity | Set-Content -LiteralPath (Join-Path $bundle 'build-inputs.txt') -Encoding utf8NoBOM
        $include = Join-Path $bundle 'files.iss'
        $rows = foreach ($entry in $files.GetEnumerator()) {
            $sub = Split-Path $entry.Key
            $dest = "{app}\versions\$version-$build"
            if ($sub) { $dest += "\$sub" }
            'Source: "' + $entry.Value + '"; DestDir: "' + $dest + '"; DestName: "' + (Split-Path $entry.Key -Leaf) + '"; Flags: ignoreversion'
        }
        $rows | Set-Content -LiteralPath $include -Encoding utf8BOM
        $icon = (Resolve-Path -LiteralPath 'assets/Brand/prismglass-icon-refined.ico').Path
        if ($PortableDesktop -and $kind -eq 'Desktop') {
            # Same launcher layout as the desktop installer, without registry,
            # shortcuts, user data or a dependency on the build directory.
            $payload = [IO.Directory]::CreateDirectory((Join-Path $bundle "versions/$version-$build")).FullName
            foreach ($entry in $files.GetEnumerator()) {
                Copy-Item -LiteralPath $entry.Value -Destination (Join-Path $payload $entry.Key)
            }
            Copy-Item -LiteralPath $manifest -Destination (Join-Path $payload 'manifest.json')
            Copy-Item -LiteralPath $manifest -Destination (Join-Path $bundle 'seed.json')
            Copy-Item -LiteralPath $icon -Destination (Join-Path $bundle 'PrismGlass.ico')
            $throughLauncher = & (Join-Path $bundle "$name-launcher.exe") --build-info | ConvertFrom-Json
            if ($LASTEXITCODE -or $throughLauncher.product -ne $name -or $throughLauncher.version -ne $version -or $throughLauncher.build -ne $build) {
                throw 'Standalone desktop launcher did not load the expected release'
            }
        }
        & $compiler /Qp "/DProduct=$name" "/DAppId=$appId" "/DTitle=$title" "/DFolder=$folder" "/DVersion=$version" "/DBuild=$build" "/DStartupArgs=$startup" "/DLauncher=$launcher" "/DManifest=$manifest" "/DOffered=$offered" "/DIcon=$icon" "/DFileList=$include" "/DLicensePath=$($files['LICENSE.txt'])" "/DOutputRoot=$bundle" 'rust/packaging/PrismGlass.iss'
        if ($LASTEXITCODE) { throw "Installer compilation failed for $name" }
        Get-Item -LiteralPath (Join-Path $bundle "$name-$version-$build-setup.exe") | Select-Object FullName,Length
    }
} finally { $env:PRISMGLASS_BUILD_ID = $oldBuildId; Pop-Location }
