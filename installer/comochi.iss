; CoMochi installer. Built by installer\build.ps1 once per architecture:
;   iscc /DAppVersion=0.3.0 /DArch=x64   /DBinDir=<folder with the x64 programs>   comochi.iss
;   iscc /DAppVersion=0.3.0 /DArch=arm64 /DBinDir=<folder with the arm64 programs> comochi.iss
; Installs for the current user only (no administrator rights needed).

#ifndef AppVersion
  #error Pass /DAppVersion=x.y.z
#endif
#ifndef Arch
  #error Pass /DArch=x64 or /DArch=arm64
#endif
#ifndef BinDir
  #error Pass /DBinDir=<folder with mochictl.exe, mochid.exe and comochi-desktop.exe>
#endif

#define Root ".."

[Setup]
AppId={{8F3D2C71-5B0E-4E57-9C3A-2E6A1D4B7C90}
AppName=CoMochi
AppVersion={#AppVersion}
AppVerName=CoMochi {#AppVersion}
AppPublisher=MilkmanAbi
AppPublisherURL=https://github.com/MilkmanAbi/CoMochi
AppSupportURL=https://github.com/MilkmanAbi/CoMochi/issues
AppUpdatesURL=https://github.com/MilkmanAbi/CoMochi/releases
DefaultDirName={autopf}\CoMochi
DefaultGroupName=CoMochi
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif
OutputDir={#Root}\dist
OutputBaseFilename=CoMochi-Setup-{#AppVersion}-{#Arch}
SetupIconFile={#Root}\assets\comochi.ico
WizardImageFile={#Root}\assets\installer-wizard.bmp
WizardSmallImageFile={#Root}\assets\installer-small.bmp
UninstallDisplayIcon={app}\comochi-desktop.exe
UninstallDisplayName=CoMochi
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
LicenseFile={#Root}\LICENSE
ChangesEnvironment=yes
CloseApplications=no
VersionInfoVersion={#AppVersion}
VersionInfoProductName=CoMochi
VersionInfoDescription=CoMochi setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "path"; Description: "Let agents run ""mochictl"" from any terminal (adds CoMochi to your PATH)"
Name: "startup"; Description: "Show the CoMochi icon in the notification area when you sign in"

[Files]
Source: "{#BinDir}\mochictl.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\mochid.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\comochi-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\comochi-practice.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\docs\*.md"; DestDir: "{app}\docs"; Flags: ignoreversion
Source: "{#Root}\skills\comochi\SKILL.md"; DestDir: "{app}\skills\comochi"; Flags: ignoreversion
Source: "{#Root}\assets\comochi-256.png"; DestDir: "{app}\assets"; Flags: ignoreversion
Source: "{#Root}\assets\comochi.svg"; DestDir: "{app}\assets"; Flags: ignoreversion

[Icons]
Name: "{group}\CoMochi"; Filename: "{app}\comochi-desktop.exe"; Parameters: "app"; Comment: "Choose what CoMochi does, connect an AI, or chat"
Name: "{group}\CoMochi agent skill"; Filename: "{app}\skills\comochi\SKILL.md"
Name: "{group}\Uninstall CoMochi"; Filename: "{uninstallexe}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "CoMochi"; ValueData: """{app}\comochi-desktop.exe"""; Flags: uninsdeletevalue; Tasks: startup; Check: StartupWanted
; Made in the app instead: removed with it all the same.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "CoMochi"; Flags: uninsdeletevalue

[InstallDelete]
; Programs moved aside by an earlier update, once nothing runs them.
Type: files; Name: "{app}\*.old"

[UninstallDelete]
Type: files; Name: "{app}\*.old"

[Run]
; An update (also a silent one, from "mochictl update") brings back the icon
; if it was showing; a first install offers to start it.
Filename: "{app}\comochi-desktop.exe"; Flags: nowait; Check: TrayWasRunning
Filename: "{app}\comochi-desktop.exe"; Parameters: "app"; Description: "Open CoMochi now"; Flags: postinstall nowait skipifsilent; Check: not TrayWasRunning

[Code]
const
  EnvironmentKey = 'Environment';
  ToastIdentity = 'Software\Classes\AppUserModelId\CoMochi';
  ToastClass = 'Software\Classes\CLSID\{5C0A3E0E-7D1F-4B7C-9A51-2F6BC0D3A11D}';

var
  { The notification-area icon was showing before the install stopped it. }
  TrayShowing: Boolean;
  { CoMochi was installed here before. }
  Updating: Boolean;

function TrayWasRunning: Boolean;
begin
  Result := TrayShowing;
end;

{ Whether to add the sign-in entry. A silent update remembers the choice made at
  the first install; the person may have switched it off in the app since. }
function StartupWanted: Boolean;
begin
  Result := not (WizardSilent and Updating) or
    RegValueExists(HKEY_CURRENT_USER, 'Software\Microsoft\Windows\CurrentVersion\Run', 'CoMochi');
end;

{ Stops a running CoMochi so its files can be replaced or removed. }
procedure StopCoMochi(Dir: String);
var
  Code: Integer;
begin
  if FileExists(Dir + '\mochictl.exe') then
    Exec(Dir + '\mochictl.exe', 'daemon stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
  { taskkill exits with 0 only when it stopped something. }
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM comochi-desktop.exe', '', SW_HIDE,
    ewWaitUntilTerminated, Code) and (Code = 0) then
    TrayShowing := True;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM mochid.exe', '', SW_HIDE,
    ewWaitUntilTerminated, Code);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Updating := FileExists(ExpandConstant('{app}\mochictl.exe'));
  StopCoMochi(ExpandConstant('{app}'));
  Result := '';
end;

{ Whether a folder is already one of the entries of the user's PATH. }
function OnPath(Dir: String): Boolean;
var
  Path: String;
begin
  Result := False;
  if RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Path) then
    Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Path) + ';') > 0;
end;

procedure AddToPath(Dir: String);
var
  Path: String;
begin
  if OnPath(Dir) then
    exit;
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Path) then
    Path := '';
  if (Path <> '') and (Copy(Path, Length(Path), 1) <> ';') then
    Path := Path + ';';
  RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Path + Dir);
end;

procedure RemoveFromPath(Dir: String);
var
  Path: String;
  At: Integer;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Path) then
    exit;
  Path := ';' + Path + ';';
  At := Pos(';' + Uppercase(Dir) + ';', Uppercase(Path));
  if At = 0 then
    exit;
  Delete(Path, At, Length(Dir) + 1);
  Path := Copy(Path, 2, Length(Path) - 2);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, EnvironmentKey, 'Path', Path);
end;

{ Windows lets a running program's file be renamed but not replaced, so one
  still in use (the "mochictl update" that started this install, or an agent's
  "mochictl mcp") is moved aside; [InstallDelete] removes it next time. }
procedure MoveAside(Path: String);
var
  I: Integer;
  Spare: String;
begin
  if (not FileExists(Path)) or DeleteFile(Path) then
    exit;
  for I := 1 to 9 do
  begin
    Spare := Path + '.' + IntToStr(I) + '.old';
    DeleteFile(Spare);
    if (not FileExists(Spare)) and RenameFile(Path, Spare) then
      exit;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
  begin
    MoveAside(ExpandConstant('{app}\mochictl.exe'));
    MoveAside(ExpandConstant('{app}\mochid.exe'));
    MoveAside(ExpandConstant('{app}\comochi-desktop.exe'));
  end;
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('path') then
    AddToPath(ExpandConstant('{app}'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    StopCoMochi(ExpandConstant('{app}'));
    RemoveFromPath(ExpandConstant('{app}'));
    { How Windows shows CoMochi's notifications and starts it for their buttons. }
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, ToastIdentity);
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, ToastClass);
  end;
end;
