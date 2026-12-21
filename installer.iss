#ifndef MyAppVersion
  #define MyAppVersion "2.1.0-beta.1"
#endif
#define MyAppName "!Download"
#define MyAppPublisher "Juan Corporation"
#define MyAppURL "https://github.com/juanpqsi279-lgtm/Download"
#define MyAppExeName "!Download.exe"

[Setup]
AppId={{8F6E6E8A-5C8C-4E12-A3E4-69F0A7C2D110}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\Programs\{#MyAppPublisher}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
OutputDir=dist
OutputBaseFilename=Download-Setup-v{#MyAppVersion}
SetupIconFile=static\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/normal
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=force
RestartApplications=no

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[InstallDelete]
Type: filesandordirs; Name: "{app}\_internal"
Type: filesandordirs; Name: "{app}\runtime"
Type: filesandordirs; Name: "{app}\site-packages"
Type: filesandordirs; Name: "{app}\app"
Type: filesandordirs; Name: "{app}\scripts"
Type: files; Name: "{app}\desktop_main.py"
Type: files; Name: "{app}\Abrir !Download.bat"
Type: filesandordirs; Name: "{localappdata}\Juan Corporation\!Download\app"

[Files]
Source: "dist\!Download\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#MyAppExeName}"; Flags: nowait postinstall; Check: ShouldAutoRelaunch

[Code]
function ShouldAutoRelaunch(): Boolean;
var
  I: Integer;
begin
  Result := WizardSilent();
  if not Result then
    Exit;
  for I := 1 to ParamCount do
  begin
    if CompareText(ParamStr(I), '/NORELAUNCH') = 0 then
    begin
      Result := False;
      Exit;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  DesktopShortcut: String;
begin
  if CurStep = ssPostInstall then
  begin
    RegDeleteKeyIncludingSubkeys(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\!Download');
    DesktopShortcut := ExpandConstant('{autodesktop}\{#MyAppName}.lnk');
    if WizardSilent() and FileExists(DesktopShortcut) then
    begin
      CreateShellLink(
        DesktopShortcut,
        '{#MyAppName} - Juan Corporation',
        ExpandConstant('{app}\{#MyAppExeName}'),
        '',
        ExpandConstant('{app}'),
        ExpandConstant('{app}\{#MyAppExeName}'),
        0,
        SW_SHOWNORMAL
      );
    end;
  end;
end;
