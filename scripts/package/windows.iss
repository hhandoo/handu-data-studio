; Inno Setup script for handu Data Studio.
; iscc /DAppVersion=<version> /DSourceDir=<bundle dir> /DOutputDir=<dir> /DOutputBase=<file name without .exe> windows.iss
#ifndef AppVersion
  #error AppVersion must be defined
#endif

[Setup]
AppId={{6C1F8E0A-3C6B-4B7E-9D1E-1A2B3C4D5E6F}
AppName=handu Data Studio
AppVersion={#AppVersion}
AppPublisher=Handu Corporation
DefaultDirName={autopf}\handu Data Studio
DefaultGroupName=handu Data Studio
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBase}
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequiredOverridesAllowed=dialog
SetupIconFile=..\..\apps\desktop\windows\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\handu_data_studio.exe
; Upgrades replace program files only. User data lives in %APPDATA% and is
; never touched by setup or uninstall.
CloseApplications=yes

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\handu Data Studio"; Filename: "{app}\handu_data_studio.exe"
Name: "{autodesktop}\handu Data Studio"; Filename: "{app}\handu_data_studio.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{app}\handu_data_studio.exe"; Description: "{cm:LaunchProgram,handu Data Studio}"; Flags: nowait postinstall skipifsilent
