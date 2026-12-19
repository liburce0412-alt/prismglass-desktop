#ifndef Product
  #error Use Build-Products.ps1 to supply the product manifest and files.
#endif

[Setup]
AppId={#AppId}
AppName={#Title}
AppPublisher=PrismGlass
AppVersion={#Version}
VersionInfoVersion={#Version}.0
VersionInfoProductTextVersion={#Version}+{#Build}
DefaultDirName={localappdata}\Programs\{#Folder}
DefaultGroupName={#Title}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesEnvironment=no
CloseApplications=no
RestartApplications=no
WizardStyle=modern
SetupIconFile={#Icon}
UninstallDisplayIcon={app}\{#Product}-launcher.exe
Compression=lzma2/fast
SolidCompression=no
OutputDir={#OutputRoot}
OutputBaseFilename={#Product}-{#Version}-{#Build}-setup
LicenseFile={#LicensePath}

[Languages]
Name: chinesesimp; MessagesFile: "../../packaging/ChineseSimplified.isl"

[Tasks]
Name: desktopicon; Description: "创建桌面快捷方式"
Name: autostart; Description: "登录后启动{#Title}"; Flags: unchecked

[Files]
Source: "{#Launcher}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Manifest}"; DestDir: "{app}"; DestName: "seed.json"; Flags: onlyifdoesntexist
Source: "{#Offered}"; DestDir: "{app}"; DestName: "offered.json"; Flags: ignoreversion
#if Product == "prismglass-desktop"
; A separately launched installer is an explicit manual upgrade, not a network offer.
Source: "{#Offered}"; DestDir: "{app}"; DestName: "installer-offered.json"; Flags: ignoreversion
#endif
Source: "{#Icon}"; DestDir: "{app}"; DestName: "PrismGlass.ico"; Flags: ignoreversion
Source: "{#Manifest}"; DestDir: "{app}\versions\{#Version}-{#Build}"; DestName: "manifest.json"; Flags: ignoreversion
#include FileList

[Icons]
Name: "{userprograms}\{#Title}\{#Title}"; Filename: "{app}\{#Product}-launcher.exe"; IconFilename: "{app}\PrismGlass.ico"
Name: "{userdesktop}\{#Title}"; Filename: "{app}\{#Product}-launcher.exe"; IconFilename: "{app}\PrismGlass.ico"; Tasks: desktopicon
Name: "{userstartup}\{#Title}"; Filename: "{app}\{#Product}-launcher.exe"; IconFilename: "{app}\PrismGlass.ico"; Parameters: "{#StartupArgs}"; Tasks: autostart

[Run]
Filename: "{app}\{#Product}-launcher.exe"; Description: "打开{#Title}"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\{#Product}-launcher.exe"; Parameters: "--remove-update-files"; Flags: runhidden waituntilterminated skipifdoesntexist

[UninstallDelete]
Type: files; Name: "{app}\active.json"
Type: files; Name: "{app}\offered.json"
Type: files; Name: "{app}\download.lock"
Type: files; Name: "{app}\host.lock"
Type: files; Name: "{app}\updates-disabled"
Type: files; Name: "{app}\updates-enabled"
Type: files; Name: "{app}\last-update-error.txt"
Type: dirifempty; Name: "{app}\versions"

[Code]
function OpenExisting(Path: String; Access, Sharing, Security, Disposition, Flags, Template: LongWord): THandle;
  external 'CreateFileW@kernel32.dll stdcall';
function LockByte(Handle: THandle; OffsetLow, OffsetHigh, SizeLow, SizeHigh: LongWord): Integer;
  external 'LockFile@kernel32.dll stdcall';
function ReleaseHandle(Handle: THandle): Integer;
  external 'CloseHandle@kernel32.dll stdcall';

function IdleAt(Dir: String): Boolean;
var
  Handle: THandle;
  Path: String;
begin
  Path := Dir + '\host.lock';
  Result := not FileExists(Path);
  if Result then Exit;
  Handle := OpenExisting(Path, $C0000000, 7, 0, 3, 0, 0);
  if Handle = THandle(-1) then Exit;
  Result := LockByte(Handle, 0, 0, 1, 0) <> 0;
  ReleaseHandle(Handle);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Dir, Launcher: String;
  Entry: TFindRec;
begin
  Dir := ExpandConstant('{app}');
  Launcher := Dir + '\{#Product}-launcher.exe';
  Result := '';
  if FileExists(Launcher) and FileExists(Dir + '\seed.json') then begin
    if not IdleAt(Dir) then
      Result := '请先退出此应用，再重试安装。';
  end else if DirExists(Dir) and FindFirst(Dir + '\*', Entry) then begin
    try
      repeat
        if (Entry.Name <> '.') and (Entry.Name <> '..') then begin
          Result := '请选择一个空目录，以保护已有应用和文件。';
          Break;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
  end;
end;

function InitializeUninstall(): Boolean;
begin
  Result := IdleAt(ExpandConstant('{app}'));
  if not Result then MsgBox('请先退出此应用，再重试卸载。', mbInformation, MB_OK);
end;
