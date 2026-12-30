#define Version GetEnv("APP_VERSION")
#define WinVersion GetEnv("WIN_VERSION")
[Setup]
AppId=com.dingdongbuddy.beta
AppName=DingDong Beta
AppVersion={#Version}
AppVerName=DingDong {#Version}
AppPublisher=JevonsCode
AppPublisherURL=https://github.com/JevonsCode/DingDongBuddy
DefaultDirName={localappdata}\Programs\DingDong Beta
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\DingDong.exe
DefaultGroupName=DingDong Beta
DisableProgramGroupPage=yes
DisableDirPage=no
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
Name: "{userprograms}\DingDong Beta"; Filename: "{app}\DingDong.exe"
Name: "{userdesktop}\DingDong Beta"; Filename: "{app}\DingDong.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Run]
Filename: "{app}\DingDong.exe"; Description: "{cm:LaunchProgram,DingDong Beta}"; Flags: nowait postinstall skipifsilent
