; ARGBfy Windows Installer (Inno Setup 6)
; Build with: iscc /DAppVersion=1.0.1 /DAppArch=x86_64 /DBinDir=..\..\target\x86_64-pc-windows-msvc\release packaging\windows\argbfy.iss

#ifndef AppVersion
  #define AppVersion "1.0.2"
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
#if AppArch == "aarch64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Tasks]
Name: "desktopicon"; Description: "Create a &Desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked
Name: "autostart"; Description: "Launch ARGBfy at Windows startup"; GroupDescription: "Startup:"; Flags: unchecked
Name: "addtopath"; Description: "Add ARGBfy CLI (argbfy.exe) to user PATH"; GroupDescription: "CLI:"; Flags: checkedonce

[Files]
Source: "{#BinDir}\argbfy.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\argbfy-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\ARGBfy"; Filename: "{app}\argbfy-gui.exe"
Name: "{group}\Uninstall ARGBfy"; Filename: "{uninstallexe}"
Name: "{autodesktop}\ARGBfy"; Filename: "{app}\argbfy-gui.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ARGBfy"; ValueData: """{app}\argbfy-gui.exe"" --minimized"; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NeedsAddPath(ExpandConstant('{app}'))

[Run]
Filename: "{app}\argbfy-gui.exe"; Description: "Launch ARGBfy"; Flags: nowait postinstall skipifsilent

[Code]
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
