param(
    [Parameter(Mandatory)][string]$ScratchParent,
    [Parameter(Mandatory)][string]$TargetDirectory,
    [string]$Iscc,
    [string]$FFmpeg,
    [string]$MediaMtx,
    [string]$DesktopBaseline,
    [string]$CompanionBaseline,
    [string]$CompanionTestExe,
    [string]$Toolchain = 'stable-x86_64-pc-windows-gnu',
    [ValidateSet('Both','Desktop')][string]$Product = 'Both',
    [string]$DesktopCandidate,
    [string]$RetainDesktopCandidateIn,
    [string]$EvidenceDirectory,
    [switch]$UpdateOnly
)
$ErrorActionPreference = 'Stop'
if ($Product -eq 'Both' -and (!$Iscc -or !$FFmpeg -or !$MediaMtx)) { throw 'Supply Iscc, FFmpeg, and MediaMtx for Both' }
if ($Product -eq 'Desktop' -and ($CompanionBaseline -or $CompanionTestExe)) { throw 'Desktop verification accepts only desktop package inputs' }
if ($UpdateOnly -and $Product -ne 'Desktop') { throw 'Use UpdateOnly with the independent desktop product' }
if ($DesktopCandidate -and ($Product -ne 'Desktop' -or !$DesktopBaseline)) { throw 'Supply DesktopCandidate together with DesktopBaseline in Desktop mode' }
if ($RetainDesktopCandidateIn -and $Product -ne 'Desktop') { throw 'Candidate retention is available for the standalone desktop verification' }
if (!$Iscc -and !$DesktopCandidate) { throw 'Supply Iscc when building a candidate package from source' }
$kinds = if ($Product -eq 'Both') { @('Desktop','Companion') } else { @('Desktop') }
$repo=(Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$parent=(Resolve-Path -LiteralPath $ScratchParent).Path
$archiveRoot=$null
if ($RetainDesktopCandidateIn) {
    $archive=Get-Item -LiteralPath $RetainDesktopCandidateIn
    if (!$archive.PSIsContainer -or ($archive.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Use an existing local candidate archive directory' }
    $archiveRoot=$archive.FullName
}
$fixture=Join-Path $parent ('prismglass-update-test-' + [guid]::NewGuid().ToString('N'))
$copy=Join-Path $fixture 'source'
$feed=Join-Path $fixture 'feed'
$out=Join-Path $repo 'artifacts/rust-migration/owner-checks'
if ($Product -eq 'Desktop') { $out=Join-Path $out 'desktop-standalone' }
if ($EvidenceDirectory) { $out=[IO.Path]::GetFullPath($EvidenceDirectory) }
$buildParams=@{Toolchain=$Toolchain; TargetDirectory=$TargetDirectory; Iscc=$Iscc; FFmpeg=$FFmpeg; MediaMtx=$MediaMtx; Output=(Join-Path $fixture 'packages')}
$checks=[Collections.Generic.List[string]]::new()
$ids=@{}
$server=$null
$stagingManifest=Join-Path $repo 'Cargo.toml'
$managedEnvironment=@{}
foreach($name in 'PORT','CA','PRODUCT','INSTALL','CORRUPT'){
    $key='PRISMGLASS_TEST_'+$name
    $managedEnvironment[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
}
$baselines=@{Desktop=$DesktopBaseline;Companion=$CompanionBaseline}
$baselineVersion='0.1.0'
$candidateVersion='0.1.1'
$stableVersion='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
foreach($kind in $kinds){
    if(!$baselines[$kind]){continue}
    $folder=(Resolve-Path -LiteralPath $baselines[$kind]).Path
    $manifest=Get-Content -LiteralPath (Join-Path $folder 'manifest.json') -Raw | ConvertFrom-Json
    if($DesktopCandidate){ $baselineVersion=[string]$manifest.release.version }
    if($manifest.release.product -cne ('prismglass-'+$kind.ToLowerInvariant()) -or $manifest.release.version -cnotmatch $stableVersion -or $manifest.release.version -cne $baselineVersion -or $manifest.release.build -cnotmatch '^[0-9a-f]{16}$'){throw "Unexpected $kind baseline"}
    $baselines[$kind]=$folder
}
if ($DesktopCandidate) {
    $DesktopCandidate=(Resolve-Path -LiteralPath $DesktopCandidate).Path
    $candidate=Get-Content -LiteralPath (Join-Path $DesktopCandidate 'manifest.json') -Raw | ConvertFrom-Json
    $candidateVersion=[string]$candidate.release.version
    if ($candidate.release.product -cne 'prismglass-desktop' -or $candidateVersion -cnotmatch $stableVersion -or
        $candidate.release.build -cnotmatch '^[0-9a-f]{16}$') { throw 'Unexpected desktop N+1 candidate' }
    $older=[semver]$baselineVersion
    $newer=[semver]$candidateVersion
    $adjacent=($newer.Major -eq $older.Major -and $newer.Minor -eq $older.Minor -and $newer.Patch -eq ($older.Patch + 1)) -or
        ($newer.Major -eq $older.Major -and $newer.Minor -eq ($older.Minor + 1) -and $newer.Patch -eq 0) -or
        ($newer.Major -eq ($older.Major + 1) -and $newer.Minor -eq 0 -and $newer.Patch -eq 0)
    if (!$adjacent) { throw "Desktop package inputs are not adjacent releases: $baselineVersion and $candidateVersion" }
}
function Check($condition,[string]$message) {
    if (!$condition) { throw $message }
    $checks.Add($message)
}
function Build([string]$kind,[switch]$Fingerprint) {
    if ($Fingerprint) { return (& (Join-Path $copy 'rust/packaging/Build-Products.ps1') @buildParams -Product $kind -FingerprintOnly).build }
    & (Join-Path $copy 'rust/packaging/Build-Products.ps1') @buildParams -Product $kind | Out-Host
}
function ManifestDir($kind,$v) {
    if($v -eq $baselineVersion -and $baselines[$kind]) {return $baselines[$kind]}
    if ($kind -eq 'Desktop' -and $v -eq $candidateVersion -and $DesktopCandidate) { return $DesktopCandidate }
    $path=Join-Path $buildParams.Output ('prismglass-' + $kind.ToLowerInvariant())
    $match=@(Get-ChildItem -LiteralPath $path -Directory | Where-Object Name -like "$v-*")
    if ($match.Count -ne 1) { throw "Expected one $kind $v build" }
    $match[0].FullName
}
function Retain-DesktopCandidate([string]$root) {
    $from=ManifestDir Desktop $candidateVersion
    $manifest=Get-Content -LiteralPath (Join-Path $from 'manifest.json') -Raw | ConvertFrom-Json
    $id=$manifest.release
    if ($id.product -cne 'prismglass-desktop' -or $id.version -cne $candidateVersion -or $id.build -cnotmatch '^[0-9a-f]{16}$') {
        throw 'Cannot retain an unexpected desktop candidate identity'
    }
    $setup=[IO.Path]::GetFileName((SetupFile Desktop $candidateVersion))
    $assets=@('LICENSE.txt','THIRD-PARTY.txt','prismglass-desktop.exe')
    if ($manifest.files.Count -ne $assets.Count -or ($assets | Where-Object { $manifest.files.path -cnotcontains $_ })) {
        throw 'Cannot retain a candidate with unexpected update assets'
    }
    $leaf="$($id.version)-$($id.build)"
    $dest=Join-Path $root $leaf
    if ([IO.Directory]::GetParent([IO.Path]::GetFullPath($dest)).FullName -ne $root) { throw 'Unexpected desktop candidate archive path' }
    if (Test-Path -LiteralPath $dest) { $dest=Join-Path $root ($leaf+'-'+[guid]::NewGuid().ToString('N')) }
    $staging=Join-Path $root ('.retain-desktop-'+[guid]::NewGuid().ToString('N'))
    $null=[IO.Directory]::CreateDirectory((Join-Path $staging 'release-assets'))
    try {
        $hashes=[ordered]@{}
        $paths=@('manifest.json','offered.json','build-inputs.txt','THIRD-PARTY.txt','prismglass-desktop-launcher.exe',$setup)
        $paths += @($assets | ForEach-Object { 'release-assets/'+$_ })
        foreach ($relative in $paths) {
            $source=Join-Path $from $relative
            $copy=Join-Path $staging $relative
            [IO.File]::Copy($source,$copy)
            $sha=(Get-FileHash -LiteralPath $copy).Hash.ToLowerInvariant()
            if ($sha -cne (Get-FileHash -LiteralPath $source).Hash.ToLowerInvariant()) { throw "Retained candidate copy failed integrity for $relative" }
            if ($relative.StartsWith('release-assets/')) {
                $entry=$manifest.files | Where-Object path -ceq ([IO.Path]::GetFileName($relative))
                if ($sha -cne $entry.sha256 -or (Get-Item -LiteralPath $copy).Length -ne $entry.size) {
                    throw "Retained candidate does not match the size or SHA-256 of manifest asset $relative"
                }
            }
            $hashes[$relative]=$sha
        }
        $stageDirectory=Get-Item -LiteralPath $staging
        if ($stageDirectory.Parent.FullName -ne $root -or $stageDirectory.Name -cnotmatch '^\.retain-desktop-[0-9a-f]{32}$' -or
            ($stageDirectory.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            [IO.Directory]::GetParent([IO.Path]::GetFullPath($dest)).FullName -ne $root) {
            throw 'Unexpected retained desktop candidate staging path'
        }
        [IO.Directory]::Move($stageDirectory.FullName,$dest)
        [ordered]@{directory=$dest; release=$id; setup=$setup; sha256=$hashes; distribution='Local validation preview'}
    } finally {
        $directory=Get-Item -LiteralPath $staging -ErrorAction SilentlyContinue
        if ($directory -and $directory.Parent.FullName -eq $root -and $directory.Name -cmatch '^\.retain-desktop-[0-9a-f]{32}$' -and !($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            Remove-Item -LiteralPath $directory.FullName -Recurse -Force
        }
    }
}
function Assert-NRetained([string]$install, [string]$launcher, $release, $update) {
    $status=(& $launcher --update-status | Out-String) | ConvertFrom-Json
    if ($LASTEXITCODE -or $status.active.build -cne $release.build -or $status.pending -or
        (Test-Path -LiteralPath (Join-Path $install "versions/$($update.version)-$($update.build)"))) {
        throw 'Rejected download altered the active or staged version'
    }
}
function Stage($kind,$root,[switch]$Corrupt) {
    $env:PRISMGLASS_TEST_PRODUCT=$kind.ToLowerInvariant()
    $env:PRISMGLASS_TEST_INSTALL=$root
    $env:PRISMGLASS_TEST_CORRUPT=if($Corrupt){'1'}else{$null}
    & cargo "+$Toolchain" test -q --release --offline --locked --manifest-path $stagingManifest --target-dir $TargetDirectory -p prismglass-launch --lib fetch_local_release -- --ignored
    if ($LASTEXITCODE) { throw "$kind HTTPS staging assertion failed (corrupt=$Corrupt)" }
}
function Resolve-FixedLock([string]$manifest) {
    $platform = (rustc "+$Toolchain" -Vv | Where-Object { $_ -like 'host: *' }) -replace '^host: ', ''
    if ($LASTEXITCODE -or !$platform) { throw 'Cannot resolve Rust host platform' }
    & cargo "+$Toolchain" metadata --manifest-path $manifest --offline --format-version 1 --filter-platform $platform | Out-Null
    if ($LASTEXITCODE) { throw 'Cannot resolve the isolated desktop workspace' }
}
function Desktop-Manifest([string]$folder,[string]$version) {
    $manifest = Get-Content -LiteralPath (Join-Path $folder 'manifest.json') -Raw | ConvertFrom-Json
    $paths = @($manifest.files.path)
    $required = @('LICENSE.txt','THIRD-PARTY.txt','prismglass-desktop.exe')
    if ($manifest.schema -ne 1 -or $manifest.release.product -cne 'prismglass-desktop' -or
        $manifest.release.version -cne $version -or $manifest.release.build -cnotmatch '^[0-9a-f]{16}$' -or
        $paths.Count -ne $required.Count -or ($required | Where-Object { $paths -cnotcontains $_ })) {
        throw "Invalid desktop manifest: $folder"
    }
    $manifest
}
function Start-HostWithPipes($exe,$argsForHost) {
    $info=[Diagnostics.ProcessStartInfo]::new($exe)
    $info.UseShellExecute=$false
    $info.RedirectStandardOutput=$true
    $info.RedirectStandardError=$true
    $info.CreateNoWindow=$true
    foreach($arg in $argsForHost){ $info.ArgumentList.Add($arg) }
    [Diagnostics.Process]::Start($info)
}
function SetupFile($kind,$version){
    $dir=ManifestDir $kind $version
    $manifest=Get-Content -LiteralPath (Join-Path $dir 'manifest.json') -Raw | ConvertFrom-Json
    (Get-Item -LiteralPath (Join-Path $dir ('{0}-{1}-{2}-setup.exe' -f $manifest.release.product,$manifest.release.version,$manifest.release.build))).FullName
}
function CheckInstalledStream {
    $coord=Join-Path $fixture 'stream-observations'
    $null=[IO.Directory]::CreateDirectory($coord)
    [IO.File]::WriteAllText((Join-Path $coord 'plan.json'),'{"actions":["install","update","uninstall"]}')
    $smoke=Start-HostWithPipes (Get-Process -Id $PID).Path @('-NoProfile','-File',(Join-Path $repo 'rust/companion/tests/Smoke.ps1'),'-CompanionExe',(Resolve-Path -LiteralPath $CompanionTestExe).Path,'-FFmpeg',$FFmpeg,'-MediaMtx',$MediaMtx,'-CoexistenceDirectory',$coord)
    $stdout=$smoke.StandardOutput.ReadToEndAsync();$stderr=$smoke.StandardError.ReadToEndAsync()
    try {
        & (Join-Path $repo 'rust/validation/Test-ProductInstallers.ps1') -DesktopSetup (SetupFile Desktop '0.1.0') -CompanionSetup (SetupFile Companion '0.1.0') -DesktopUpgradeSetup (SetupFile Desktop '0.1.1') -ScratchParent $fixture -CoexistenceDirectory $coord | Out-Host
        if(!$smoke.WaitForExit(90000)){throw 'Mobile browser fixture did not exit after uninstall'}
        if($smoke.ExitCode -or !(Test-Path -LiteralPath (Join-Path $coord 'result.json'))){throw 'Companion browser fixture did not verify the installer actions'}
        $result=Get-Content -Raw -LiteralPath (Join-Path $coord 'result.json') | ConvertFrom-Json
        Check (($result.actions.action -join ',') -ceq 'install,update,uninstall') 'Desktop install, upgrade and uninstall preserved decoded loopback video, audio and ordered input'
        [ordered]@{measuredAt=[DateTimeOffset]::Now.ToString('o');builds=$ids;receiver='Edge, real WHEP and synthetic test media/input';actions=$result.actions} |
            ConvertTo-Json -Depth 15 | Set-Content -LiteralPath (Join-Path $out 'installed-stream.json') -Encoding utf8NoBOM
    } finally {
        if(!$smoke.HasExited){$smoke.Kill($true);$smoke.WaitForExit()}
        if($smoke.ExitCode){
            # Retain local test failures without persisting ephemeral capability links.
            ($stderr.Result + $stdout.Result -replace '(?i)(#(?:key|pair|token)=)[^\s&"\x27]+','$1…') |
                Set-Content -LiteralPath (Join-Path $out 'installed-stream-error.txt') -Encoding utf8NoBOM
        }
        $smoke.Dispose()
    }
}
Push-Location -LiteralPath $repo
try {
    $null=[IO.Directory]::CreateDirectory($feed)
    $null=[IO.Directory]::CreateDirectory($out)
    if (!$DesktopCandidate) {
        $null=[IO.Directory]::CreateDirectory($copy)
        $shared=@('Cargo.toml','Cargo.lock','LICENSE','assets/Brand','assets/Cursors','rainmeter/PrismGlass','licenses',
            'integrations/Pegline/LICENSE','tools/PrismNpu','src/LiquidDesktop/WeatherCities.zh-CN.tsv',
            'src/LiquidDesktop/weather-scenes.png','src/LiquidDesktop/companion-web/companion-scene.jpg',
            'src/LiquidDesktop/app-center-pinyin.txt','src/LiquidDesktop/app-center-pinyin-LICENSE.txt','packaging/ChineseSimplified.isl')
        $rust=if ($Product -eq 'Both') { @('rust') } else {
            @('rust/desktop','rust/display','rust/launch','rust/packaging','rust/shelf','rust/weather','rust/widgets')
        }
        $sources=@(git -c core.quotepath=false ls-files --cached --others --exclude-standard -- @shared @rust)
        if ($LASTEXITCODE) { throw 'Cannot snapshot build sources' }
        foreach($file in $sources){
            if (!(Test-Path -LiteralPath $file -PathType Leaf)) {continue}
            $dest=Join-Path $copy $file
            $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
            [IO.File]::Copy((Join-Path $repo $file),$dest,$true)
        }
        if ($Product -eq 'Desktop') {
            $workspace=Join-Path $copy 'Cargo.toml'
            $text=[IO.File]::ReadAllText($workspace)
            $desktopWorkspace=$text -replace '"rust/companion",\s*',''
            if ($desktopWorkspace -ceq $text) { throw 'Cannot isolate the desktop workspace membership' }
            [IO.File]::WriteAllText($workspace,$desktopWorkspace)
            Resolve-FixedLock $workspace
            $stagingManifest=$workspace
        }
        $original=Build Desktop -Fingerprint
        $unit=Join-Path $copy 'rust/desktop/src/main.rs'
        $bytes=[IO.File]::ReadAllBytes($unit)
        [IO.File]::AppendAllText($unit,([Environment]::NewLine + '// Isolated build identity check.' + [Environment]::NewLine))
        $changed=Build Desktop -Fingerprint
        Check ($original -cne $changed) "A single Rust source edit changed desktop build $original to $changed"
        [IO.File]::WriteAllBytes($unit,$bytes)
        foreach($kind in $kinds){if(!$baselines[$kind]){Build $kind}}
        $lock=Join-Path $copy 'Cargo.lock'
        $resolved=[IO.File]::ReadAllText($lock)
        foreach($kind in $kinds){
            $module=$kind.ToLowerInvariant()
            $manifest=Join-Path $copy "rust/$module/Cargo.toml"
            $old=[IO.File]::ReadAllText($manifest)
            if ($old -notmatch '(?m)^version = "0\.1\.0"') {throw 'Expected the first internal 0.1.0 candidate'}
            [IO.File]::WriteAllText($manifest, ($old -replace '(?m)^version = "0\.1\.0"','version = "0.1.1"'))
            $pattern='(name = "prismglass-' + $module + '"\r?\nversion = ")0\.1\.0"'
            $resolved=[regex]::Replace($resolved,$pattern,{param($m) $m.Groups[1].Value + '0.1.1"'})
        }
        [IO.File]::WriteAllText($lock,$resolved)
        foreach($kind in $kinds){Build $kind}
    } else {
        $launcherTests=Join-Path $fixture 'launcher-tests'
        $null=[IO.Directory]::CreateDirectory($launcherTests)
        Copy-Item -LiteralPath (Join-Path $repo 'rust/launch/Cargo.toml') -Destination $launcherTests
        Copy-Item -LiteralPath (Join-Path $repo 'Cargo.lock') -Destination $launcherTests
        Copy-Item -LiteralPath (Join-Path $repo 'rust/launch/src') -Destination $launcherTests -Recurse
        $stagingManifest=Join-Path $launcherTests 'Cargo.toml'
        Resolve-FixedLock $stagingManifest
    }
    $certFile=Join-Path $fixture 'tls.pem'; $keyFile=Join-Path $fixture 'tls-key.pem'
    $rsa=[Security.Cryptography.RSA]::Create(2048)
    try {
        $req=[Security.Cryptography.X509Certificates.CertificateRequest]::new('CN=localhost',$rsa,[Security.Cryptography.HashAlgorithmName]::SHA256,[Security.Cryptography.RSASignaturePadding]::Pkcs1)
        $names=[Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new()
        $names.AddIpAddress([Net.IPAddress]::Loopback); $req.CertificateExtensions.Add($names.Build())
        $cert=$req.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-2),[DateTimeOffset]::UtcNow.AddHours(2))
        try {[IO.File]::WriteAllText($certFile,$cert.ExportCertificatePem()); [IO.File]::WriteAllText($keyFile,$rsa.ExportPkcs8PrivateKeyPem())}finally{$cert.Dispose()}
    } finally { $rsa.Dispose() }
    $portFile=Join-Path $fixture 'port'
    $info=[Diagnostics.ProcessStartInfo]::new((Get-Command python.exe).Source)
    $info.UseShellExecute=$false; $info.CreateNoWindow=$true; $info.WindowStyle='Hidden'
    foreach($arg in @('-B',(Join-Path $PSScriptRoot 'serve_release.py'),$feed,$certFile,$keyFile,$portFile)){$info.ArgumentList.Add($arg)}
    $server=[Diagnostics.Process]::Start($info)
    $deadline=[DateTime]::UtcNow.AddSeconds(8)
    while (!(Test-Path -LiteralPath $portFile) -and [DateTime]::UtcNow -lt $deadline -and !$server.HasExited){Start-Sleep -Milliseconds 80}
    $env:PRISMGLASS_TEST_PORT=[IO.File]::ReadAllText($portFile); $env:PRISMGLASS_TEST_CA=$certFile
    foreach($kind in $kinds){
        $productId='prismglass-'+$kind.ToLowerInvariant()
        $n=ManifestDir $kind $baselineVersion; $next=ManifestDir $kind $candidateVersion
        if ($Product -eq 'Desktop') {
            $a=Desktop-Manifest $n $baselineVersion
            $b=Desktop-Manifest $next $candidateVersion
        } else {
            $a=Get-Content -LiteralPath (Join-Path $n 'manifest.json') -Raw | ConvertFrom-Json
            $b=Get-Content -LiteralPath (Join-Path $next 'manifest.json') -Raw | ConvertFrom-Json
        }
        $ids[$kind]=@($a.release,$b.release)
        $install=Join-Path $fixture $kind; $dest=Join-Path $install ("versions/$baselineVersion-" + $a.release.build)
        $null=[IO.Directory]::CreateDirectory($dest)
        foreach($asset in $a.files){
            $path=Join-Path $dest $asset.path
            $null=[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
            [IO.File]::Copy((Join-Path $n ('release-assets/'+$asset.path.Replace('/','-'))),$path)
        }
        Copy-Item -LiteralPath (Join-Path $n 'manifest.json') -Destination (Join-Path $install 'seed.json')
        Copy-Item -LiteralPath (Join-Path $n 'manifest.json') -Destination (Join-Path $dest 'manifest.json')
        $launcher=Join-Path $install "$productId-launcher.exe"
        Copy-Item -LiteralPath (Join-Path $n "$productId-launcher.exe") -Destination $launcher
        if ($kind -eq 'Desktop') {
            # This fixture explicitly exercises network staging/promotion; fresh normal installs are opt-in.
            & $launcher --automatic-updates on
            if ($LASTEXITCODE -ne 0) { throw 'Unable to opt the isolated fixture into its update test' }
        }
        $catalog=Join-Path $feed "$productId-channel"; $assets=Join-Path $feed "$productId-v$candidateVersion"
        $null=[IO.Directory]::CreateDirectory($catalog); $null=[IO.Directory]::CreateDirectory($assets)
        Copy-Item -LiteralPath (Join-Path $next 'manifest.json') -Destination (Join-Path $catalog 'manifest.json')
        Get-ChildItem -LiteralPath (Join-Path $next 'release-assets') -File | ForEach-Object {[IO.File]::Copy($_.FullName,(Join-Path $assets $_.Name))}
        $servedExe=Join-Path $assets "$productId.exe"
        $originalExe=Join-Path $next "release-assets/$productId.exe"
        if ($Product -eq 'Desktop') {
            $damaged=[IO.File]::ReadAllBytes($originalExe)
            $damaged[-1]=$damaged[-1] -bxor 1
            [IO.File]::WriteAllBytes($servedExe,$damaged)
            Stage $kind $install -Corrupt
            Assert-NRetained $install $launcher $a.release $b.release
            Check $true 'Desktop rejected a same-length asset with a mismatched SHA-256 and retained N'
            [IO.File]::Copy($originalExe,$servedExe,$true)
            $marker=Join-Path $feed '.interrupt'
            $path="/$productId-v$candidateVersion/$productId.exe"
            [IO.File]::WriteAllText($marker,$path,[Text.Encoding]::ASCII)
            try { Stage $kind $install -Corrupt }
            finally { Remove-Item -LiteralPath $marker }
            $receipt=Get-Content -Raw -LiteralPath (Join-Path $fixture 'interrupted-download.json') | ConvertFrom-Json
            Check (($receipt.path -ceq $path) -and ($receipt.bytesSent -gt 0) -and
                ($receipt.bytesSent -lt (Get-Item -LiteralPath $servedExe).Length)) 'Local TLS server closed an in-progress asset transfer after sending actual bytes'
            Assert-NRetained $install $launcher $a.release $b.release
            Check $true 'Desktop discarded the interrupted asset without changing the active build and retried'
        } else {
            [IO.File]::WriteAllBytes($servedExe,[byte[]](0,1,2))
            Stage $kind $install -Corrupt
            Check (!(Test-Path -LiteralPath (Join-Path $install 'offered.json'))) "$kind rejected truncated HTTPS content, preserving N"
            [IO.File]::Copy($originalExe,$servedExe,$true)
        }
        Stage $kind $install
        Check (!(Test-Path -LiteralPath (Join-Path $install 'active.json'))) "$kind staged N+1 while N remained active"
        if ($kind -eq 'Desktop') {
            $hostEvidence = Join-Path $out 'desktop-promotion-host'
            & (Join-Path $repo 'rust/desktop/tests/TestIsolatedHost.ps1') -Executable $launcher -ReducedMotion -OutputDirectory $hostEvidence
        } else {
            $child=Start-HostWithPipes $launcher @('--headless','--data-dir',(Join-Path $fixture 'temporary-device-data'))
            try {
                $line=$child.StandardOutput.ReadLineAsync()
                if (!$line.Wait(12000) -or $line.Result -notmatch '^http://127\.0\.0\.1:') {throw 'No installed companion management response'}
                $deadline=[DateTime]::UtcNow.AddSeconds(5)
                do {$state=Get-Content -LiteralPath (Join-Path $install 'active.json') -Raw | ConvertFrom-Json
                    if ($state.active.version -eq $candidateVersion) {break}; Start-Sleep -Milliseconds 50
                }while([DateTime]::UtcNow -lt $deadline)
            }finally{if(!$child.HasExited){$child.Kill($true);$child.WaitForExit()};$child.Dispose()}
        }
        $state=Get-Content -LiteralPath (Join-Path $install 'active.json') -Raw | ConvertFrom-Json
        Check ($state.active.build -ceq $b.release.build -and $state.previous.build -ceq $a.release.build) "$kind promoted N+1 after native readiness, retained N"
        & $launcher --rollback | Out-Host
        if($LASTEXITCODE){throw 'Rollback failed'}
        $back=(& $launcher --build-info | Out-String) | ConvertFrom-Json
        Check ($back.build -ceq $a.release.build) "$kind normal entry returned to the original build"
        if($Product -eq 'Both' -and $kind -eq 'Desktop' -and $DesktopBaseline){
            $installedHost=Join-Path $dest "$productId.exe"
            & (Join-Path $repo 'rust/desktop/tests/TestNativePreview.ps1') -Executable $installedHost -InstalledUpdate | Out-Host
            Check $true 'Packaged desktop native settings read the installed update launcher'
            $metricsFolder=Join-Path $out 'packaged-startup'
            & (Join-Path $repo 'rust/desktop/tests/TestIsolatedHost.ps1') -Executable $installedHost -SystemWallpaper -StartupRuns 10 -OutputDirectory $metricsFolder | Out-Host
            $performance=Get-Content -Raw -LiteralPath (Join-Path $metricsFolder 'startup-metrics.json') | ConvertFrom-Json
            Check ($performance.build.build -ceq $a.release.build -and $performance.finalProcessExitVerified -and $performance.monitors -eq 2) 'Timed 10 fresh-profile and 10 retained-profile launches of the packaged two-display desktop'
        }
    }
    if ($Product -eq 'Desktop' -and !$UpdateOnly) {
        & (Join-Path $repo 'rust/validation/Test-ProductInstallers.ps1') -Product Desktop -DesktopSetup (SetupFile Desktop $baselineVersion) -DesktopUpgradeSetup (SetupFile Desktop $candidateVersion) -ScratchParent $fixture -EvidenceDirectory $out | Out-Host
        Check $true 'Desktop independently installed, upgraded, rolled back and uninstalled from its per-user preview scope'
    } elseif($CompanionTestExe){CheckInstalledStream}
    $name=if ($Product -eq 'Desktop') { 'desktop-updates.json' } else { 'product-updates.json' }
    $report=[ordered]@{product=$Product;measuredAt=[DateTimeOffset]::Now.ToString('o');builds=$ids;checks=$checks;installerIncluded=(!$UpdateOnly -and ($Product -eq 'Desktop' -or [bool]$CompanionTestExe));transport='Real local TLS, isolated validation trust, native verified hosts.'}
    if ($archiveRoot) { $report.retainedDesktopCandidate=Retain-DesktopCandidate $archiveRoot }
    $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $out $name) -Encoding utf8NoBOM
    $checks
}finally{
    if($server){if(!$server.HasExited){$server.Kill();$server.WaitForExit()};$server.Dispose()}
    foreach($key in $managedEnvironment.Keys){
        [Environment]::SetEnvironmentVariable($key,$managedEnvironment[$key],'Process')
    }
    Pop-Location
    $directory=Get-Item -LiteralPath $fixture -ErrorAction SilentlyContinue
    if($directory -and $directory.Parent.FullName -eq $parent -and $directory.Name -match '^prismglass-update-test-[a-f0-9]{32}$' -and !($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)){
        Remove-Item -LiteralPath $directory.FullName -Recurse -Force
    }
}
