; ARGBfy Windows Installer (Inno Setup 6)
; Build with: iscc /DAppVersion=1.0.4 /DAppArch=x86_64 /DBinDir=..\..\target\x86_64-pc-windows-msvc\release packaging\windows\argbfy.iss

#ifndef AppVersion
  #define AppVersion "1.0.4"
#endif
#ifndef AppArch
  #define AppArch "x86_64"
#endif
#ifndef BinDir
  #define BinDir "..\..\target\release"
#endif

[Setup]
AppId={{A7E4C92B-5F14-4C93-9B72-19AF0B05A8F1}
AppName=ARGBfy
AppVersion={#AppVersion}
AppPublisher=Jahanzaib Durrani
AppPublisherURL=https://github.com/jahkd/ARGBfy
AppSupportURL=https://github.com/jahkd/ARGBfy/issues
DefaultDirName={localappdata}\ARGBfy
DefaultGroupName=ARGBfy
PrivilegesRequired=lowest
OutputDir=..\..\dist\release
OutputBaseFilename=argbfy-{#AppVersion}-windows-{#AppArch}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
SetupIconFile=argbfy.ico
UninstallDisplayIcon={app}\argbfy-gui.exe
; AppArch is the release asset token: x86_64, aarch64 or i686.
; x64compatible also allows Windows 11 on Arm with x64 emulation.
; x86compatible allows every Windows edition. A 32-bit build installs in 32-bit mode.
#if AppArch == "aarch64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#elif AppArch == "i686"
ArchitecturesAllowed=x86compatible
#elif AppArch == "x86_64"
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#else
  #error Unsupported AppArch. Use x86_64, aarch64 or i686.
#endif

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
Name: "autostart"; Description: "Start the ARGBfy daemon and the tray icon at login, and apply the startup profile"; GroupDescription: "Startup:"; Flags: unchecked
Name: "addtopath"; Description: "Add ARGBfy CLI (argbfy.exe) to user PATH"; GroupDescription: "CLI:"; Flags: checkedonce

[Files]
Source: "{#BinDir}\argbfy.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\argbfy-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\fonts\LICENSE-DejaVu.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ARGBfy"; Filename: "{app}\argbfy-gui.exe"
Name: "{group}\Uninstall ARGBfy"; Filename: "{uninstallexe}"
Name: "{autodesktop}\ARGBfy"; Filename: "{app}\argbfy-gui.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ARGBfy"; ValueData: """{app}\argbfy-gui.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
; Start the daemon and the tray again if Setup stopped them for an upgrade.
; The tray continues to run, so Setup must not wait for it.
Filename: "{app}\argbfy-gui.exe"; Parameters: "--minimized"; Flags: nowait runhidden; Check: SetupStoppedPrograms
Filename: "{app}\argbfy-gui.exe"; Description: "Launch ARGBfy"; Flags: nowait postinstall skipifsilent

[Code]
var
  ProgramsStopped: Boolean;

function SetupStoppedPrograms: Boolean;
begin
  Result := ProgramsStopped;
end;

function IsRunning(ExeName: string): Boolean;
var
  ResultCode: Integer;
begin
  Result := Exec(ExpandConstant('{cmd}'),
    ExpandConstant('/C {sys}\tasklist.exe /NH /FI "IMAGENAME eq ') + ExeName +
    ExpandConstant('" | {sys}\find.exe /I "') + ExeName + '"',
    '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
end;

{ Wait up to 5 seconds. Return True when the program does not run. }
function WaitForExit(ExeName: string): Boolean;
var
  Attempt: Integer;
begin
  Result := not IsRunning(ExeName);
  for Attempt := 1 to 20 do
  begin
    if Result then
      exit;
    Sleep(250);
    Result := not IsRunning(ExeName);
  end;
end;

{ The daemon has no window, so Windows cannot close it with a message. }
{ Versions before 1.3.0 do not know the stop command. For these, use taskkill. }
procedure StopDaemon;
var
  ResultCode: Integer;
  Accepted: Boolean;
begin
  if not IsRunning('argbfy.exe') then
    exit;
  ProgramsStopped := True;
  Accepted := Exec(ExpandConstant('{app}\argbfy.exe'), 'stop', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode) and (ResultCode = 0);
  if Accepted and WaitForExit('argbfy.exe') then
    exit;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM argbfy.exe', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  WaitForExit('argbfy.exe');
end;

{ Close the window and the tray icon. They are two processes of one program. }
procedure CloseGui;
var
  ResultCode: Integer;
begin
  if not IsRunning('argbfy-gui.exe') then
    exit;
  ProgramsStopped := True;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM argbfy-gui.exe', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  if WaitForExit('argbfy-gui.exe') then
    exit;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM argbfy-gui.exe', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  WaitForExit('argbfy-gui.exe');
end;

{ Restore the Dynamic Lighting settings that ARGBfy changed. }
procedure ReleaseDynamicLighting;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{app}\argbfy.exe'), 'dynamic-lighting release --once', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if FileExists(ExpandConstant('{app}\argbfy.exe')) then
  begin
    CloseGui;
    StopDaemon;
  end;
end;

{ Remove only the exact folder of ARGBfy. Keep all other items of the user PATH. }
procedure RemoveFromPath(AppDir: string);
var
  Remaining, Kept, Item: string;
  Separator: Integer;
  Found: Boolean;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Remaining) then
    exit;
  Kept := '';
  Found := False;
  while Remaining <> '' do
  begin
    Separator := Pos(';', Remaining);
    if Separator = 0 then
      Separator := Length(Remaining) + 1;
    Item := Copy(Remaining, 1, Separator - 1);
    Delete(Remaining, 1, Separator);
    if CompareText(Item, AppDir) = 0 then
      Found := True
    else
      Kept := Kept + ';' + Item;
  end;
  if Found then
    RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Copy(Kept, 2, Length(Kept)));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    CloseGui;
    StopDaemon;
    ReleaseDynamicLighting;
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    RemoveFromPath(ExpandConstant('{app}'));
    { The GUI can make this value too, so the uninstall log does not always have it. }
    RegDeleteValue(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'ARGBfy');
  end;
end;

function NeedsAddPath(Param: string): boolean;
var
  OrigPath: string;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;
  Result := Pos(';' + UpperCase(Param) + ';', ';' + UpperCase(OrigPath) + ';') = 0;
end;
