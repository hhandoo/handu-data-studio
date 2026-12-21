; Inno Setup script for handuFORGE.
; iscc /DAppVersion=<version> /DSourceDir=<bundle dir> /DOutputDir=<dir> /DOutputBase=<file name without .exe> windows.iss
#ifndef AppVersion
  #error AppVersion must be defined
#endif

[Setup]
AppId={{6C1F8E0A-3C6B-4B7E-9D1E-1A2B3C4D5E6F}
AppName=handuFORGE
AppVersion={#AppVersion}
AppPublisher=Handu Corporation
DefaultDirName={autopf}\handuFORGE
DefaultGroupName=handuFORGE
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
UninstallDisplayIcon={app}\handu_forge.exe
; Upgrades replace program files only. User data lives in %APPDATA% and is
; never touched by setup or uninstall.
CloseApplications=yes

[InstallDelete]
; Before the rename (ADR-0055) the program and its shortcuts were called
; handu Data Studio. An upgrade keeps the same AppId and install folder and
; removes only these old program files and shortcuts; user data is not here.
Type: files; Name: "{app}\handu_data_studio.exe"
Type: files; Name: "{autoprograms}\handu Data Studio.lnk"
Type: files; Name: "{autodesktop}\handu Data Studio.lnk"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\handuFORGE"; Filename: "{app}\handu_forge.exe"
Name: "{autodesktop}\handuFORGE"; Filename: "{app}\handu_forge.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{app}\handu_forge.exe"; Description: "{cm:LaunchProgram,handuFORGE}"; Flags: nowait postinstall skipifsilent
