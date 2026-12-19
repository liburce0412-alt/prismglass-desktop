# Filesystem-only helpers for the disposable same-version Inno repair proof.
function Assert-HostedRepairRunner([bool]$Windows, [string]$Actions, [string]$Runner) {
    if (!$Windows -or $Actions -cne 'true' -or $Runner -cne 'github-hosted') {
        throw 'Same-version repair requires a disposable GitHub-hosted Windows runner'
    }
}
function Assert-RepairPathUnder([string]$Path, [string]$Root) {
    $relative = [IO.Path]::GetRelativePath($Root, $Path)
    if ([IO.Path]::IsPathRooted($relative) -or '..' -in ($relative -split '[\\/]') -or $relative -eq '.') {
        throw 'Repair evidence must have its own directory under RUNNER_TEMP'
    }
    $cursor = $Root
    foreach ($name in ($relative -split '[\\/]')) {
        $cursor = Join-Path $cursor $name
        try { $entry = Get-Item -LiteralPath $cursor -Force -ErrorAction Stop }
        catch [System.Management.Automation.ItemNotFoundException] { continue }
        if (!$entry.PSIsContainer -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Repair evidence path is not an isolated directory'
        }
    }
}
function Assert-RepairAbsentLink([string]$Path, [string]$Label) {
    # A dangling .lnk or reparse entry is still an existing item; never alter it.
    try { $null = Get-Item -LiteralPath $Path -Force -ErrorAction Stop }
    catch [System.Management.Automation.ItemNotFoundException] { return }
    throw "The $Label shortcut already exists; leave it untouched"
}
function Repair-Hash([string]$Path) {
    $entry = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($entry.PSIsContainer -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Repair byte checks apply only to regular owned files'
    }
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Assert-RepairBytes([string]$Path, [string]$Expected, [string]$Label) {
    if ((Repair-Hash $Path) -cne $Expected) { throw "Repair changed $Label bytes" }
}
