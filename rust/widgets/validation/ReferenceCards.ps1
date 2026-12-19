param(
    [Parameter(Mandatory)][string]$Install,
    [Parameter(Mandatory)][string]$Rainmeter,
    [Parameter(Mandatory)][string]$Output,
    [Parameter(Mandatory)][string]$Scratch,
    [string[]]$Names=@('Weather','System','Clock','Calendar','Battery','Folders','Music','Focus','Tools','BreathingOrb','DigitalClock','Moon','Hourglass','SunPath','YearDots','Tide','Orrery','Bonsai','Photo','Photo2','Photo3','Photo4','Photo5','Photo6')
)
$ErrorActionPreference='Stop'
$installPath = (Resolve-Path -LiteralPath $Install).Path
$application=Join-Path $installPath 'LiquidDesktop'
$version=(Get-Item -LiteralPath (Join-Path $application 'LiquidDesktop.exe')).VersionInfo.ProductVersion
$installedSkins=(Resolve-Path -LiteralPath ([IO.File]::ReadAllText((Join-Path $application 'skin-path.txt')).Trim())).Path
if ((Split-Path $installedSkins -Leaf) -ne 'PrismGlass' -or $version -notlike '2.0.1*') { throw 'Expected installed PrismGlass 2.0.1' }
$binary=(Resolve-Path -LiteralPath $Rainmeter).Path
$base=(Resolve-Path -LiteralPath $Scratch).Path
$fixture=Join-Path $base ('widget-reference-'+[guid]::NewGuid().ToString('N'))
$out = [IO.Path]::GetFullPath($Output)
$skins=Join-Path $fixture 'Skins/PrismGlass'
$data=Join-Path $fixture 'LiquidDesktop'
$resources=Join-Path $skins '@Resources'
$exe=Join-Path $fixture 'ReferenceCards.exe'
New-Item -ItemType Directory -Path $skins, $resources, $data, $out -Force | Out-Null
function Write-ReferenceSkin([string]$source, [string]$target) {
    $text = [IO.File]::ReadAllText($source).Replace($installPath,$fixture)
    $text = [regex]::Replace($text,'(?m)^URL=https?://.*$','URL=')
    [IO.File]::WriteAllText($target,$text,[Text.Encoding]::Unicode)
}
try {
    Write-Output "Rendering installed skins for $version."
    foreach($file in Get-ChildItem -LiteralPath (Join-Path $installedSkins '@Resources') -File) {
        if ($file.Extension -in '.lua','.inc' -and $file.Name -ne 'Dock.lua') {
            Write-ReferenceSkin $file.FullName (Join-Path $resources $file.Name)
        }
    }
    foreach ($folder in 'AmbientArt','WidgetArt') {
        Copy-Item -LiteralPath (Join-Path $installedSkins "@Resources/$folder") -Destination $resources -Recurse
    }
    Copy-Item -LiteralPath (Join-Path $application 'weather-scenes.png') -Destination $data
    $photos=Join-Path $data 'photo-cards'
    $inputs=Join-Path (Split-Path $out -Parent) 'fixture-photos'
    New-Item -ItemType Directory -Path $photos -Force | Out-Null
    foreach($n in 2..6) {
        $id="Photo$n"
        if($Names -notcontains $id) { continue }
        $source=Join-Path $inputs "$id.png"
        if(!(Test-Path -LiteralPath $source)){throw 'Run private_all_widget_cards to create the fixture photos first.'}
        $image=[Drawing.Image]::FromFile($source)
        try {
            $scale=280.0/[Math]::Max($image.Width,$image.Height)
            $width=[Math]::Round($image.Width*$scale)+10
            $height=[Math]::Round($image.Height*$scale)+10
        } finally { $image.Dispose() }
        $token=[Guid]::NewGuid().ToString('N')
        Copy-Item -LiteralPath $source -Destination (Join-Path $photos "$token.png")
        @($token,$width,$height,$id) | Set-Content -LiteralPath (Join-Path $photos "$id.txt") -Encoding utf8
    }
    $settings = @('[Rainmeter]',"SkinPath=$fixture\Skins\",'Logging=1','DisableVersionCheck=1','ShowTrayIcon=0')
    foreach ($name in $Names) {
        if($name -notmatch '^[A-Za-z0-9]+$' -or $name -eq 'Dock') {throw 'Unexpected skin'}
        $folder = Join-Path $skins $name
        New-Item -ItemType Directory -Path $folder | Out-Null
        Write-ReferenceSkin (Join-Path $installedSkins "$name/Main.ini") (Join-Path $folder 'Main.ini')
        $settings += @("[PrismGlass\$name]",'Active=1','WindowX=300','WindowY=180','AlwaysOnTop=0','SavePosition=0','Draggable=0')
    }
    $now=[DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $day=[Math]::Floor(($now+28800)/86400)*86400-28800
    $body=@{utc_offset_seconds=28800;daily=@{sunrise=@($day+22200);sunset=@($day+63600)}} | ConvertTo-Json -Compress
    @{fetchedAt=$now*1000;body=$body} | ConvertTo-Json -Compress | Set-Content -LiteralPath (Join-Path $data 'weather-cache.json') -Encoding utf8
    @("stamp=$now",'version=1','tasksAvailable=1','taskPending=2','taskTotal=3','taskFirst=预约自习室','countdownTitle=新年','countdownDate=2030-01-01','focusAvailable=1','focusTotal=1500','focusRemaining=1500','focusDeadline=0','focusCompleted=0','weatherTemp=15','weatherCode=2','weatherLocation=南昌') | Set-Content -LiteralPath (Join-Path $data 'widget-work-context.txt') -Encoding utf8
    @('weatherReady=1','weatherSharedTemp=15','weatherSharedHigh=17','weatherSharedLow=9','weatherSharedCode=2',
      'weatherSharedLocation=南昌','weatherSharedUtcOffsetSeconds=28800','weatherSharedIsDay=True',
      "weatherSharedUpdatedAt=$($now*1000)","weatherSharedFetchedAt=$($now*1000)","weatherSharedValidUntil=$(($now+3600)*1000)",
      'weatherSharedSource=固定样例') | Add-Content -LiteralPath (Join-Path $data 'widget-work-context.txt') -Encoding utf8
    "$now Sky" | Set-Content -LiteralPath (Join-Path $data 'heartbeat.txt') -Encoding utf8
    'true' | Set-Content -LiteralPath (Join-Path $data 'paused.txt') -Encoding utf8
    $settings | Set-Content -LiteralPath (Join-Path $fixture 'Rainmeter.ini') -Encoding unicode
    $Names | Set-Content -LiteralPath (Join-Path $fixture 'skins.txt') -Encoding utf8
    & "$env:WINDIR/Microsoft.NET/Framework64/v4.0.30319/csc.exe" /nologo /target:exe /platform:x64 ("/out:"+$exe) /r:System.Drawing.dll (Join-Path $PSScriptRoot 'ReferenceCards.cs')
    if($LASTEXITCODE) { throw 'Reference probe compilation failed' }
    & $exe $binary $fixture $out
    if ($LASTEXITCODE) { throw "Reference probe failed ($LASTEXITCODE)" }
} finally {
    $fullPath=(Resolve-Path -LiteralPath $fixture).Path
    if((Split-Path -Parent $fullPath) -ne $base -or (Split-Path -Leaf $fullPath) -notmatch '^widget-reference-[0-9a-f]{32}$'){throw 'Unexpected scratch path'}
    Remove-Item -LiteralPath $fullPath -Recurse -Force
    if(Test-Path -LiteralPath $fullPath) { throw 'Reference cleanup failed' }
}
