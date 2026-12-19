# Portable safety/negative controls. Never starts Setup, invokes COM, or
# writes actual Desktop/Startup folders, registry keys, or a user profile.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'InstallerRepairProof.ps1')
function Reject([scriptblock]$Body, [string]$Message) {
    $caught = $null
    try { & $Body | Out-Null } catch { $caught = $_.Exception.Message }
    if ($caught -notlike "*$Message*") { throw "Expected rejection matching '$Message', got '$caught'" }
}
$fixture = [IO.Directory]::CreateTempSubdirectory('prismglass-repair-proof-')
try {
    $root = $fixture.FullName
    Assert-HostedRepairRunner $true 'true' 'github-hosted'
    Reject { Assert-HostedRepairRunner $false 'true' 'github-hosted' } 'disposable GitHub-hosted Windows'
    Reject { Assert-HostedRepairRunner $true 'true' 'self-hosted' } 'disposable GitHub-hosted Windows'
    Reject { Assert-HostedRepairRunner $true 'false' 'github-hosted' } 'disposable GitHub-hosted Windows'

    $evidence = Join-Path $root 'new-evidence'
    Assert-RepairPathUnder $evidence $root
    Reject { Assert-RepairPathUnder $root $root } 'own directory'
    $outside = Join-Path (Split-Path -Parent $root) ($fixture.Name + '-other')
    Reject { Assert-RepairPathUnder $outside $root } 'own directory'

    $link = Join-Path $root '合成 Startup.lnk'
    Assert-RepairAbsentLink $link 'Synthetic Startup'
    [IO.File]::WriteAllBytes($link, [byte[]](76, 0, 255))
    $same = Repair-Hash $link
    Reject { Assert-RepairAbsentLink $link 'Synthetic Startup' } 'shortcut already exists'
    Assert-RepairBytes $link $same 'existing synthetic shortcut'
    Reject { Assert-RepairPathUnder (Join-Path $link 'evidence') $root } 'isolated directory'
    Reject { Repair-Hash $root } 'regular owned files'

    $profile = Join-Path $root 'appearance.json'
    [IO.File]::WriteAllBytes($profile, [byte[]](0, 33, 255, 19))
    $initial = Repair-Hash $profile
    Assert-RepairBytes $profile $initial 'synthetic byte fixture'
    [IO.File]::WriteAllBytes($profile, [byte[]](0, 33, 254, 19))
    Reject { Assert-RepairBytes $profile $initial 'synthetic byte fixture' } 'changed synthetic byte fixture bytes'

    'Same-version Inno repair safety controls: hosted guard, evidence path confinement, refusal of an existing shortcut, and byte drift detected.'
} finally {
    $fixture.Delete($true)
}
