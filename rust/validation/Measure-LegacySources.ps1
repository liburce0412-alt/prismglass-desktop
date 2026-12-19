param(
    [Parameter(Mandatory)][string]$Cli,
    [string]$Output = 'artifacts/rust-migration/baseline'
)
$ErrorActionPreference = 'Stop'
$project = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$cliPath = (Resolve-Path -LiteralPath $Cli).Path
$report = [IO.Path]::GetFullPath($Output, $project)
$scopes = @('src', 'rainmeter', 'scripts', 'tools', 'integrations', 'packaging', 'VERSION')
$version = (& $cliPath --version).Trim()
if ($LASTEXITCODE -ne 0 -or $version -ne 'rust-anything 2.1.0') { throw "Expected rust-anything 2.1.0, got $version" }
$snapshot = [IO.Directory]::CreateTempSubdirectory('prismglass-legacy-source-').FullName
Push-Location -LiteralPath $project
try {
    $commit = (git rev-parse HEAD).Trim()
    if ($LASTEXITCODE) { throw 'Cannot identify source revision' }
    $files = @(git -c core.quotepath=false ls-files --cached --others --exclude-standard -- @scopes)
    if ($LASTEXITCODE) { throw 'Cannot enumerate working sources' }
    $changes = @(git -c core.quotepath=false diff --no-renames --name-only HEAD -- @scopes)
    if ($LASTEXITCODE) { throw 'Cannot identify modified files' }
    $changes += @(git -c core.quotepath=false ls-files --others --exclude-standard -- @scopes)
    if ($LASTEXITCODE) { throw 'Cannot identify added files' }
    $count = 0
    foreach ($relative in $files) {
        if (!(Test-Path -LiteralPath $relative -PathType Leaf)) { continue }
        $copy = Join-Path $snapshot $relative
        $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($copy))
        [IO.File]::Copy((Join-Path $project $relative), $copy)
        $count++
    }
    $null = [IO.Directory]::CreateDirectory($report)
    $commands = @()
    $summaries = [ordered]@{}
    foreach ($language in 'csharp','ts','python') {
        $path = Join-Path $report "analyze-$language.json"
        $arguments = @('analyze', $snapshot, '--whole-app', '--lang', $language, '--json', '-o', $path)
        & $cliPath @arguments
        if ($LASTEXITCODE) { throw "Analysis failed for $language" }
        $result = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
        if ($result.schema -ne 'rust-anything/analyze@1') { throw "Unexpected schema in $path" }
        $commands += ,(@($cliPath) + $arguments)
        $summaries[$language] = $result.summary
    }
    $inputs = foreach ($relative in ($changes | Sort-Object -Unique)) {
        $path = Join-Path $snapshot $relative
        [ordered]@{ path=$relative; sha256=if (Test-Path -LiteralPath $path) { (Get-FileHash -LiteralPath $path).Hash } else { $null } }
    }
    $record = [ordered]@{
        tool=$version; executableSha256=(Get-FileHash -LiteralPath $cliPath).Hash
        releaseZipSha256='ffa1bf427816d28cfa4a2c84dd5a1503474e74091b60cbb21f1e653734082197'
        measuredAt=[DateTimeOffset]::Now.ToString('o'); commit=$commit; sourcePaths=$scopes
        fileCount=$count; changedWorkingInputs=@($inputs); commands=$commands; summary=$summaries
    }
    $record | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath (Join-Path $report 'input-and-results.json') -Encoding utf8NoBOM
    $summaries | ConvertTo-Json -Depth 3
} finally {
    Pop-Location
    $absolute = [IO.Path]::GetFullPath($snapshot)
    if ([IO.Path]::GetDirectoryName($absolute) -eq [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetTempPath()) -and
        [IO.Path]::GetFileName($absolute).StartsWith('prismglass-legacy-source-')) {
        Remove-Item -LiteralPath $absolute -Recurse -Force
    }
}
