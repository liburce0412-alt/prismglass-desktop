param(
    [Parameter(Mandatory)][string]$Pegline,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$Scratch
)
$ErrorActionPreference='Stop'
$app=(Resolve-Path -LiteralPath $Pegline).Path
if((Split-Path $app -Leaf) -ne 'Pegline.exe'){throw 'Expected the installed Pegline renderer'}
$base=(Resolve-Path -LiteralPath $Scratch).Path
$probe=Join-Path $base ('pegline-reference-'+[guid]::NewGuid().ToString('N')+'.exe')
$framework=Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319'
$refs=@('WindowsBase','PresentationCore','PresentationFramework') | ForEach-Object { '/r:'+(Join-Path $framework "WPF/$_.dll") }
try {
    & (Join-Path $framework 'csc.exe') /nologo /platform:x64 /target:exe ("/out:"+$probe) /r:System.Xaml.dll @refs (Join-Path $PSScriptRoot 'ReferenceEditor.cs')
    if($LASTEXITCODE){throw 'Pegline reference probe compilation failed'}
    & $probe $app ([IO.Path]::GetFullPath($Output))
    if($LASTEXITCODE){throw "Pegline reference render failed ($LASTEXITCODE)"}
} finally {
    if(Test-Path -LiteralPath $probe){
        $target=(Resolve-Path -LiteralPath $probe).Path
        if((Split-Path $target -Parent) -ne $base -or (Split-Path $target -Leaf) -notmatch '^pegline-reference-[0-9a-f]{32}\.exe$'){throw 'Unexpected probe path'}
        Remove-Item -LiteralPath $target -Force
        if(Test-Path -LiteralPath $target){throw 'Reference cleanup failed'}
    }
}
