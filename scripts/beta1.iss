[Setup]
AppId=com.dingdongbuddy.beta
AppName=DingDong Beta
AppVersion=2.0.0-beta.1
AppVerName=DingDong 2.0 Beta 1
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
OutputBaseFilename=DingDong-2.0.0-beta.1-windows-x64-Setup
VersionInfoVersion=2.0.0.1
Compression=lzma2
SolidCompression=yes
CloseApplications=yes
RestartApplications=no

[Files]
Source: "..\payload\DingDong-2.0.0-beta.1-windows-x64\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{userprograms}\DingDong Beta"; Filename: "{app}\DingDong.exe"
Name: "{userdesktop}\DingDong Beta"; Filename: "{app}\DingDong.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Run]
Filename: "{app}\DingDong.exe"; Description: "{cm:LaunchProgram,DingDong Beta}"; Flags: nowait postinstall skipifsilent
