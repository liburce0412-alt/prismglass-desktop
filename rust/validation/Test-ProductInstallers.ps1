param(
    [Parameter(Mandatory)][string]$DesktopSetup,
    [string]$CompanionSetup,
    [Parameter(Mandatory)][string]$ScratchParent,
    [string]$CoexistenceDirectory,
    [string]$DesktopUpgradeSetup,
    [ValidateSet('Both','Desktop')][string]$Product = 'Both',
    [string]$EvidenceDirectory,
    [switch]$InstallerIdentityOnly,
    [switch]$SameVersionRepair
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'InstallerRepairProof.ps1')
if ($SameVersionRepair) {
    Assert-HostedRepairRunner $IsWindows $env:GITHUB_ACTIONS $env:RUNNER_ENVIRONMENT
    if ($Product -ne 'Desktop' -or !$InstallerIdentityOnly -or $DesktopUpgradeSetup -or !$EvidenceDirectory) {
        throw 'SameVersionRepair requires the standalone Desktop identity-only path and a dedicated evidence directory'
    }
}
if (-not ('PrismGlass.Validation.InstallerShortcut' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'InstallerShortcut.cs') }
if ($InstallerIdentityOnly -and ($Product -ne 'Desktop' -or $DesktopUpgradeSetup)) { throw 'InstallerIdentityOnly accepts a single standalone desktop build; it cannot verify upgrade or readiness' }
if ($Product -eq 'Both' -and !$CompanionSetup) { throw 'Supply CompanionSetup for the Both product path' }
if ($Product -eq 'Desktop' -and ($CompanionSetup -or $CoexistenceDirectory)) {
    throw 'Desktop verification accepts only desktop installers and no companion coordination'
}
$repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$parent = (Resolve-Path -LiteralPath $ScratchParent).Path
$fixture = Join-Path $parent ('prismglass-install-test-' + [guid]::NewGuid().ToString('N'))
$reportDir = Join-Path $repo 'artifacts/rust-migration/owner-checks'
if ($Product -eq 'Desktop') { $reportDir = Join-Path $reportDir 'desktop-standalone' }
if ($EvidenceDirectory) { $reportDir=[IO.Path]::GetFullPath($EvidenceDirectory) }
if ($SameVersionRepair) {
    $runnerTemp = Get-Item -LiteralPath $env:RUNNER_TEMP -Force
    if (!$runnerTemp.PSIsContainer -or ($runnerTemp.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $parent -ne $runnerTemp.FullName) {
        throw 'SameVersionRepair requires the exact GitHub RUNNER_TEMP as ScratchParent'
    }
    Assert-RepairPathUnder $reportDir $runnerTemp.FullName
}
$null = [IO.Directory]::CreateDirectory($reportDir)
$cases = [ordered]@{
    Desktop=@{title='PrismGlass 美化桌面'; setup=(Resolve-Path -LiteralPath $DesktopSetup).Path}
}
if ($Product -eq 'Both') {
    $cases.Companion = @{title='PrismGlass 伴随屏'; setup=(Resolve-Path -LiteralPath $CompanionSetup).Path}
}
$results = [Collections.Generic.List[string]]::new()
$opened = $null
$phases = @()
$upgradeEvidence = $null
$repairEvidence = $null
$repairProof = $null
$optionalLinks = [ordered]@{}
$dataProof = $null
function Check($value, [string]$message) {
    if (!$value) { throw $message }
    $results.Add($message)
}
function Read-Json([string]$path) {
    Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
}
function Same-Release($actual, $expected) {
    $actual -and $expected -and $actual.product -ceq $expected.product -and
        $actual.version -ceq $expected.version -and $actual.build -ceq $expected.build
}
function Desktop-SetupRelease([string]$path) {
    $file = Get-Item -LiteralPath $path
    $manifest = Read-Json (Join-Path $file.DirectoryName 'manifest.json')
    $release = $manifest.release
    if ($manifest.schema -ne 1 -or $release.product -cne 'prismglass-desktop' -or
        $release.version -cnotmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' -or
        $release.build -cnotmatch '^[0-9a-f]{16}$') { throw "Invalid desktop package manifest: $path" }
    if ($file.Name -cne "prismglass-desktop-$($release.version)-$($release.build)-setup.exe" -or
        ([string]$file.VersionInfo.ProductName).TrimEnd() -cne $cases.Desktop.title -or
        ([string]$file.VersionInfo.ProductVersion).TrimEnd() -cne "$($release.version)+$($release.build)") {
        throw "The setup identity differs from its desktop manifest: $path"
    }
    $assets = @($manifest.files.path)
    $expectedAssets = @('LICENSE.txt', 'THIRD-PARTY.txt', 'prismglass-desktop.exe')
    if ($assets.Count -ne $expectedAssets.Count -or ($expectedAssets | Where-Object { $assets -cnotcontains $_ })) {
        throw "The setup manifest does not list the desktop package assets: $path"
    }
    $release
}
function Await-Sample([string]$name) {
    $sample = Join-Path $CoexistenceDirectory $name
    $failure = Join-Path $CoexistenceDirectory 'error.json'
    $deadline = [DateTime]::UtcNow.AddSeconds(180)
    do {
        if (Test-Path -LiteralPath $failure) { throw "Browser coexistence check failed: $(Get-Content -LiteralPath $failure -Raw)" }
        if (Test-Path -LiteralPath $sample) { return }
        Start-Sleep -Milliseconds 40
    } while ([DateTime]::UtcNow -lt $deadline)
    throw "Timed out waiting for browser coexistence sample $name"
}
function Publish-Phase([string]$name, $value) {
    $pending = Join-Path $CoexistenceDirectory ('.' + $name + '.' + $PID + '.tmp')
    $path = Join-Path $CoexistenceDirectory $name
    [IO.File]::WriteAllText($pending, (ConvertTo-Json $value -Compress), [Text.UTF8Encoding]::new($false))
    [IO.File]::Move($pending, $path)
}
function Start-Exact([string]$path, [string[]]$arguments, [switch]$Async, [switch]$Capture, [string]$Phase) {
    if ($Phase) { Await-Sample "$Phase-before.json" }
    $start = [Diagnostics.ProcessStartInfo]::new($path)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.WindowStyle = 'Hidden'
    $start.RedirectStandardOutput = $Capture -or $Async
    $start.RedirectStandardError = $Capture
    if ($start.RedirectStandardOutput) { $start.StandardOutputEncoding = [Text.Encoding]::UTF8 }
    foreach ($arg in $arguments) { $start.ArgumentList.Add($arg) }
    $process = [Diagnostics.Process]::Start($start)
    if ($Async) { return $process }
    try {
        if ($Phase) {
            Publish-Phase "$Phase-started.json" @{
                utcMs=([DateTimeOffset]::new($process.StartTime.ToUniversalTime())).ToUnixTimeMilliseconds()
                pid=$process.Id
            }
        }
        if ($Capture) { $stdout=$process.StandardOutput.ReadToEndAsync(); $stderr=$process.StandardError.ReadToEndAsync() }
        if (!$process.WaitForExit(180000)) {
            if (!$process.HasExited) { $process.Kill($true); $process.WaitForExit() }
            throw "Timed out waiting for $path"
        }
        if ($Phase) {
            Publish-Phase "$Phase-ended.json" @{
                utcMs=([DateTimeOffset]::new($process.ExitTime.ToUniversalTime())).ToUnixTimeMilliseconds()
                exitCode=$process.ExitCode
            }
        }
        if ($process.ExitCode) { throw ("{0} exited {1}. {2}" -f $path,$process.ExitCode,$(if ($Capture) { $stderr.Result })) }
        if ($Phase) { Await-Sample "$Phase-after.json" }
        if ($Capture) { return $stdout.Result }
    } finally { $process.Dispose() }
}
function Check-Assets([string]$directory, $manifest) {
    foreach ($asset in $manifest.files) {
        if ((Get-FileHash -LiteralPath (Join-Path $directory $asset.path)).Hash.ToLowerInvariant() -cne $asset.sha256) { throw "Installed asset differs: $($asset.path)" }
    }
}
function Install-One([string]$kind, [string]$Phase, [switch]$Repair) {
    $item = $cases[$kind]
    $log = Join-Path $reportDir $(if ($Repair) { "install-$kind-repair.log" } else { "install-$kind.log" })
    $tasks = if ($SameVersionRepair) { '/MERGETASKS=!desktopicon,!autostart' } else { '/TASKS=' }
    Start-Exact $item.setup @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',"/DIR=$($item.dir)",$tasks,"/LOG=$log") -Phase $Phase
    if ($SameVersionRepair) {
        foreach ($label in $optionalLinks.Keys) { Assert-RepairAbsentLink $optionalLinks[$label] $label }
        Check $true "$kind optional Desktop and Startup shortcuts absent after Setup"
    }
    Check (Test-Path -LiteralPath $item.key) "Registered distinct $kind uninstall entry"
    $actual = [IO.Path]::TrimEndingDirectorySeparator((Get-ItemProperty -LiteralPath $item.key).InstallLocation)
    Check ($actual -eq $item.dir) "$kind install record points at its isolated directory"
    Check (Test-Path -LiteralPath $item.link) "$kind Start menu shortcut exists"
    $linkTarget = [PrismGlass.Validation.InstallerShortcut]::VerifiedTarget($item.link, $item.launcher)
    Check $true "$kind Start menu shortcut has no arguments and resolves to its own installed launcher"
    $build = (Start-Exact $linkTarget @('--build-info') -Capture) | ConvertFrom-Json
    $manifest = Get-Content -LiteralPath (Join-Path $item.dir 'seed.json') -Raw | ConvertFrom-Json
    Check (($build.product -ceq $item.id) -and ($build.version -ceq $manifest.release.version) -and ($build.build -ceq $manifest.release.build)) "$kind installed entry reports its packaged Rust build"
    $files = Join-Path $item.dir ('versions/' + $build.version + '-' + $build.build)
    Check-Assets $files $manifest
    Check $true "$kind installed hashes match every manifest asset"
    $item.build = "$($build.version)+$($build.build)"
}
function Uninstall-One([string]$kind, [string]$Phase) {
    $item=$cases[$kind]
    if (!(Test-Path -LiteralPath $item.key)) {
        if ($Phase) { throw "No isolated $kind uninstall entry for coexistence measurement" }
        return
    }
    $actual=[IO.Path]::TrimEndingDirectorySeparator((Get-ItemProperty -LiteralPath $item.key).InstallLocation)
    if ($actual -ne $item.dir -or [IO.Path]::GetDirectoryName($actual) -ne $fixture) { throw "Unexpected uninstall location: $actual" }
    $uninstaller = Join-Path $actual 'unins000.exe'
    if ($SameVersionRepair) {
        Assert-RepairPathUnder $actual $parent
        $null = Repair-Hash $uninstaller
    }
    Start-Exact $uninstaller @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART',('/LOG='+(Join-Path $reportDir "uninstall-$kind.log"))) -Phase $Phase
    $deadline=[DateTime]::UtcNow.AddSeconds(10)
    while ((Test-Path -LiteralPath $item.key) -and [DateTime]::UtcNow -lt $deadline) { Start-Sleep -Milliseconds 100 }
    Check (!(Test-Path -LiteralPath $item.key) -and !(Test-Path -LiteralPath $item.link)) "$kind uninstall removed its registry entry and shortcut"
    if ($SameVersionRepair) {
        foreach ($label in $optionalLinks.Keys) { Assert-RepairAbsentLink $optionalLinks[$label] $label }
        Check $true "$kind optional Desktop and Startup shortcuts absent after uninstall"
    }
}
function Repair-Desktop([string]$Profile, [string]$SetupSha256) {
    $item = $cases.Desktop
    $seed = Join-Path $item.dir 'seed.json'
    $config = Join-Path $Profile 'appearance.json'
    $consent = Join-Path $item.dir 'updates-enabled'
    $versionDir = Join-Path $item.dir ("versions/$($desktopSeed.version)-$($desktopSeed.build)")
    Assert-RepairPathUnder $versionDir $parent
    Assert-RepairPathUnder $Profile $parent
    $license = Join-Path $versionDir 'LICENSE.txt'
    $licenseHash = Repair-Hash $license
    $before = (Start-Exact $item.launcher @('--update-status') -Capture) | ConvertFrom-Json
    Check ((Same-Release $before.active $desktopSeed) -and !$before.automatic -and $null -eq $before.pending) 'Fresh fixture is active with opt-in off and no queued update'
    $seedOriginal = Repair-Hash $seed
    # Add valid JSON whitespace so replacing the seed with bundled bytes fails.
    [IO.File]::AppendAllText($seed, "`r`n `t`r`n", [Text.UTF8Encoding]::new($false))
    Check ((Repair-Hash $seed) -cne $seedOriginal -and (Same-Release (Read-Json $seed).release $desktopSeed)) 'Repair seed is distinguishable from the packaged bytes and retains its release'
    [IO.File]::WriteAllText($config, '{"theme":"Astro","textScale":130,"repairFixture":"合成测试配置"}', [Text.UTF8Encoding]::new($false))
    Start-Exact $item.launcher @('--automatic-updates','on')
    $optedIn = (Start-Exact $item.launcher @('--update-status') -Capture) | ConvertFrom-Json
    Check ((Same-Release $optedIn.active $desktopSeed) -and $optedIn.automatic -and $null -eq $optedIn.pending) 'Explicit fixture update consent set without checking the network or starting the app'
    # Presence is the real launcher opt-in; marker bytes are deliberately
    # distinguishable from a fresh empty marker.
    [IO.File]::WriteAllBytes($consent, [byte[]](0, 107, 255, 59, 10))
    $beforeHashes = [ordered]@{seed=Repair-Hash $seed; appearance=Repair-Hash $config; consent=Repair-Hash $consent}
    # Require actual repair rather than only observing an intact reinstall.
    # Disturb a non-executable asset in the verified isolated install.
    [IO.File]::WriteAllText($license, 'synthetic changed license; restore from setup', [Text.UTF8Encoding]::new($false))
    Check ((Repair-Hash $license) -cne $licenseHash) 'An owned non-executable package asset requires repair'
    Assert-RepairBytes $item.setup $SetupSha256 'installer reused for the second run'
    Install-One Desktop -Repair
    Assert-RepairBytes $license $licenseHash 'repaired installed LICENSE.txt'
    Check $true 'Identical Setup restored the deliberately changed installed LICENSE.txt'
    Assert-RepairBytes $seed $beforeHashes.seed 'existing seed'
    Assert-RepairBytes $config $beforeHashes.appearance 'separate synthetic profile'
    Assert-RepairBytes $consent $beforeHashes.consent 'explicit update marker'
    $after = (Start-Exact $item.launcher @('--update-status') -Capture) | ConvertFrom-Json
    Check ((Same-Release $after.active $desktopSeed) -and $after.automatic -and $null -eq $after.pending) 'Same-version Setup retained active build and explicit opt-in without queuing an update'
    Check $true 'Actual same-version Setup preserved seed, synthetic appearance and explicit update marker bytes'
    $script:repairProof = @{Path=$config; Hash=$beforeHashes.appearance}
    [ordered]@{
        scope='One identical x64 Rust desktop Inno setup, run twice on disposable GitHub-hosted Windows; not an N-1 upgrade'
        release=$after.active
        sameInstallerSha256=$SetupSha256
        repairedOwnedAsset=[ordered]@{ name='LICENSE.txt'; expectedSha256=$licenseHash }
        sha256BeforeAndAfter=$beforeHashes
        optionalDesktopShortcutCreated=$false
        optionalStartupShortcutCreated=$false
        automaticBefore=$optedIn.automatic
        automaticAfter=$after.automatic
        pendingAfter=$after.pending
        nativeReadinessChecked=$false
    }
}
function Upgrade-Desktop([string]$Phase) {
    $item = $cases.Desktop
    $initialStatus = (Start-Exact $item.launcher @('--update-status') -Capture) | ConvertFrom-Json
    Check (Same-Release $initialStatus.active $desktopSeed) 'Desktop installer baseline is active before the upgrade'
    $dataOutput = Join-Path $fixture 'desktop-upgrade'
    $dataDirectory = Join-Path $dataOutput 'retained-profile'
    $null = [IO.Directory]::CreateDirectory($dataDirectory)
    $sentinel = Join-Path $dataDirectory 'retained-test-data.txt'
    $expectedData = [guid]::NewGuid().ToString('N')
    [IO.File]::WriteAllText($sentinel, $expectedData, [Text.UTF8Encoding]::new($false))
    $script:dataProof = @{Path=$sentinel; Content=$expectedData}
    $hostTest = Join-Path $repo 'rust/desktop/tests/TestIsolatedHost.ps1'
    & $hostTest -Executable $item.launcher -ReducedMotion -OutputDirectory $dataOutput -DataDirectory $dataDirectory | Out-Host

    $log = Join-Path $reportDir 'install-Desktop-upgrade.log'
    Start-Exact $DesktopUpgradeSetup @('/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/SP-',"/DIR=$($item.dir)",'/TASKS=',"/LOG=$log") -Phase $Phase
    $registration = Get-ItemProperty -LiteralPath $item.key
    Check (([IO.Path]::TrimEndingDirectorySeparator($registration.InstallLocation) -eq $item.dir) -and
        $registration.DisplayVersion -ceq $desktopUpgrade.version) 'Desktop N+1 Setup updated the same isolated installation record'
    $versionDirectory = Join-Path $item.dir ("versions/$($desktopUpgrade.version)-$($desktopUpgrade.build)")
    $installedManifest = Join-Path $versionDirectory 'manifest.json'
    $providedManifest = Join-Path (Split-Path -Parent $DesktopUpgradeSetup) 'manifest.json'
    Check ((Get-FileHash -LiteralPath $installedManifest).Hash -eq (Get-FileHash -LiteralPath $providedManifest).Hash) 'Desktop N+1 manifest matches the supplied package'
    Check-Assets $versionDirectory (Read-Json $installedManifest)
    $offered = (Start-Exact $item.launcher @('--update-status') -Capture) | ConvertFrom-Json
    Check ((Same-Release $offered.active $desktopSeed) -and (Same-Release $offered.pending $desktopUpgrade)) 'Inno coverage staged N+1 while the stable launcher kept N active'

    & $hostTest -Executable $item.launcher -ReducedMotion -OutputDirectory $dataOutput -DataDirectory $dataDirectory | Out-Host
    $promoted = (Start-Exact $item.launcher @('--update-status') -Capture) | ConvertFrom-Json
    Check ((Same-Release $promoted.active $desktopUpgrade) -and (Same-Release $promoted.previous $desktopSeed)) 'Desktop stable launcher promoted N+1 after native readiness and retained N'
    Check ([IO.File]::ReadAllText($sentinel) -ceq $expectedData) 'Desktop coverage retained the isolated test data'

    Start-Exact $item.launcher @('--rollback')
    & $hostTest -Executable $item.launcher -ReducedMotion -OutputDirectory $dataOutput -DataDirectory $dataDirectory | Out-Host
    $rolledBack = (Start-Exact $item.launcher @('--build-info') -Capture) | ConvertFrom-Json
    Check (Same-Release $rolledBack $desktopSeed) 'Desktop stable launcher ran the original build after rollback'
    Check ([IO.File]::ReadAllText($sentinel) -ceq $expectedData) 'Desktop rollback retained the same isolated test data'
    [ordered]@{initial=$desktopSeed; installed=$desktopUpgrade; restored=$rolledBack; preservedData=$true}
}
function Pulse {
    if ($opened.HasExited) { throw 'Isolated companion host exited' }
    $response = Invoke-WebRequest -Uri ($manager + '/manage/state') -NoProxy -Headers @{ Origin=$manager; 'X-PrismGlass-Manager'=$key } -TimeoutSec 5
    if ($response.StatusCode -ne 200) { throw 'Existing companion session is unavailable' }
}
foreach ($kind in $cases.Keys) {
    $item=$cases[$kind]
    $item.id='prismglass-' + $kind.ToLowerInvariant()
    $item.dir=Join-Path $fixture $kind
    $item.launcher=Join-Path $item.dir ($item.id + '-launcher.exe')
    $item.link=Join-Path ([Environment]::GetFolderPath('Programs')) ($item.title + '/' + $item.title + '.lnk')
    $keyName='PrismGlass.Rust.' + $kind + '_is1'
    $item.key="HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/$keyName"
    foreach ($hive in 'HKCU:','HKLM:') {
        foreach ($view in 'Software','Software/WOW6432Node') {
            if (Test-Path -LiteralPath "$hive/$view/Microsoft/Windows/CurrentVersion/Uninstall/$keyName") { throw "Preserving existing $kind installation" }
        }
    }
    if (Test-Path -LiteralPath (Split-Path $item.link)) { throw "Preserving existing shortcut group: $($item.title)" }
}
if ($SameVersionRepair) {
    $title = $cases.Desktop.title
    foreach ($label in 'Desktop','Startup') {
        $special = if ($label -eq 'Desktop') { 'DesktopDirectory' } else { 'Startup' }
        $folder = [Environment]::GetFolderPath([Environment+SpecialFolder]$special, [Environment+SpecialFolderOption]::DoNotVerify)
        if (!$folder -or ![IO.Path]::IsPathFullyQualified($folder)) { throw "Cannot resolve the actual $label shortcut folder" }
        $optionalLinks[$label] = Join-Path $folder "$title.lnk"
        Assert-RepairAbsentLink $optionalLinks[$label] $label
    }
    if ($optionalLinks.Desktop -eq $optionalLinks.Startup) { throw 'Desktop and Startup are unexpectedly the same location' }
}
if ($DesktopUpgradeSetup) {
    $DesktopUpgradeSetup = (Resolve-Path -LiteralPath $DesktopUpgradeSetup).Path
    $desktopSeed = Desktop-SetupRelease $cases.Desktop.setup
    $desktopUpgrade = Desktop-SetupRelease $DesktopUpgradeSetup
    Check (([version]$desktopUpgrade.version -gt [version]$desktopSeed.version) -and $desktopUpgrade.build -cne $desktopSeed.build) 'Supplied desktop upgrade setup is a newer build of the same product'
}
if ($Product -eq 'Desktop' -and !$DesktopUpgradeSetup) { $desktopSeed = Desktop-SetupRelease $cases.Desktop.setup }
if ($CoexistenceDirectory) {
    if (![IO.Path]::IsPathFullyQualified($CoexistenceDirectory)) { throw 'Coexistence coordination directory must be absolute' }
    $CoexistenceDirectory = (Resolve-Path -LiteralPath $CoexistenceDirectory).Path
    $phases = @((Read-Json (Join-Path $CoexistenceDirectory 'plan.json')).actions)
    $chosen = @('install','update','uninstall' | Where-Object { $phases -ccontains $_ })
    if (!$chosen.Count -or ($chosen -join '|') -cne ($phases -join '|') -or
        ($phases -ccontains 'update' -and !$DesktopUpgradeSetup)) { throw 'Use an ordered install/update/uninstall plan and supply the desktop update package when requested' }
}
$null=[IO.Directory]::CreateDirectory($fixture)
try {
    if ($Product -eq 'Desktop') {
        $installers = [ordered]@{
            baseline = [ordered]@{
                release = $desktopSeed
                sha256 = (Get-FileHash -LiteralPath $cases.Desktop.setup).Hash.ToLowerInvariant()
                authenticode = [string](Get-AuthenticodeSignature -LiteralPath $cases.Desktop.setup).Status
            }
        }
        if ($DesktopUpgradeSetup) {
            $installers.upgrade = [ordered]@{
                release = $desktopUpgrade
                sha256 = (Get-FileHash -LiteralPath $DesktopUpgradeSetup).Hash.ToLowerInvariant()
                authenticode = [string](Get-AuthenticodeSignature -LiteralPath $DesktopUpgradeSetup).Status
            }
        }
        Install-One Desktop
        if ($DesktopUpgradeSetup) {
            $upgradeEvidence = Upgrade-Desktop
        } else {
            $nativeOutput = Join-Path $fixture 'desktop-launch'
            $retainedProfile = Join-Path $nativeOutput 'retained-profile'
            $null = [IO.Directory]::CreateDirectory($retainedProfile)
            $path = Join-Path $retainedProfile 'retained-test-data.txt'
            $content = [guid]::NewGuid().ToString('N')
            [IO.File]::WriteAllText($path, $content)
            $dataProof = @{Path=$path; Content=$content}
            if ($SameVersionRepair) {
                $repairEvidence = Repair-Desktop $retainedProfile $installers.baseline.sha256
                Start-Exact $cases.Desktop.launcher @('--automatic-updates','off')
                $off = (Start-Exact $cases.Desktop.launcher @('--update-status') -Capture) | ConvertFrom-Json
                Check ($off.automatic -eq $false -and $null -eq $off.pending) 'Fixture opt-in was revoked without starting an update or the application'
            } elseif ($InstallerIdentityOnly) {
                $launcher = $cases.Desktop.launcher
                $before = (Start-Exact $launcher @('--update-status') -Capture) | ConvertFrom-Json
                Check ($before.automatic -eq $false -and $null -eq $before.pending) 'Fresh desktop installation has automatic updates disabled and no pending version'
                Start-Exact $launcher @('--automatic-updates','on')
                $on = (Start-Exact $launcher @('--update-status') -Capture) | ConvertFrom-Json
                Check ($on.automatic -eq $true) 'Explicitly enabling desktop automatic updates persists across launcher processes'
                Start-Exact $launcher @('--automatic-updates','off')
                $off = (Start-Exact $launcher @('--update-status') -Capture) | ConvertFrom-Json
                Check ($off.automatic -eq $false) 'Disabling desktop automatic updates persists without starting an update or an app'
            } else {
                $native = Join-Path $repo 'rust/desktop/tests/TestIsolatedHost.ps1'
                & $native -Executable $cases.Desktop.launcher -ReducedMotion -DataDirectory $retainedProfile -OutputDirectory $nativeOutput | Out-Host
                Check $true 'Installed desktop launcher reached verified Windows readiness'
            }
        }
        Uninstall-One Desktop
        Check ([IO.File]::ReadAllText($dataProof.Path) -ceq $dataProof.Content) 'Desktop uninstall preserved separate test data'
        $report = [ordered]@{
            scope='Desktop only. A fresh temporary directory and the verified absent per-user desktop AppId and Start-menu group.'
            measuredAt=[DateTimeOffset]::Now.ToString('o')
            desktop=$cases.Desktop.build
            nativeHostReadinessChecked=(!$InstallerIdentityOnly)
            installers=$installers
            checks=$results
        }
        if ($upgradeEvidence) { $report.desktopUpgrade = $upgradeEvidence }
        if ($repairEvidence) {
            Assert-RepairBytes $repairProof.Path $repairProof.Hash 'uninstalled synthetic profile'
            Check $true 'Uninstall left the synthetic appearance bytes untouched'
            $repairEvidence.uninstallPreservedAppearance = $true
            $report.sameVersionRepair = $repairEvidence
        }
        $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $reportDir 'installed-desktop.json') -Encoding utf8NoBOM
        $results
        return
    }
    Install-One Companion
    Check (!(Test-Path -LiteralPath $cases.Desktop.key)) 'Companion installed alone among the two new products'
    $profile=Join-Path $fixture 'test-profile'
    $opened=Start-Exact $cases.Companion.launcher @('--headless','--data-dir',$profile) -Async
    $line=$opened.StandardOutput.ReadLineAsync()
    if (!$line.Wait(10000)) { throw 'Timed out opening installed management endpoint' }
    $url=[uri]$line.Result
    if (!$url.IsLoopback -or $url.Fragment -notmatch '^#key=[A-Za-z0-9_-]+$') { throw 'Unexpected management entry' }
    $manager=$url.GetLeftPart([UriPartial]::Authority); $key=$url.Fragment.Substring(5)
    Pulse
    Install-One Desktop -Phase $(if ($phases -ccontains 'install') { 'install' })
    Pulse
    Check $true 'Companion management session survived desktop install'
    if ($DesktopUpgradeSetup) {
        $upgradeEvidence = Upgrade-Desktop -Phase $(if ($phases -ccontains 'update') { 'update' })
        Pulse
        Check $true 'Companion management session survived desktop setup upgrade and rollback'
    }
    Uninstall-One Desktop -Phase $(if ($phases -ccontains 'uninstall') { 'uninstall' })
    Pulse
    Check $true 'Companion management session survived desktop uninstall'
    $opened.Kill($true); $opened.WaitForExit(); $opened.Dispose(); $opened=$null
    Uninstall-One Companion
    Install-One Desktop
    Check (!(Test-Path -LiteralPath $cases.Companion.key)) 'Desktop installed alone among the two new products'
    Install-One Companion
    Uninstall-One Companion
    $after=(Start-Exact $cases.Desktop.launcher @('--build-info') -Capture) | ConvertFrom-Json
    Check ($after.product -eq $cases.Desktop.id) 'Desktop shortcut target runs after companion uninstall'
    Uninstall-One Desktop
    Check (Test-Path -LiteralPath $profile) 'Removing applications preserved separate test profile'
    $report = [ordered]@{scope='Real per-user installers and shortcuts. Legacy installation present'; measuredAt=[DateTimeOffset]::Now.ToString('o')
        desktop=$cases.Desktop.build; companion=$cases.Companion.build; checks=$results}
    if ($upgradeEvidence) { $report.desktopUpgrade = $upgradeEvidence }
    if ($CoexistenceDirectory) {
        Await-Sample 'result.json'
        $report.coexistence = Read-Json (Join-Path $CoexistenceDirectory 'result.json')
    }
    $report | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $reportDir 'installed-products.json') -Encoding utf8NoBOM
    $results
} catch {
    if ($CoexistenceDirectory) {
        try { Publish-Phase 'coordinator-error.json' @{utcMs=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds(); message=$_.Exception.Message} }
        catch {}
    }
    throw
} finally {
    if ($opened) { if (!$opened.HasExited) { $opened.Kill($true); $opened.WaitForExit() }; $opened.Dispose() }
    foreach ($kind in $cases.Keys) { Uninstall-One $kind }
    $directory = Get-Item -LiteralPath $fixture -ErrorAction SilentlyContinue
    if ($directory -and $directory.Parent.FullName -eq $parent -and $directory.Name -match '^prismglass-install-test-[a-f0-9]{32}$' -and !($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $directory.FullName -Recurse -Force
    }
}
