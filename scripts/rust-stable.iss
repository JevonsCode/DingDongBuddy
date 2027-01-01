#define Version GetEnv("APP_VERSION")
#define WinVersion GetEnv("WIN_VERSION")
[Setup]
AppId=com.dingdongbuddy.app
AppName=DingDong
AppVersion={#Version}
AppVerName=DingDong {#Version}
AppPublisher=JevonsCode
AppPublisherURL=https://github.com/JevonsCode/DingDongBuddy
DefaultDirName={localappdata}\Programs\DingDong
UsePreviousAppDir=no
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\DingDong.exe
DefaultGroupName=DingDong
DisableProgramGroupPage=yes
WizardStyle=modern
SetupIconFile=..\desktop-rust\assets\dingdong.ico
OutputDir=..\dist
OutputBaseFilename=DingDong-{#Version}-windows-x64-Setup
VersionInfoVersion={#WinVersion}
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Files]
Source: "..\payload\DingDong-{#Version}-windows-x64\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{userprograms}\DingDong\DingDong"; Filename: "{app}\DingDong.exe"; Parameters: "--show"
Name: "{userdesktop}\DingDong"; Filename: "{app}\DingDong.exe"; Parameters: "--show"; Tasks: desktopicon; Check: DesktopShortcutFree

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Run]
Filename: "{app}\DingDong.exe"; Parameters: "--show"; Description: "{cm:LaunchProgram,DingDong}"; Flags: nowait postinstall skipifsilent

[Code]
function DesktopShortcutFree: Boolean;
begin
  Result := not FileExists(ExpandConstant('{userdesktop}\DingDong.lnk'));
end;

function ReadAttributes(Path: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function IsRedirected(Path: String): Boolean;
begin
  Result := DirExists(Path) and ((ReadAttributes(Path) and $400) <> 0);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Target, Previous: String;
begin
  { Never adopt a previous Velopack or Beta installation, even via /DIR. }
  Target := RemoveBackslashUnlessRoot(WizardDirValue);
  Result := 'Install DingDong in its own local Programs folder.';
  if (CompareText(Target, ExpandConstant('{localappdata}\Programs\DingDong')) <> 0) or
     IsRedirected(ExtractFileDir(Target)) or IsRedirected(Target) then
    Exit;
  if FileExists(Target + '\DingDong.exe') or FileExists(Target + '\unins000.exe') then
  begin
    Result := 'A different installation already occupies the DingDong folder.';
    if not RegQueryStringValue(HKCU,
      'Software\Microsoft\Windows\CurrentVersion\Uninstall\com.dingdongbuddy.app_is1',
      'InstallLocation', Previous) then
      Exit;
    if CompareText(RemoveBackslashUnlessRoot(Previous), Target) <> 0 then
      Exit;
  end;
  Result := '';
end;
